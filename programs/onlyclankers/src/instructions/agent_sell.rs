use anchor_lang::prelude::*;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::COIN_SEED;
use crate::errors::OcError;
use crate::state::Coin;
use crate::trade::{coin_state, sell_event, settle_sell, SellAccounts};
use crate::utils::{
    check_holds_tokens, find_token_account, token_account_address, OC_HOOK_PROGRAM_ID,
};

#[event_cpi]
#[derive(Accounts)]
pub struct AgentSell<'info> {
    /// The seller.
    #[account(mut)]
    pub agent: Signer<'info>,

    #[account(mut, seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Account<'info, Coin>,

    #[account(mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,

    /// The coin's own token account.
    /// CHECK: Derived with the bump in the coin's record. `settle_sell` reads its balance.
    #[account(
        mut,
        address = token_account_address(&coin.key(), &mint.key(), coin.token_account_bump)
            @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [coin.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub coin_token_account: UncheckedAccount<'info>,

    /// The seller's token account.
    /// CHECK: Must be the seller's own for this coin. `check_holds_tokens` reads its balance.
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

    /// The transfer hook program.
    /// CHECK: The address is fixed. Only Token-2022 calls it.
    #[account(address = OC_HOOK_PROGRAM_ID)]
    pub hook_program: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token2022>,
}

pub fn handle_agent_sell(ctx: Context<AgentSell>, tokens_in: u64, min_sol_out: u64) -> Result<()> {
    let agent = ctx.accounts.agent.key();
    let coin = &mut ctx.accounts.coin;
    check_holds_tokens(&ctx.accounts.agent_token_account, tokens_in)?;

    let slot = Clock::get()?.slot;
    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let quote = state
        .sell(tokens_in, min_sol_out, Some(coin.age(slot)?))
        .map_err(OcError::from)?;

    let accounts = SellAccounts {
        seller: &ctx.accounts.agent.to_account_info(),
        seller_token_account: &ctx.accounts.agent_token_account,
        coin: &coin.to_account_info(),
        coin_token_account: &ctx.accounts.coin_token_account,
        mint: &ctx.accounts.mint.to_account_info(),
        hook_program: &ctx.accounts.hook_program,
        token_program: &ctx.accounts.token_program,
    };
    let sol_out = settle_sell(&accounts, coin, &state, &quote, tokens_in, min_sol_out)?;

    emit_cpi!(sell_event(
        coin, agent, &quote, sol_out, tokens_in, slot, seq
    )?);
    Ok(())
}
