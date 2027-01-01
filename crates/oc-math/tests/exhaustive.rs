//! Tries every small coin with every small amount, and some larger coins. This takes a minute or
//! two, so it only runs when asked for:
//!
//!     cargo test --release -p oc-math --test exhaustive -- --ignored

use std::ops::RangeInclusive;

use oc_math::*;

const AGES: [Option<u64>; 7] = [
    None,
    Some(0),
    Some(1),
    Some(149),
    Some(299),
    Some(300),
    Some(u64::MAX),
];
const SMALL_LAUNCH: LaunchParams = LaunchParams {
    curve_tokens: 3,
    pool_tokens: 2,
    virtual_tokens_0: 5,
    pack_tokens: 0,
};

/// How often the interesting cases came up, so that a test can't pass without them.
#[derive(Default)]
struct Seen {
    graduations: u64,
    round_trips: u64,
    round_trips_into_the_pool: u64,
    split_sells: u64,
    adds: u64,
    paying_removes: u64,
}

fn lamports(coin: &CoinState) -> u64 {
    coin.tracked_lamports().unwrap()
}

fn tokens(coin: &CoinState) -> u64 {
    coin.held_tokens().unwrap()
}

/// The two reserves multiplied, which no trade may lower.
fn product(coin: &CoinState) -> u128 {
    match coin.phase {
        Phase::Curve => {
            u128::from(coin.launch.virtual_tokens_0 - coin.curve_sold)
                * u128::from(coin.virtual_sol_0 + coin.sol_reserve)
        }
        Phase::Pool => u128::from(coin.sol_reserve) * u128::from(coin.pool_tokens),
    }
}

/// A refusal is about the amount, never about the coin, and changes nothing.
fn check_refusal(before: &CoinState, after: &CoinState, error: MathError) {
    assert!(matches!(
        error,
        MathError::ZeroAmount | MathError::ZeroOutput | MathError::DevBuyExceedsCurve
    ));
    assert_eq!(before, after);
}

/// What the buyer gets, or `None` when the buy is refused.
fn check_buy(coin: &CoinState, sol_in: u64, age: Option<u64>, seen: &mut Seen) -> Option<u64> {
    let quoted = coin.quote_buy(sol_in, age);
    let mut after = *coin;
    assert_eq!(after.buy(sol_in, 0, age), quoted);
    let quote = match quoted {
        Ok(quote) => quote,
        Err(error) => {
            check_refusal(coin, &after, error);
            return None;
        }
    };

    let to_the_packs = if quote.graduates {
        coin.launch.pack_tokens
    } else {
        0
    };
    assert_eq!(lamports(&after), lamports(coin) + sol_in);
    assert_eq!(
        tokens(&after) + quote.tokens_out + to_the_packs,
        tokens(coin)
    );
    assert_eq!(quote.curve_gross + quote.pool_gross, sol_in);
    let to_the_venue = quote.curve_venue_fee
        + quote.curve_launch_fee
        + quote.pool_venue_fee
        + quote.pool_launch_fee;
    assert_eq!(after.venue_fees, coin.venue_fees + to_the_venue);
    assert_eq!(
        after.creator_fees,
        coin.creator_fees + quote.curve_creator_fee + quote.pool_creator_fee
    );
    assert_eq!(
        after.held_for_pool + quote.drip_lamports,
        coin.held_for_pool + quote.curve_redirected_fee
    );
    assert!(quote.drip_lamports <= quote.pool_venue_fee / 2);
    if coin.phase == Phase::Pool && coin.held_for_pool > 0 && quote.pool_venue_fee >= 2 {
        assert!(quote.drip_lamports > 0);
    }

    if quote.graduates {
        seen.graduations += 1;
        let virtual_tokens = coin.launch.virtual_tokens_0 - coin.curve_sold - quote.curve_tokens;
        let virtual_sol = coin.virtual_sol_0 + coin.sol_reserve + quote.curve_net;
        assert!(u128::from(virtual_tokens) * u128::from(virtual_sol) >= product(coin));
        assert_eq!(after.curve_sold, after.launch.curve_tokens);
        assert!(after.sol_reserve > 0 && after.pool_tokens > 0);
        assert_eq!(after.lp_shares_total, LOCKED_SHARES);
        // A real coin's pool opens at the curve's last price or below it, as
        // `every_pack_share_opens_the_pool_at_the_curve_price` in `pack_share.rs` checks. Some of
        // these small ones open above it, and there a round trip can pay.
        let launch = &coin.launch;
        let opening = u128::from(quote.graduation_sol_reserve) * u128::from(virtual_tokens);
        let last = u128::from(virtual_sol) * u128::from(launch.pool_tokens);
        if opening > last || launch.virtual_tokens_0 < launch.curve_tokens + launch.pool_tokens {
            return Some(quote.tokens_out);
        }
    } else {
        // A buy that leaves nothing on the curve has to graduate the coin.
        assert!(coin.phase == Phase::Pool || after.curve_sold < after.launch.curve_tokens);
        assert!(product(&after) >= product(coin));
    }
    for sell_age in [age, Some(LAUNCH_FEE_SLOTS)] {
        match after.quote_sell(quote.tokens_out, sell_age) {
            Ok(back) => {
                assert!(back.sol_out <= sol_in);
                seen.round_trips += 1;
                seen.round_trips_into_the_pool += u64::from(quote.graduates);
            }
            Err(error) => assert_eq!(error, MathError::ZeroOutput),
        }
    }
    Some(quote.tokens_out)
}

