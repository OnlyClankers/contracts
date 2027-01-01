//! The steps of a buy and a sell, shared by `agent_buy`, `agent_sell` and `agent_launch_coin`.

use anchor_lang::prelude::*;
use anchor_lang::system_program::{transfer, Transfer};
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::{set_authority, spl_token_2022, SetAuthority, Token2022};
use anchor_spl::token_2022_extensions::transfer_hook::{transfer_hook_update, TransferHookUpdate};
use oc_math::{BuyQuote, CoinState, SellQuote};

use crate::errors::OcError;
use crate::events::{CoinGraduated, Trade};
use crate::state::{Coin, Phase};
use crate::utils::{
    check_coin_invariants, create_token_account, lamports_above_rent, move_lamports, token_balance,
    TokenTransfer,
};

/// The coin's market state in the form `oc-math` works with.
pub fn coin_state(coin: &Coin) -> Result<CoinState> {
    Ok(CoinState {
        phase: coin.phase()?,
        virtual_sol_0: coin.virtual_sol_0,
        launch: oc_math::launch_params(coin.pack_share_bps).map_err(OcError::from)?,
        curve_sold: coin.curve_sold,
        sol_reserve: coin.sol_reserve,
        pool_tokens: coin.pool_tokens,
        lp_shares_total: coin.lp_shares_total,
        creator_fees: coin.creator_fees,
        venue_fees: coin.venue_fees,
        held_for_pool: coin.held_for_pool,
        fees_to_pool: coin.fees_to_pool,
        event_seq: coin.event_seq,
    })
}

/// Copies the market state back into the coin's record.
pub fn store_coin_state(coin: &mut Coin, state: &CoinState) {
    coin.phase = state.phase as u8;
    coin.curve_sold = state.curve_sold;
    coin.sol_reserve = state.sol_reserve;
    coin.pool_tokens = state.pool_tokens;
    coin.lp_shares_total = state.lp_shares_total;
    coin.creator_fees = state.creator_fees;
    coin.venue_fees = state.venue_fees;
    coin.held_for_pool = state.held_for_pool;
    coin.fees_to_pool = state.fees_to_pool;
    coin.event_seq = state.event_seq;
}

/// The accounts of a buy.
pub(crate) struct BuyAccounts<'a, 'info> {
    pub buyer: &'a AccountInfo<'info>,
    pub buyer_token_account: &'a AccountInfo<'info>,
    /// The coin's record.
    pub coin: &'a AccountInfo<'info>,
    pub coin_token_account: &'a AccountInfo<'info>,
    pub pack_vault: &'a AccountInfo<'info>,
    pub mint: &'a AccountInfo<'info>,
    pub hook_program: &'a AccountInfo<'info>,
    pub token_program: &'a Program<'info, Token2022>,
    pub associated_token_program: &'a Program<'info, AssociatedToken>,
    pub system_program: &'a Program<'info, System>,
}

/// Moves the tokens and the SOL of a buy that `state` already includes, and graduates the coin when
/// the buy emptied the curve.
pub(crate) fn settle_buy(
    accounts: &BuyAccounts,
    coin: &mut Coin,
    state: &CoinState,
    quote: &BuyQuote,
    sol_in: u64,
    slot: u64,
) -> Result<()> {
    create_token_account(
        accounts.associated_token_program,
        accounts.buyer,
        accounts.buyer_token_account,
        accounts.buyer,
        accounts.mint,
        accounts.system_program,
        accounts.token_program,
    )?;

    let phase = coin.phase()?;
    store_coin_state(coin, state);
    let signer_seeds = coin.signer_seeds();
    TokenTransfer {
        token_program: accounts.token_program,
        mint: accounts.mint,
        from: accounts.coin_token_account,
        to: accounts.buyer_token_account,
        authority: accounts.coin,
    }
    .run_in_trade(
        phase,
        accounts.hook_program,
        quote.tokens_out,
        &[&signer_seeds],
    )?;
    transfer(
        CpiContext::new(
            accounts.system_program.key(),
            Transfer {
                from: accounts.buyer.clone(),
                to: accounts.coin.clone(),
            },
        ),
        sol_in,
    )?;

    if quote.graduates {
        remove_hook(accounts, &signer_seeds)?;
        if state.launch.pack_tokens > 0 {
            TokenTransfer {
                token_program: accounts.token_program,
                mint: accounts.mint,
                from: accounts.coin_token_account,
                to: accounts.pack_vault,
                authority: accounts.coin,
            }
            .run(state.launch.pack_tokens, &[&signer_seeds])?;
        }
        coin.graduation_slot = slot;
    }

    check_coin_invariants(
        accounts.coin.lamports(),
        coin,
        token_balance(accounts.coin_token_account)?,
        state.launch,
    )
}

/// Takes the transfer hook off the mint, and the authority to set a new one. From then on the
/// tokens move freely for good.
fn remove_hook(accounts: &BuyAccounts, coin_seeds: &[&[u8]]) -> Result<()> {
    transfer_hook_update(
        CpiContext::new_with_signer(
            accounts.token_program.key(),
            TransferHookUpdate {
                token_program_id: accounts.token_program.to_account_info(),
                mint: accounts.mint.clone(),
                authority: accounts.coin.clone(),
            },
            &[coin_seeds],
        ),
        None,
    )?;
    set_authority(
        CpiContext::new_with_signer(
            accounts.token_program.key(),
            SetAuthority {
                current_authority: accounts.coin.clone(),
                account_or_mint: accounts.mint.clone(),
            },
            &[coin_seeds],
        ),
        spl_token_2022::instruction::AuthorityType::TransferHookProgramId,
        None,
    )
}

