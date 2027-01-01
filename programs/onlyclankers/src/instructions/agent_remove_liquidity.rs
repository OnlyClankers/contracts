use anchor_lang::prelude::*;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{COIN_SEED, LIQUIDITY_SEED, LP_MIN_HOLD_SLOTS};
use crate::errors::OcError;
use crate::events::LiquidityRemoved;
use crate::state::{Coin, LiquidityPosition};
use crate::trade::{coin_state, store_coin_state};
use crate::utils::{
    check_coin_invariants, create_token_account, find_token_account, move_lamports,
    token_account_address, token_balance, TokenTransfer,
};

#[event_cpi]
#[derive(Accounts)]
pub struct AgentRemoveLiquidity<'info> {
    /// The liquidity provider.
    #[account(mut)]
    pub agent: Signer<'info>,

    #[account(mut, seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Account<'info, Coin>,

    #[account(mint::token_program = token_program)]
    pub mint: InterfaceAccount<'info, Mint>,

    /// The coin's own token account.
    /// CHECK: Derived with the bump in the coin's record. The handler reads its balance.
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

    /// The provider's token account. Created when it doesn't exist.
    /// CHECK: Must be the provider's own for this coin. It can be missing, so it isn't loaded.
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

    /// The provider's position. It is closed when no shares are left.
    #[account(
        mut,
        seeds = [LIQUIDITY_SEED, mint.key().as_ref(), agent.key().as_ref()],
        bump = position.bump
    )]
    pub position: Account<'info, LiquidityPosition>,

    pub token_program: Program<'info, Token2022>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn handle_agent_remove_liquidity(
    ctx: Context<AgentRemoveLiquidity>,
    shares: u64,
    min_sol_out: u64,
    min_tokens_out: u64,
) -> Result<()> {
    let agent_info = ctx.accounts.agent.to_account_info();
    let coin = &mut ctx.accounts.coin;
    let position = &mut ctx.accounts.position;
    let slot = Clock::get()?.slot;
    require!(shares <= position.shares, OcError::InsufficientShares);
    require!(
        slot.saturating_sub(position.last_add_slot) >= LP_MIN_HOLD_SLOTS,
        OcError::LpCooldownActive
    );

    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let quote = state
        .remove_liquidity(shares, min_sol_out, min_tokens_out)
        .map_err(OcError::from)?;

    let coin_info = coin.to_account_info();
    // The last shares of a small position can be worth less than one unit.
    if quote.tokens_out > 0 {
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
            from: &ctx.accounts.coin_token_account,
            to: &ctx.accounts.agent_token_account,
            authority: &coin_info,
        }
        .run(quote.tokens_out, &[&coin.signer_seeds()])?;
    }
    // A sell is limited to what is above the rent. Here the locked shares always keep more SOL than
    // that in the coin.
    move_lamports(&coin_info, &agent_info, quote.sol_out)?;
    store_coin_state(coin, &state);
    check_coin_invariants(
        coin_info.lamports(),
        coin,
        token_balance(&ctx.accounts.coin_token_account)?,
        state.launch,
    )?;

    position.shares = position
        .shares
        .checked_sub(shares)
        .ok_or(OcError::MathOverflow)?;
    let position_shares_after = position.shares;
    if position_shares_after == 0 {
        position.close(agent_info)?;
    }

    emit_cpi!(LiquidityRemoved {
        mint: coin.mint,
        provider: ctx.accounts.agent.key(),
        shares,
        sol_out: quote.sol_out,
        tokens_out: quote.tokens_out,
        position_shares_after,
        lp_shares_total_after: coin.lp_shares_total,
        sol_reserve_after: coin.sol_reserve,
        pool_tokens_after: coin.pool_tokens,
        slot,
        seq,
    });
    Ok(())
}