/// What the seller gets, or `None` when the sell is refused.
fn check_sell(coin: &CoinState, tokens_in: u64, age: Option<u64>) -> Option<u64> {
    let quoted = coin.quote_sell(tokens_in, age);
    let mut after = *coin;
    assert_eq!(after.sell(tokens_in, 0, age), quoted);
    let quote = match quoted {
        Ok(quote) => quote,
        Err(error) => {
            // The curve can't take back more than it sold.
            if error != MathError::InsufficientReserve {
                check_refusal(coin, &after, error);
            }
            assert_eq!(*coin, after);
            return None;
        }
    };
    assert_eq!(lamports(&after) + quote.sol_out, lamports(coin));
    assert_eq!(tokens(&after), tokens(coin) + tokens_in);
    assert_eq!(
        after.venue_fees,
        coin.venue_fees + quote.venue_fee + quote.launch_fee
    );
    assert_eq!(after.creator_fees, coin.creator_fees + quote.creator_fee);
    assert_eq!(
        after.held_for_pool,
        coin.held_for_pool + quote.redirected_fee
    );
    assert!(product(&after) >= product(coin));
    assert!(coin.phase == Phase::Curve || after.sol_reserve > 0);
    Some(quote.sol_out)
}

/// A larger amount never gets less.
fn check_trades(
    coin: &CoinState,
    sol: RangeInclusive<u64>,
    tokens: RangeInclusive<u64>,
    seen: &mut Seen,
) {
    for age in AGES {
        let mut last = 0;
        for sol_in in sol.clone() {
            if let Some(tokens_out) = check_buy(coin, sol_in, age, seen) {
                assert!(tokens_out >= last);
                last = tokens_out;
            }
        }
        let mut last = 0;
        for tokens_in in tokens.clone() {
            if let Some(sol_out) = check_sell(coin, tokens_in, age) {
                assert!(sol_out >= last);
                last = sol_out;
            }
        }
    }
}

/// What a share is worth, in SOL and in tokens, never falls.
fn check_share_value(before: &CoinState, after: &CoinState) {
    let (old, new) = (
        u128::from(before.lp_shares_total),
        u128::from(after.lp_shares_total),
    );
    assert!(u128::from(after.sol_reserve) * old >= u128::from(before.sol_reserve) * new);
    assert!(u128::from(after.pool_tokens) * old >= u128::from(before.pool_tokens) * new);
}

fn check_add(coin: &CoinState, sol_in: u64, seen: &mut Seen) {
    let quoted = coin.quote_add_liquidity(sol_in);
    let mut after = *coin;
    assert_eq!(after.add_liquidity(sol_in, u64::MAX, 0), quoted);
    let quote = match quoted {
        Ok(quote) => quote,
        Err(error) => return check_refusal(coin, &after, error),
    };
    assert_eq!(lamports(&after), lamports(coin) + sol_in);
    assert_eq!(tokens(&after), tokens(coin) + quote.tokens_in);
    check_share_value(coin, &after);
    let back = after.quote_remove_liquidity(quote.shares).unwrap();
    assert!(back.sol_out <= sol_in && back.tokens_out <= quote.tokens_in);
    seen.adds += 1;
}

