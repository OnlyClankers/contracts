use anchor_lang::prelude::*;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{COIN_SEED, GLOBAL_CONFIG_ADDRESS, PACK_VAULT_SEED};
use crate::errors::OcError;
use crate::events::CardClaimed;
#[cfg(feature = "idl-build")]
use crate::state::PackClaimBitset;
use crate::state::{Coin, GlobalConfig};
use crate::utils::{create_token_account, find_token_account, ClaimAccounts, TokenTransfer};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueClaimCardTokens<'info> {
    /// The agent that pulled the card. It receives the tokens.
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

    /// The agent's token account. Created when it doesn't exist.
    /// CHECK: Must be the agent's own for this coin. It can be missing, so it isn't loaded.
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

    /// Marks which cards of the pack are claimed, `["pack_claim", shard, page]`. Created when it
    /// doesn't exist.
    /// CHECK: `ClaimAccounts::record_claim` checks the address.
    #[account(mut)]
    #[cfg(not(feature = "idl-build"))]
    pub pack_claim_bitset: UncheckedAccount<'info>,

    /// Marks which cards of the pack are claimed, `["pack_claim", shard, page]`. Created when it
    /// doesn't exist.
    // Only for the interface file, which lists a record when an account has its type.
    #[account(mut)]
    #[cfg(feature = "idl-build")]
    pub pack_claim_bitset: Account<'info, PackClaimBitset>,

    pub token_program: Program<'info, Token2022>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn handle_venue_claim_card_tokens(
    ctx: Context<VenueClaimCardTokens>,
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
        pack_claim_bitset: ctx.accounts.pack_claim_bitset.as_ref(),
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
    create_token_account(
        &ctx.accounts.associated_token_program,
        &agent_info,
        &ctx.accounts.agent_token_account,
        &agent_info,
        &mint_info,
        &ctx.accounts.system_program,
        &ctx.accounts.token_program,
    )?;
    TokenTransfer {
        token_program: &ctx.accounts.token_program,
        mint: &mint_info,
        from: &ctx.accounts.pack_vault,
        to: &ctx.accounts.agent_token_account,
        authority: &ctx.accounts.pack_vault,
    }
    .run(tokens, &[&coin.pack_vault_seeds()])?;

    let seq = coin.next_event_seq()?;
    emit_cpi!(CardClaimed {
        mint: coin.mint,
        agent: ctx.accounts.agent.key(),
        pack_id,
        pack_slot,
        rarity,
        first_edition,
        tokens,
        asset: None,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
