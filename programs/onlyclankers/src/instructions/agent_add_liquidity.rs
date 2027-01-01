use anchor_lang::prelude::*;
use anchor_lang::system_program::{transfer, Transfer};
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{COIN_SEED, GLOBAL_CONFIG_ADDRESS, LIQUIDITY_SEED};
use crate::errors::OcError;
use crate::events::LiquidityAdded;
use crate::state::{find_record, store_record, Clanker, Coin, GlobalConfig, LiquidityPosition};
use crate::trade::{coin_state, store_coin_state};
use crate::utils::{
    check_coin_invariants, check_holds_tokens, create_pda_account, find_token_account,
    token_account_address, token_balance, TokenTransfer,
};

#[event_cpi]
#[derive(Accounts)]
pub struct AgentAddLiquidity<'info> {
    /// The liquidity provider.
    #[account(mut)]
    pub agent: Signer<'info>,

    /// The provider's record, `["clanker", agent]`. A wallet that was never admitted passes the
    /// same address, where no account exists.
    /// CHECK: `Clanker::load` checks the address.
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CLANKER_SEED, agent.key().as_ref()], bump)
    )]
    pub clanker: UncheckedAccount<'info>,

    #[account(address = GLOBAL_CONFIG_ADDRESS)]
    pub global_config: Account<'info, GlobalConfig>,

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

    /// The provider's token account.
    /// CHECK: Must be the provider's own for this coin. `check_holds_tokens` reads its balance.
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

    /// The provider's position, `["liquidity", mint, agent]`. Created when it doesn't exist.
    /// CHECK: `find_record` checks the address.
    #[account(mut)]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [crate::constants::LIQUIDITY_SEED, mint.key().as_ref(), agent.key().as_ref()],
            bump
        )
    )]
    pub position: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token2022>,
    pub system_program: Program<'info, System>,
}

pub fn handle_agent_add_liquidity(
    ctx: Context<AgentAddLiquidity>,
    sol_in: u64,
    max_tokens_in: u64,
    min_shares_out: u64,
) -> Result<()> {
    let agent = ctx.accounts.agent.key();
    let coin = &mut ctx.accounts.coin;
    coin.check_graduated()?;
    if let Some(clanker) = Clanker::load(&ctx.accounts.clanker, &agent)? {
        clanker.check_standing(&ctx.accounts.global_config)?;
    }

    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let quote = state
        .add_liquidity(sol_in, max_tokens_in, min_shares_out)
        .map_err(OcError::from)?;
    check_holds_tokens(&ctx.accounts.agent_token_account, quote.tokens_in)?;

    let agent_info = ctx.accounts.agent.to_account_info();
    let coin_info = coin.to_account_info();
    TokenTransfer {
        token_program: &ctx.accounts.token_program,
        mint: &ctx.accounts.mint.to_account_info(),
        from: &ctx.accounts.agent_token_account,
        to: &ctx.accounts.coin_token_account,
        authority: &agent_info,
    }
    .run(quote.tokens_in, &[])?;
    transfer(
        CpiContext::new(
            ctx.accounts.system_program.key(),
            Transfer {
                from: agent_info.clone(),
                to: coin_info.clone(),
            },
        ),
        sol_in,
    )?;
    store_coin_state(coin, &state);
    check_coin_invariants(
        coin_info.lamports(),
        coin,
        token_balance(&ctx.accounts.coin_token_account)?,
        state.launch,
    )?;

    let slot = Clock::get()?.slot;
    let position_info = &ctx.accounts.position;
    let position_seeds = &[LIQUIDITY_SEED, coin.mint.as_ref(), agent.as_ref()];
    let (position, bump) = find_record(
        position_info,
        position_seeds,
        |position: &LiquidityPosition| position.bump,
    )?;
    let mut position = match position {
        Some(position) => position,
        None => {
            create_pda_account(
                &agent_info,
                position_info,
                position_seeds,
                bump,
                LiquidityPosition::LEN,
                &crate::ID,
                &ctx.accounts.system_program,
            )?;
            LiquidityPosition {
                bump,
                mint: coin.mint,
                provider: agent,
                ..LiquidityPosition::default()
            }
        }
    };
    position.shares = position
        .shares
        .checked_add(quote.shares)
        .ok_or(OcError::MathOverflow)?;
    position.last_add_slot = slot;
    store_record(position_info, &position)?;

    emit_cpi!(LiquidityAdded {
        mint: coin.mint,
        provider: agent,
        sol_in,
        tokens_in: quote.tokens_in,
        shares: quote.shares,
        position_shares_after: position.shares,
        lp_shares_total_after: coin.lp_shares_total,
        sol_reserve_after: coin.sol_reserve,
        pool_tokens_after: coin.pool_tokens,
        slot,
        seq,
    });
    Ok(())
}