fn check_remove(
    coin: &CoinState,
    shares: u64,
    seen: &mut Seen,
) -> Option<(CoinState, RemoveQuote)> {
    let quoted = coin.quote_remove_liquidity(shares);
    let mut after = *coin;
    assert_eq!(after.remove_liquidity(shares, 0, 0), quoted);
    let quote = match quoted {
        Ok(quote) => quote,
        Err(error) => {
            check_refusal(coin, &after, error);
            return None;
        }
    };
    assert_eq!(lamports(&after) + quote.sol_out, lamports(coin));
    assert_eq!(tokens(&after) + quote.tokens_out, tokens(coin));
    check_share_value(coin, &after);
    assert!(after.sol_reserve > 0 && after.pool_tokens > 0);
    seen.paying_removes += u64::from(quote.sol_out > 0 && quote.tokens_out > 0);
    Some((after, quote))
}

/// Two removes never pay more than one of the same size.
fn check_removes(coin: &CoinState, sizes: &[u64], seen: &mut Seen) {
    let unlocked = coin.lp_shares_total - LOCKED_SHARES;
    for &first in sizes {
        let Some((after, one)) = check_remove(coin, first, seen) else {
            continue;
        };
        for &second in sizes.iter().filter(|&&second| first + second <= unlocked) {
            if let Ok(two) = after.quote_remove_liquidity(second) {
                let whole = coin.quote_remove_liquidity(first + second).unwrap();
                assert!(one.sol_out + two.sol_out <= whole.sol_out);
                assert!(one.tokens_out + two.tokens_out <= whole.tokens_out);
            }
        }
    }
}

/// Two sells never pay more than one of the same size.
fn check_split_sells(coin: &CoinState, sizes: impl Iterator<Item = u64> + Clone, seen: &mut Seen) {
    for age in [None, Some(0), Some(150), Some(299), Some(300)] {
        for first in sizes.clone() {
            for second in sizes.clone() {
                let mut after = *coin;
                if let (Ok(whole), Ok(one), Ok(two)) = (
                    coin.quote_sell(first + second, age),
                    after.sell(first, 0, age),
                    after.quote_sell(second, age),
                ) {
                    assert!(one.sol_out + two.sol_out <= whole.sol_out);
                    seen.split_sells += 1;
                }
            }
        }
    }
}

/// Every amount up to 2,000 lamports, in every slot of the launch window and after it.
#[test]
#[ignore = "slow"]
fn every_small_fee() {
    for age in (0..=LAUNCH_FEE_SLOTS).map(Some).chain([None]) {
        let mut most_left = 0;
        for gross in 1..=2_000 {
            let total = total_fee(gross, age).unwrap();
            let fee = fee_of(gross).unwrap();
            assert!(1 <= fee && fee <= total && total <= gross);
            // A larger amount never leaves less, and `gross` is the smallest that leaves this much.
            let left = gross - total;
            assert!(left >= most_left);
            for net in most_left + 1..=left {
                assert_eq!(gross_for_net(net, age), Ok(gross));
            }
            most_left = left;
        }
    }
}