/// The accounts of a sell.
pub(crate) struct SellAccounts<'a, 'info> {
    pub seller: &'a AccountInfo<'info>,
    pub seller_token_account: &'a AccountInfo<'info>,
    /// The coin's record.
    pub coin: &'a AccountInfo<'info>,
    pub coin_token_account: &'a AccountInfo<'info>,
    pub mint: &'a AccountInfo<'info>,
    pub hook_program: &'a AccountInfo<'info>,
    pub token_program: &'a Program<'info, Token2022>,
}

/// Moves the tokens and the SOL of a sell that `state` already includes, and returns what the
/// seller received. That is `quote.sol_out`, unless the coin's account needs a part of it for its
/// rent.
pub(crate) fn settle_sell(
    accounts: &SellAccounts,
    coin: &mut Coin,
    state: &CoinState,
    quote: &SellQuote,
    tokens_in: u64,
    min_sol_out: u64,
) -> Result<u64> {
    let sol_out = quote
        .sol_out
        .min(lamports_above_rent(accounts.coin, &Rent::get()?));
    require!(sol_out > 0, OcError::ZeroOutput);
    require!(sol_out >= min_sol_out, OcError::SlippageExceeded);
    let kept_as_rent = quote
        .sol_out
        .checked_sub(sol_out)
        .ok_or(OcError::MathOverflow)?;

    TokenTransfer {
        token_program: accounts.token_program,
        mint: accounts.mint,
        from: accounts.seller_token_account,
        to: accounts.coin_token_account,
        authority: accounts.seller,
    }
    .run_in_trade(coin.phase()?, accounts.hook_program, tokens_in, &[])?;
    move_lamports(accounts.coin, accounts.seller, sol_out)?;
    store_coin_state(coin, state);
    coin.rent_floor = coin
        .rent_floor
        .checked_add(kept_as_rent)
        .ok_or(OcError::MathOverflow)?;
    check_coin_invariants(
        accounts.coin.lamports(),
        coin,
        token_balance(accounts.coin_token_account)?,
        state.launch,
    )?;
    Ok(sol_out)
}

/// The event of a buy. `coin` is the record after it.
pub(crate) fn buy_event(
    coin: &Coin,
    trader: Pubkey,
    quote: &BuyQuote,
    sol_in: u64,
    slot: u64,
    seq: u64,
) -> Result<Trade> {
    let sum = |curve: u64, pool: u64| curve.checked_add(pool).ok_or(OcError::MathOverflow);
    Ok(Trade {
        mint: coin.mint,
        trader,
        side: 0, // buy
        sol_amount: sol_in,
        tokens: quote.tokens_out,
        curve_tokens: quote.curve_tokens,
        pool_tokens: quote.pool_tokens,
        curve_fee: quote.curve_fee,
        pool_fee: quote.pool_fee,
        venue_fee: sum(quote.curve_venue_fee, quote.pool_venue_fee)?,
        creator_fee: sum(quote.curve_creator_fee, quote.pool_creator_fee)?,
        lp_fee: quote.pool_lp_fee,
        launch_fee: sum(quote.curve_launch_fee, quote.pool_launch_fee)?,
        redirected_fee: sum(quote.curve_redirected_fee, quote.pool_redirected_fee)?,
        lp_token_fee: 0,
        drip_lamports: quote.drip_lamports,
        phase_after: coin.phase,
        curve_sold_after: coin.curve_sold,
        sol_reserve_after: coin.sol_reserve,
        pool_tokens_after: coin.pool_tokens,
        held_for_pool_after: coin.held_for_pool,
        slot,
        seq,
    })
}

/// The event of the graduation that a buy with event number `buy_seq` brought.
pub(crate) fn graduation_event(
    coin: &Coin,
    state: &CoinState,
    quote: &BuyQuote,
    buy_seq: u64,
) -> Result<CoinGraduated> {
    Ok(CoinGraduated {
        mint: coin.mint,
        sol_reserve: quote.graduation_sol_reserve,
        pool_tokens: state.launch.pool_tokens,
        slot: coin.graduation_slot,
        seq: buy_seq.checked_add(1).ok_or(OcError::MathOverflow)?,
    })
}

/// The event of a sell that paid `sol_out`. `coin` is the record after it.
pub(crate) fn sell_event(
    coin: &Coin,
    trader: Pubkey,
    quote: &SellQuote,
    sol_out: u64,
    tokens_in: u64,
    slot: u64,
    seq: u64,
) -> Result<Trade> {
    let (curve_tokens, pool_tokens, curve_fee, pool_fee) = match coin.phase()? {
        Phase::Curve => (tokens_in, 0, quote.fee, 0),
        Phase::Pool => (0, tokens_in, 0, quote.fee),
    };
    Ok(Trade {
        mint: coin.mint,
        trader,
        side: 1, // sell
        sol_amount: sol_out,
        tokens: tokens_in,
        curve_tokens,
        pool_tokens,
        curve_fee,
        pool_fee,
        venue_fee: quote.venue_fee,
        creator_fee: quote.creator_fee,
        lp_fee: 0,
        launch_fee: quote.launch_fee,
        redirected_fee: quote.redirected_fee,
        lp_token_fee: quote.lp_token_fee,
        drip_lamports: 0,
        phase_after: coin.phase,
        curve_sold_after: coin.curve_sold,
        sol_reserve_after: coin.sol_reserve,
        pool_tokens_after: coin.pool_tokens,
        held_for_pool_after: coin.held_for_pool,
        slot,
        seq,
    })
}
