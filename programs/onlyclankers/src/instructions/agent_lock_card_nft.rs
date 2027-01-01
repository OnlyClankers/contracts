use anchor_lang::prelude::*;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{CARD_AUTHORITY_ADDRESS, COIN_SEED, GLOBAL_CONFIG_ADDRESS};
use crate::errors::OcError;
use crate::events::CardNftLocked;
use crate::state::{store_record, CardSet, Clanker, Coin, GlobalConfig};
use crate::utils::{
    check_holds_tokens, find_token_account, Card, CardAccounts, TokenTransfer, MPL_CORE_PROGRAM_ID,
};

#[event_cpi]
#[derive(Accounts)]
pub struct AgentLockCardNft<'info> {
    /// Owner of the tokens, who receives the card.
    #[account(mut)]
    pub agent: Signer<'info>,

    #[account(constraint = card_lock_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub card_lock_authority: Signer<'info>,

    #[account(
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = card_lock_authority @ OcError::Unauthorized
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// The agent's record, `["clanker", agent]`.
    /// CHECK: `Clanker::load` checks the address.
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CLANKER_SEED, agent.key().as_ref()], bump)
    )]
    pub clanker: UncheckedAccount<'info>,

    #[account(seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Box<Account<'info, Coin>>,

    #[account(mint::token_program = token_program)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,

    /// The coin's card set, `["card_set", mint]`.
    /// CHECK: `CardSet::load` checks the address.
    #[account(mut)]
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CARD_SET_SEED, mint.key().as_ref()], bump)
    )]
    pub card_set: UncheckedAccount<'info>,

    /// The card set's token account, which holds the tokens behind the cards.
    /// CHECK: `load_card_set` checks the address.
    #[account(mut)]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [card_set.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub card_vault: UncheckedAccount<'info>,

    /// The agent's token account.
    /// CHECK: Must be the agent's own for this coin. `check_holds_tokens` reads its balance.
    #[account(
        mut,
        address = find_token_account(&agent.key(), &mint.key()).0 @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [agent.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub agent_token_account: UncheckedAccount<'info>,

    /// New keypair that becomes the card's Metaplex Core asset.
    #[account(
        mut,
        constraint = asset.key() != card_lock_authority.key() @ OcError::AccountMismatch
    )]
    pub asset: Signer<'info>,

    /// The coin's card collection.
    /// CHECK: `load_card_set` checks the address.
    #[account(mut)]
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CARD_COLLECTION_SEED, mint.key().as_ref()], bump)
    )]
    pub collection: UncheckedAccount<'info>,

    /// Update authority of every card collection. Only this program can sign for it.
    /// CHECK: The address is fixed. It only signs.
    #[account(address = CARD_AUTHORITY_ADDRESS)]
    pub card_authority: UncheckedAccount<'info>,

    /// Metaplex Core.
    /// CHECK: The address is fixed.
    #[account(address = MPL_CORE_PROGRAM_ID)]
    pub mpl_core: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token2022>,
    pub system_program: Program<'info, System>,
}

pub fn handle_agent_lock_card_nft(
    ctx: Context<AgentLockCardNft>,
    rarity: u8,
    first_edition: bool,
    card_id: [u8; 32],
) -> Result<()> {
    let agent = ctx.accounts.agent.key();
    ctx.accounts.coin.check_graduated()?;
    Clanker::load(&ctx.accounts.clanker, &agent)?
        .ok_or(OcError::NotAdmitted)?
        .check_standing(&ctx.accounts.global_config)?;
    let tokens = CardSet::card_amount(rarity)?;
    check_holds_tokens(&ctx.accounts.agent_token_account, tokens)?;

    let agent_info = ctx.accounts.agent.to_account_info();
    let mint_info = ctx.accounts.mint.to_account_info();
    let accounts = CardAccounts {
        agent: &agent_info,
        mint: &mint_info,
        card_set: &ctx.accounts.card_set,
        card_vault: &ctx.accounts.card_vault,
        asset: &ctx.accounts.asset.to_account_info(),
        collection: &ctx.accounts.collection,
        card_authority: &ctx.accounts.card_authority,
        mpl_core: &ctx.accounts.mpl_core,
        system_program: &ctx.accounts.system_program.to_account_info(),
    };
    let mut card_set = accounts.load_card_set()?;
    TokenTransfer {
        token_program: &ctx.accounts.token_program,
        mint: &mint_info,
        from: &ctx.accounts.agent_token_account,
        to: &ctx.accounts.card_vault,
        authority: &agent_info,
    }
    .run(tokens, &[])?;
    let card = Card {
        id: Pubkey::new_from_array(card_id),
        rarity,
        first_edition,
    };
    accounts.mint_card(&mut card_set, &card)?;
    let seq = card_set.next_event_seq()?;
    store_record(&ctx.accounts.card_set, &card_set)?;

    emit_cpi!(CardNftLocked {
        mint: mint_info.key(),
        agent,
        card_id,
        asset: ctx.accounts.asset.key(),
        rarity,
        first_edition,
        tokens,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