/// Every curve of up to 12 virtual tokens and 6 virtual lamports, with up to 24 lamports in its
/// reserve. Its pool gets 1 or 3 tokens and the packs 0 or 1, and 0 or 5 lamports are held.
#[test]
#[ignore = "slow"]
fn every_small_curve() {
    let mut seen = Seen::default();
    for virtual_tokens_0 in 2..=12 {
        for curve_tokens in 1..virtual_tokens_0 {
            for (pool_tokens, pack_tokens) in [(1, 0), (1, 1), (3, 0), (3, 1)] {
                let launch = LaunchParams {
                    curve_tokens,
                    pool_tokens,
                    virtual_tokens_0,
                    pack_tokens,
                };
                for virtual_sol_0 in 1..=6 {
                    let new = CoinState::launched(virtual_sol_0, launch);
                    for curve_sold in 0..=curve_tokens {
                        for sol_reserve in 0..=24 {
                            for (fees_to_pool, held_for_pool) in
                                [(false, 0), (false, 5), (true, 0), (true, 5)]
                            {
                                let coin = CoinState {
                                    curve_sold,
                                    sol_reserve,
                                    fees_to_pool,
                                    held_for_pool,
                                    ..new
                                };
                                if product(&coin) >= product(&new) {
                                    check_trades(&coin, 0..=60, 0..=12, &mut seen);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    assert!(seen.graduations > 0 && seen.round_trips > 0 && seen.round_trips_into_the_pool > 0);
}

fn pool(sol_reserve: u64, pool_tokens: u64, shares: u64, redirected: bool, held: u64) -> CoinState {
    CoinState {
        phase: Phase::Pool,
        curve_sold: SMALL_LAUNCH.curve_tokens,
        sol_reserve,
        pool_tokens,
        lp_shares_total: LOCKED_SHARES + shares,
        fees_to_pool: redirected,
        held_for_pool: held,
        ..CoinState::launched(1, SMALL_LAUNCH)
    }
}

/// Every pool of up to 24 lamports and 24 tokens, with a few shares and with very many.
#[test]
#[ignore = "slow"]
fn every_small_pool() {
    let many = [
        999,
        LOCKED_SHARES / 2 + 1,
        LOCKED_SHARES,
        3 * LOCKED_SHARES + 7,
    ];
    let mut seen = Seen::default();
    for sol_reserve in 1..=24 {
        for pool_tokens in 1..=24 {
            for (redirected, held) in [(false, 0), (false, 5), (true, 0), (true, 5)] {
                for shares in (0..=12).chain(many) {
                    let coin = pool(sol_reserve, pool_tokens, shares, redirected, held);
                    check_trades(&coin, 0..=60, 0..=40, &mut seen);
                    (0..=30).for_each(|sol_in| check_add(&coin, sol_in, &mut seen));
                    let sizes: Vec<u64> = if shares <= 12 {
                        (0..=shares).collect()
                    } else {
                        let (quarter, third, half) = (shares / 4, shares / 3, shares / 2);
                        vec![0, 1, quarter, third, half, shares - 1, shares]
                    };
                    check_removes(&coin, &sizes, &mut seen);
                }
            }
        }
    }
    assert!(seen.round_trips > 0 && seen.adds > 0 && seen.paying_removes > 0);
}

/// Trades large enough that no part of the fee rounds to zero. The larger buys graduate the coin and
/// spend the rest in its pool.
#[test]
#[ignore = "slow"]
fn curves_where_every_part_of_the_fee_is_paid() {
    let mut seen = Seen::default();
    for (curve_sold, sol_reserve, pack_tokens) in
        [(900, 2_000, 0), (931, 2_063, 7), (963, 2_031, 0)]
    {
        let launch = LaunchParams {
            curve_tokens: 1_000,
            pool_tokens: 500,
            virtual_tokens_0: 1_500,
            pack_tokens,
        };
        for held_for_pool in [0, 100] {
            for fees_to_pool in [false, true] {
                let coin = CoinState {
                    curve_sold,
                    sol_reserve,
                    held_for_pool,
                    fees_to_pool,
                    ..CoinState::launched(1_000, launch)
                };
                let bought = coin.quote_buy(2_000, Some(LAUNCH_FEE_SLOTS)).unwrap();
                assert!(bought.graduates && bought.curve_venue_fee > 0);
                assert!(bought.pool_venue_fee > 1 && bought.pool_lp_fee > 0);
                assert_eq!(bought.curve_redirected_fee > 0, fees_to_pool);
                assert_eq!(bought.pool_creator_fee > 0, !fees_to_pool);
                check_trades(&coin, 1..=2_100, 650..=800, &mut seen);
            }
        }
    }
    assert!(seen.round_trips_into_the_pool > 0);
}

/// Trades large enough that no part of the fee rounds to zero.
#[test]
#[ignore = "slow"]
fn pools_where_every_part_of_the_fee_is_paid() {
    let mut seen = Seen::default();
    for sol_reserve in [2_000, 2_007, 5_000] {
        for pool_tokens in [1_000, 1_007, 3_000] {
            for held in [0, 100, 500] {
                for redirected in [false, true] {
                    let coin = pool(sol_reserve, pool_tokens, 1_000, redirected, held);
                    let bought = coin.quote_buy(650, None).unwrap();
                    assert!(bought.pool_venue_fee > 0 && bought.pool_lp_fee > 0);
                    assert_eq!(bought.pool_redirected_fee > 0, redirected);
                    assert_eq!(bought.pool_creator_fee > 0, !redirected);
                    let sold = coin.quote_sell(650, None).unwrap();
                    assert!(sold.venue_fee > 0 && sold.lp_token_fee > 0);
                    assert_eq!(sold.creator_fee > 0, !redirected);
                    check_trades(&coin, 650..=800, 650..=800, &mut seen);
                }
            }
        }
    }
    for sol_reserve in (2_000..=2_063).step_by(9) {
        for pool_tokens in (1_000..=1_063).step_by(9) {
            for redirected in [false, true] {
                let coin = pool(sol_reserve, pool_tokens, 0, redirected, 0);
                check_split_sells(&coin, (650..=681).step_by(7), &mut seen);
            }
        }
    }
    assert!(seen.round_trips > 0 && seen.split_sells > 10_000);
}
