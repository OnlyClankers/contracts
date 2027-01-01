//! Adding liquidity to a graduated coin's pool and taking it out again.

use oc_math::*;

const AFTER_LAUNCH: Option<u64> = Some(LAUNCH_FEE_SLOTS);

/// A pool as graduation leaves it: 85,005,359,057 lamports and 206,900,000 tokens.
fn new_pool() -> CoinState {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.buy(85_863_999_048, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(coin.phase, Phase::Pool);
    coin
}

#[test]
fn a_new_pool_holds_the_curves_sol_and_the_locked_shares() {
    let pool = new_pool();
    assert_eq!(pool.sol_reserve, 85_005_359_057);
    assert_eq!(pool.pool_tokens, 206_900_000 * TOKEN);
    assert_eq!(pool.lp_shares_total, LOCKED_SHARES);
}

#[test]
fn an_add_takes_tokens_at_the_pools_ratio() {
    let mut pool = new_pool();
    let added = pool.add_liquidity(10 * SOL, u64::MAX, 0).unwrap();
    assert_eq!(added.tokens_in, 24_339_641_911_432);
    assert_eq!(added.shares, 117_639_641_911);
    assert_eq!(pool.sol_reserve, 95_005_359_057);
    assert_eq!(pool.pool_tokens, 231_239_641_911_432);
    assert_eq!(pool.lp_shares_total, 1_117_639_641_911);
}

/// With twice as many tokens as lamports in the pool, 50 lamports need exactly 100 tokens and
/// nothing is rounded.
#[test]
fn an_exact_add_is_not_rounded_up() {
    let mut pool = new_pool();
    pool.sol_reserve = 100;
    pool.pool_tokens = 200;
    let added = pool.quote_add_liquidity(50).unwrap();
    assert_eq!((added.tokens_in, added.shares), (100, LOCKED_SHARES / 2));
    assert_eq!(pool.quote_add_liquidity(51).unwrap().tokens_in, 102);

    pool.pool_tokens = 201;
    assert_eq!(pool.quote_add_liquidity(50).unwrap().tokens_in, 101);
}

/// If the number of tokens were cut off at 64 bits, the provider would get its shares for a few
/// tokens and could take out most of the pool.
#[test]
fn an_add_that_needs_more_tokens_than_a_number_holds_is_refused() {
    let mut pool = CoinState::launched(SOL / 10, launch_params(0).unwrap());
    let last_buy = pool.quote_buy(SOL, AFTER_LAUNCH).unwrap().curve_gross;
    pool.buy(last_buy, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(pool.phase, Phase::Pool);

    let sol_in = 30_000 * SOL;
    let per_pool_lamport =
        |amount: u64| u128::from(sol_in) * u128::from(amount) / u128::from(pool.sol_reserve);
    assert!(per_pool_lamport(pool.pool_tokens) > u128::from(u64::MAX));
    assert!(per_pool_lamport(pool.lp_shares_total) < u128::from(u64::MAX));
    assert_eq!(
        pool.quote_add_liquidity(sol_in),
        Err(MathError::MathOverflow)
    );
}

#[test]
fn a_provider_earns_from_the_trades_in_between() {
    let mut pool = new_pool();
    let added = pool.add_liquidity(10 * SOL, u64::MAX, 0).unwrap();

    let bought = pool.buy(5 * SOL, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(
        (bought.pool_fee, bought.pool_lp_fee),
        (50_000_000, 10_000_000)
    );
    assert_eq!(bought.tokens_out, 11_451_474_320_740);
    let sold = pool.sell(bought.tokens_out, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(sold.lp_token_fee, 22_902_948_642);
    assert_eq!((sold.sol_gross, sold.fee), (4_941_083_616, 39_528_669));
    assert_eq!(pool.pool_tokens, 231_239_641_911_432);

    let removed = pool.remove_liquidity(added.shares, 0, 0).unwrap();
    assert_eq!(removed.sol_out, 10_001_991_085);
    assert_eq!(removed.tokens_out, 24_339_641_911_390);
    assert_eq!(pool.lp_shares_total, LOCKED_SHARES);
}

#[test]
fn tiny_adds_round_in_the_pools_favor() {
    let mut pool = new_pool();
    for (sol_in, pool_tokens, shares) in [
        (1, 206_900_000_002_434, 1_000_000_000_011),
        (85, 206_900_000_209_321, 1_000_000_001_010),
        (86, 206_900_000_418_642, 1_000_000_002_021),
        (1_000, 206_900_002_852_607, 1_000_000_013_784),
    ] {
        pool.add_liquidity(sol_in, u64::MAX, 0).unwrap();
        assert_eq!(
            (pool.pool_tokens, pool.lp_shares_total),
            (pool_tokens, shares)
        );
    }
    // Once a share is worth more than a lamport, one lamport buys none.
    let mut grown = new_pool();
    for _ in 0..40 {
        grown.buy(100 * SOL, 0, AFTER_LAUNCH).unwrap();
    }
    assert_eq!(
        grown.add_liquidity(1, u64::MAX, 0),
        Err(MathError::ZeroOutput)
    );
}

#[test]
fn a_tiny_position_can_be_removed_even_if_its_sol_rounds_to_zero() {
    let mut pool = new_pool();
    assert_eq!(pool.add_liquidity(1, u64::MAX, 0).unwrap().shares, 11);
    let removed = pool.remove_liquidity(11, 0, 0).unwrap();
    assert_eq!((removed.sol_out, removed.tokens_out), (0, 2_275));
    assert_eq!(pool.lp_shares_total, LOCKED_SHARES);
}

#[test]
fn removing_in_two_parts_pays_no_more_than_was_added() {
    let mut pool = new_pool();
    pool.add_liquidity(10 * SOL, u64::MAX, 0).unwrap();
    let first = pool.remove_liquidity(58_819_820_955, 0, 0).unwrap();
    assert_eq!(first.sol_out, 4_999_999_999);
    assert_eq!(first.tokens_out, 12_169_820_955_591);
    let second = pool.remove_liquidity(58_819_820_956, 0, 0).unwrap();
    assert_eq!(second.sol_out, 5_000_000_000);
    assert_eq!(second.tokens_out, 12_169_820_955_798);
    assert_eq!(pool.sol_reserve, 85_005_359_058);
    assert_eq!(pool.pool_tokens, 206_900_000_000_043);
}

#[test]
fn the_locked_shares_can_never_be_removed() {
    let mut pool = new_pool();
    for shares in [1, LOCKED_SHARES, LOCKED_SHARES + 1] {
        assert_eq!(
            pool.quote_remove_liquidity(shares),
            Err(MathError::InvariantViolated)
        );
    }
    let added = pool.add_liquidity(SOL, u64::MAX, 0).unwrap();
    assert_eq!(
        pool.quote_remove_liquidity(added.shares + 1),
        Err(MathError::InvariantViolated)
    );
}

#[test]
fn adding_or_removing_nothing_is_refused() {
    let pool = new_pool();
    assert_eq!(pool.quote_add_liquidity(0), Err(MathError::ZeroAmount));
    assert_eq!(pool.quote_remove_liquidity(0), Err(MathError::ZeroAmount));
}

#[test]
fn the_callers_limits_include_the_exact_amounts() {
    let new = new_pool();
    let quote = new.quote_add_liquidity(SOL).unwrap();
    let mut pool = new;
    for (max_tokens_in, min_shares) in [(quote.tokens_in - 1, 0), (u64::MAX, quote.shares + 1)] {
        assert_eq!(
            pool.add_liquidity(SOL, max_tokens_in, min_shares),
            Err(MathError::SlippageExceeded)
        );
        assert_eq!(pool, new);
    }
    let added = pool.add_liquidity(SOL, quote.tokens_in, quote.shares);
    assert_eq!(added, Ok(quote));

    let before = pool;
    let quote = pool.quote_remove_liquidity(quote.shares).unwrap();
    let shares = pool.lp_shares_total - LOCKED_SHARES;
    for (min_sol, min_tokens) in [(quote.sol_out + 1, 0), (0, quote.tokens_out + 1)] {
        assert_eq!(
            pool.remove_liquidity(shares, min_sol, min_tokens),
            Err(MathError::SlippageExceeded)
        );
        assert_eq!(pool, before);
    }
    let removed = pool.remove_liquidity(shares, quote.sol_out, quote.tokens_out);
    assert_eq!(removed, Ok(quote));
}
