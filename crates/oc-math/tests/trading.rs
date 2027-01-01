//! Buying and selling on the curve and in the pool.

mod common;

use common::SplitMix64;
use oc_math::*;

#[test]
fn a_trade_too_small_to_pay_out_is_refused() {
    let new = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    let mut coin = new;
    assert_eq!(coin.buy(0, 0, None), Err(MathError::ZeroAmount));
    assert_eq!(coin.sell(0, 0, None), Err(MathError::ZeroAmount));
    // The fee takes the only lamport.
    assert_eq!(coin.buy(1, 0, None), Err(MathError::ZeroOutput));
    assert_eq!(coin, new);

    // One base unit is worth less than a lamport, on the curve and in the pool.
    coin.buy(SOL, 0, None).unwrap();
    assert_eq!(coin.sell(1, 0, None), Err(MathError::ZeroOutput));
    coin.buy(100 * SOL, 0, Some(LAUNCH_FEE_SLOTS)).unwrap();
    assert_eq!(coin.phase, Phase::Pool);
    assert_eq!(coin.sell(1, 0, None), Err(MathError::ZeroOutput));
    assert_eq!(coin.buy(1, 0, None), Err(MathError::ZeroOutput));
}

/// The whole curve costs 85,005,359,057 lamports, which is 85,863,999,048 with the 1% fee.
#[test]
fn a_first_buy_can_take_the_whole_curve_and_no_more() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    assert_eq!(
        coin.buy(85_863_999_049, 0, None),
        Err(MathError::DevBuyExceedsCurve)
    );
    assert_eq!(
        coin,
        CoinState::launched(30 * SOL, launch_params(0).unwrap())
    );

    let quote = coin.buy(85_863_999_048, 0, None).unwrap();
    assert!(quote.graduates);
    assert_eq!(quote.tokens_out, CURVE_TOKENS);
    assert_eq!((quote.curve_fee, quote.pool_gross), (858_639_991, 0));
    assert_eq!(coin.phase, Phase::Pool);
    assert_eq!(coin.sol_reserve, 85_005_359_057);
    assert_eq!(coin.pool_tokens, POOL_TOKENS);
}

/// The curve has 3 of its 5 virtual tokens for sale against 1 virtual lamport. A buy of 3 lamports
/// pays 1 as the fee, and the other 2 are worth 5 × 2 ÷ (1 + 2) = 3 tokens, rounded down: all that
/// is left.
#[test]
fn a_buy_that_gets_exactly_the_last_tokens_graduates_the_coin() {
    let launch = LaunchParams {
        curve_tokens: 3,
        pool_tokens: 2,
        virtual_tokens_0: 5,
        pack_tokens: 0,
    };
    let mut coin = CoinState::launched(1, launch);
    let quote = coin.buy(3, 3, Some(LAUNCH_FEE_SLOTS)).unwrap();
    assert_eq!((quote.tokens_out, quote.pool_gross), (3, 0));
    assert_eq!(coin.phase, Phase::Pool);
    assert_eq!((coin.sol_reserve, coin.pool_tokens), (2, 2));
}

/// A buy whose net is the virtual reserve gives exactly half the virtual tokens, with nothing
/// rounded away.
#[test]
fn a_sell_can_take_the_whole_reserve() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    let gross = gross_for_net(30 * SOL, None).unwrap();
    let bought = coin.buy(gross, 0, None).unwrap();
    assert_eq!(bought.tokens_out, VIRTUAL_TOKENS_0 / 2);
    assert_eq!(coin.sol_reserve, 30 * SOL);

    let sold = coin.sell(bought.tokens_out, 0, None).unwrap();
    assert_eq!(sold.sol_gross, 30 * SOL);
    assert_eq!((coin.sol_reserve, coin.curve_sold), (0, 0));
}

/// A coin somewhere between its launch and a large pool, as buys with real amounts leave it.
fn random_coin(rng: &mut SplitMix64) -> CoinState {
    let launch = launch_params(rng.below(1_001) as u16).unwrap();
    let mut coin = CoinState::launched(rng.amount(12), launch);
    for _ in 0..rng.below(4) {
        let slot_age = Some(rng.below(2 * LAUNCH_FEE_SLOTS));
        // One buy in four is large enough to end most curves.
        let max_digits = if rng.below(4) == 0 { 15 } else { 11 };
        let _ = coin.buy(rng.amount(max_digits), 0, slot_age);
        if rng.below(4) == 0 {
            coin.redirect_creator_fees().unwrap();
        }
    }
    if coin.phase == Phase::Pool {
        let _ = coin.add_liquidity(rng.amount(13), u64::MAX, 0);
    }
    coin
}

