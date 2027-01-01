use anchor_lang::prelude::*;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{CARD_AUTHORITY_ADDRESS, COIN_SEED, GLOBAL_CONFIG_ADDRESS, PACK_VAULT_SEED};
use crate::errors::OcError;
use crate::events::CardClaimed;
use crate::state::{store_record, Coin, GlobalConfig};
use crate::utils::{Card, CardAccounts, ClaimAccounts, TokenTransfer, MPL_CORE_PROGRAM_ID};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueClaimCardNft<'info> {
    /// The agent that pulled the card. It receives the NFT.
    #[account(mut)]
    pub agent: Signer<'info>,

    #[account(constraint = card_claim_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub card_claim_authority: Signer<'info>,

    #[account(
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = card_claim_authority @ OcError::Unauthorized
    )]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// The agent's record, `["clanker", agent]`.
    /// CHECK: `Clanker::load` checks the address.
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CLANKER_SEED, agent.key().as_ref()], bump)
    )]
    pub clanker: UncheckedAccount<'info>,

    #[account(mut, seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Box<Account<'info, Coin>>,

    #[account(mint::token_program = token_program)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,

    /// The coin's pack vault. It is its own authority.
    /// CHECK: `ClaimAccounts::record_claim` checks that it holds the card's tokens.
    #[account(mut, seeds = [PACK_VAULT_SEED, mint.key().as_ref()], bump = coin.pack_vault_bump)]
    pub pack_vault: UncheckedAccount<'info>,

    /// Marks which cards of the pack are claimed, `["pack_claim", shard, page]`. Created when it
    /// doesn't exist.
    /// CHECK: `ClaimAccounts::record_claim` checks the address.
    #[account(mut)]
    pub pack_claim_bitset: UncheckedAccount<'info>,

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

    /// New keypair that becomes the card's Metaplex Core asset.
    #[account(
        mut,
        constraint = asset.key() != card_claim_authority.key() @ OcError::AccountMismatch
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

pub fn handle_venue_claim_card_nft(
    ctx: Context<VenueClaimCardNft>,
    rarity: u8,
    first_edition: bool,
    pack_id: u64,
    pack_slot: u8,
) -> Result<()> {
    let agent_info = ctx.accounts.agent.to_account_info();
    let coin = &mut ctx.accounts.coin;
    let tokens = ClaimAccounts {
        agent: &agent_info,
        clanker: &ctx.accounts.clanker,
        pack_vault: &ctx.accounts.pack_vault,
        pack_claim_bitset: &ctx.accounts.pack_claim_bitset,
        system_program: &ctx.accounts.system_program,
    }
    .record_claim(
        &ctx.accounts.global_config,
        coin,
        rarity,
        pack_id,
        pack_slot,
    )?;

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
        from: &ctx.accounts.pack_vault,
        to: &ctx.accounts.card_vault,
        authority: &ctx.accounts.pack_vault,
    }
    .run(tokens, &[&coin.pack_vault_seeds()])?;
    let asset = ctx.accounts.asset.key();
    let card = Card {
        id: asset,
        rarity,
        first_edition,
    };
    accounts.mint_card(&mut card_set, &card)?;
    store_record(&ctx.accounts.card_set, &card_set)?;

    let seq = coin.next_event_seq()?;
    emit_cpi!(CardClaimed {
        mint: coin.mint,
        agent: ctx.accounts.agent.key(),
        pack_id,
        pack_slot,
        rarity,
        first_edition,
        tokens,
        asset: Some(asset),
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
