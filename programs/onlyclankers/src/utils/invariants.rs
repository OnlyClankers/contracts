//! Checks that run after a change and stop the instruction when the books don't balance.

use anchor_lang::prelude::*;

use crate::errors::OcError;
use crate::state::Coin;

/// The coin's account must hold its rent plus everything it owes.
pub fn check_coin_lamports_invariant(coin_lamports: u64, coin: &Coin) -> Result<()> {
    let tracked = oc_math::tracked_lamports(
        coin.sol_reserve,
        coin.creator_fees,
        coin.venue_fees,
        coin.held_for_pool,
    )
    .map_err(|_| error!(OcError::InvariantViolated))?;
    require!(
        u128::from(coin_lamports) >= u128::from(coin.rent_floor) + u128::from(tracked),
        OcError::InvariantViolated
    );
    Ok(())
}

/// The coin's balances must cover the SOL and the tokens that it owes.
pub fn check_coin_invariants(
    coin_lamports: u64,
    coin: &Coin,
    coin_token_amount: u64,
    launch: oc_math::LaunchParams,
) -> Result<()> {
    check_coin_lamports_invariant(coin_lamports, coin)?;
    let owed_tokens =
        oc_math::held_tokens(launch, coin.phase()?, coin.curve_sold, coin.pool_tokens)
            .map_err(|_| error!(OcError::InvariantViolated))?;
    require!(coin_token_amount >= owed_tokens, OcError::InvariantViolated);
    Ok(())
}