/// `exhaustive.rs` checks the same with every small amount.
#[test]
fn nobody_gains_with_real_amounts() {
    let mut rng = SplitMix64::new(0x6A1A);
    let (mut buys, mut graduations, mut sells, mut splits, mut adds) = (0, 0, 0, 0, 0);
    for _ in 0..200_000 {
        let coin = random_coin(&mut rng);
        let slot_age = Some(rng.below(2 * LAUNCH_FEE_SLOTS));

        // A larger buy gets at least as much, and selling it all again never pays.
        let sol_in = rng.amount(13);
        let more = sol_in + rng.amount(12);
        if let (Ok(small), Ok(large)) = (
            coin.quote_buy(sol_in, slot_age),
            coin.quote_buy(more, slot_age),
        ) {
            assert!(small.tokens_out <= large.tokens_out);
            let mut after = coin;
            after.buy(sol_in, 0, slot_age).unwrap();
            if let Ok(back) = after.quote_sell(small.tokens_out, Some(LAUNCH_FEE_SLOTS)) {
                assert!(back.sol_out <= sol_in);
            }
            buys += 1;
            graduations += u32::from(small.graduates);
        }

        // A larger sell gets at least as much, and two sells no more than one of the same size.
        let first = rng.amount(14);
        let second = rng.amount(14);
        if let (Ok(one), Ok(whole)) = (
            coin.quote_sell(first, slot_age),
            coin.quote_sell(first + second, slot_age),
        ) {
            assert!(one.sol_out <= whole.sol_out);
            sells += 1;
            let mut after = coin;
            after.sell(first, 0, slot_age).unwrap();
            if let Ok(two) = after.quote_sell(second, slot_age) {
                assert!(one.sol_out + two.sol_out <= whole.sol_out);
                splits += 1;
            }
        }

        // Liquidity comes back as at most what was added, at once or in two parts.
        let mut after = coin;
        if let Ok(added) = after.add_liquidity(sol_in, u64::MAX, 0) {
            let part = 1 + rng.below(added.shares);
            let whole = after.quote_remove_liquidity(added.shares).unwrap();
            assert!(whole.sol_out <= sol_in && whole.tokens_out <= added.tokens_in);
            let one = after.remove_liquidity(part, 0, 0).unwrap();
            if let Ok(two) = after.quote_remove_liquidity(added.shares - part) {
                assert!(one.sol_out + two.sol_out <= whole.sol_out);
                assert!(one.tokens_out + two.tokens_out <= whole.tokens_out);
            }
            adds += 1;
        }
    }
    let seen = [buys, graduations, sells, splits, adds];
    assert!(seen.iter().all(|&count| count > 5_000), "{seen:?}");
}

fn product(coin: &CoinState) -> u128 {
    match coin.phase {
        Phase::Curve => {
            u128::from(coin.launch.virtual_tokens_0 - coin.curve_sold)
                * u128::from(coin.virtual_sol_0 + coin.sol_reserve)
        }
        Phase::Pool => u128::from(coin.sol_reserve) * u128::from(coin.pool_tokens),
    }
}

/// 12,000 random steps on each of four coins. Nobody sells tokens they don't hold.
#[test]
fn no_history_lowers_the_product_of_the_reserves() {
    for (seed, max_digits, pack_share_bps, in_launch_window, may_graduate) in [
        (0xDA1A, 7, 0, false, false),
        (0xBEEF, 11, 0, false, true),
        (0xCA5E, 7, 1_000, true, false),
        (0xF00D, 11, 1_000, true, true),
    ] {
        let mut rng = SplitMix64::new(seed);
        let launch = launch_params(pack_share_bps).unwrap();
        let mut coin = CoinState::launched(30 * SOL, launch);
        let mut held = 0;
        let mut sold_on_the_curve = false;
        for _ in 0..12_000 {
            let before = coin;
            let age = if in_launch_window && rng.below(3) != 0 {
                rng.below(LAUNCH_FEE_SLOTS)
            } else {
                LAUNCH_FEE_SLOTS
            };
            match rng.below(100) {
                0..=49 => {
                    // Large enough to end the curve.
                    let sol_in = if may_graduate && rng.below(50) == 0 {
                        1_000 * SOL
                    } else {
                        rng.amount(max_digits)
                    };
                    if let Ok(quote) = coin.buy(sol_in, 0, Some(age)) {
                        held += quote.tokens_out;
                    }
                }
                50..=79 if held > 0 => {
                    let tokens_in = if rng.below(4) == 0 {
                        held
                    } else {
                        rng.below(held) + 1
                    };
                    if coin.sell(tokens_in, 0, Some(age)).is_ok() {
                        held -= tokens_in;
                    }
                }
                80..=94 => {
                    coin.claim_creator_fees(rng.below(coin.creator_fees + 1))
                        .unwrap();
                }
                95 if pack_share_bps > 0 => {
                    coin.redirect_creator_fees().unwrap();
                }
                96..=99 => {
                    coin.sweep_venue_fees(rng.below(coin.venue_fees + 1))
                        .unwrap();
                }
                _ => {}
            }
            assert!(coin.phase != before.phase || product(&coin) >= product(&before));
            sold_on_the_curve |= coin.phase == Phase::Curve && coin.curve_sold > 0;
        }
        assert!(sold_on_the_curve);
        assert_eq!(coin.phase == Phase::Pool, may_graduate);
    }
}
