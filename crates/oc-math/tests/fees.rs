//! Fees after the launch window: the rounding, the splits and the claims.

mod common;

use common::SplitMix64;
use oc_math::*;

const AFTER_LAUNCH: Option<u64> = Some(LAUNCH_FEE_SLOTS);

#[test]
fn a_fee_rounds_up() {
    for (gross, fee) in [
        (0, 0),
        (1, 1),
        (99, 1),
        (100, 1),
        (9_999, 100),
        (10_000, 100),
        (10_001, 101),
        (u64::MAX, 184_467_440_737_095_517),
    ] {
        assert_eq!(fee_of(gross), Ok(fee), "fee of {gross}");
    }

    let mut rng = SplitMix64::new(0xA11CE);
    for _ in 0..10_000 {
        let gross = rng.amount(19);
        let fee = u128::from(fee_of(gross).unwrap());
        assert!(fee * 100 >= u128::from(gross) && fee * 100 < u128::from(gross) + 100);
    }
}

/// The venue's part of the 1% rounds down, and the creator gets the rest.
#[test]
fn a_fee_on_the_curve_splits_60_40() {
    let new = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    for (gross, fee, venue, creator) in [
        (100, 1, 0, 1),
        (200, 2, 1, 1),
        (500, 5, 3, 2),
        (601, 7, 4, 3),
        (10_000, 100, 60, 40),
    ] {
        let mut coin = new;
        let bought = coin.buy(gross, 0, AFTER_LAUNCH).unwrap();
        assert_eq!(bought.curve_fee, fee);
        assert_eq!(
            (bought.curve_venue_fee, bought.curve_creator_fee),
            (venue, creator)
        );
        assert_eq!((coin.venue_fees, coin.creator_fees), (venue, creator));
    }

    let mut coin = new;
    let bought = coin.buy(SOL, 0, AFTER_LAUNCH).unwrap();
    let (venue, creator) = (coin.venue_fees, coin.creator_fees);
    let sold = coin.sell(bought.tokens_out, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(sold.fee, sold.sol_gross.div_ceil(100));
    assert_eq!(sold.venue_fee, sold.fee * 60 / 100);
    assert_eq!(sold.creator_fee, sold.fee - sold.venue_fee);
    assert_eq!(coin.venue_fees, venue + sold.venue_fee);
    assert_eq!(coin.creator_fees, creator + sold.creator_fee);
}

/// The venue, the creator and the liquidity providers. What rounding leaves goes to the creator.
#[test]
fn a_fee_of_a_pool_buy_splits_32_48_20() {
    let mut pool = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    pool.buy(100 * SOL, 0, AFTER_LAUNCH).unwrap();
    // So little SOL that a buy of 100 lamports still gets a token.
    pool.sol_reserve = SOL;
    for (fee, venue, creator, providers) in [
        (1, 0, 1, 0),
        (2, 0, 2, 0),
        (4, 1, 3, 0),
        (5, 1, 3, 1),
        (9, 2, 6, 1),
        (10, 3, 5, 2),
        (100, 32, 48, 20),
    ] {
        let mut coin = pool;
        let bought = coin.buy(100 * fee, 0, AFTER_LAUNCH).unwrap();
        assert_eq!(bought.pool_fee, fee);
        assert_eq!(
            (
                bought.pool_venue_fee,
                bought.pool_creator_fee,
                bought.pool_lp_fee
            ),
            (venue, creator, providers)
        );
        assert_eq!(coin.venue_fees, pool.venue_fees + venue);
        assert_eq!(coin.creator_fees, pool.creator_fees + creator);
        assert_eq!(coin.sol_reserve, SOL + 99 * fee + providers);
    }
}

/// The liquidity providers' 0.2% is taken in tokens. Of the other 0.8% the venue gets 32 parts of
/// 80.
#[test]
fn a_pool_sell_pays_the_providers_in_tokens_and_the_rest_in_sol() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.buy(100 * SOL, 0, AFTER_LAUNCH).unwrap();
    coin.sol_reserve = 1_000_000;
    coin.pool_tokens = 1_000_000;
    let (venue, creator) = (coin.venue_fees, coin.creator_fees);

    // 1,000,000 × 9,980 ÷ 1,009,980 = 9,881 lamports, and 0.8% of them is 80, rounded up.
    let sold = coin.sell(10_000, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(sold.lp_token_fee, 20);
    assert_eq!((sold.sol_gross, sold.fee, sold.sol_out), (9_881, 80, 9_801));
    assert_eq!((sold.venue_fee, sold.creator_fee), (32, 48));
    assert_eq!(coin.pool_tokens, 1_010_000);
    assert_eq!(coin.venue_fees, venue + 32);
    assert_eq!(coin.creator_fees, creator + 48);
}

#[test]
fn gross_for_net_is_the_smallest_gross_that_leaves_the_net() {
    let check = |net: u64, slot_age: Option<u64>| {
        let left = |gross: u64| gross - total_fee(gross, slot_age).unwrap();
        let gross = gross_for_net(net, slot_age).unwrap();
        assert!(left(gross) >= net, "{gross} leaves less than {net}");
        assert!(gross == 0 || left(gross - 1) < net, "{gross} is too much");
    };
    let mut rng = SplitMix64::new(0x6105);
    for _ in 0..20_000 {
        let slot_age = [None, Some(rng.below(LAUNCH_FEE_SLOTS))][rng.below(2) as usize];
        check(rng.amount(17), slot_age);
    }
    check(0, None);
    check(u64::MAX / 100 * 99, None);
    assert_eq!(gross_for_net(u64::MAX, None), Err(MathError::MathOverflow));
}

#[test]
fn a_crew_members_payment_rounds_down() {
    assert_eq!(crew_payment(1_000_000, 3_333), Ok(333_300));
    assert_eq!(crew_payment(1_000_000, 3_334), Ok(333_400));
    assert_eq!(crew_payment(1_000, 5_001), Ok(500));
    assert_eq!(crew_payment(1, 5_000), Ok(0));
    assert_eq!(crew_payment(u64::MAX, 10_000), Ok(u64::MAX));
    for share_bps in 0..=10_000 {
        for creator_fees in [1, 9_999, 10_001, 1_234_567_891, u64::MAX] {
            let payment = u128::from(crew_payment(creator_fees, share_bps).unwrap());
            let exact = u128::from(creator_fees) * u128::from(share_bps);
            assert!(payment * 10_000 <= exact && exact < (payment + 1) * 10_000);
        }
    }
}

#[test]
fn a_claim_and_a_sweep_leave_the_rest_on_the_coin() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.creator_fees = 1_000;
    coin.venue_fees = 2_000;
    coin.claim_creator_fees(999).unwrap();
    coin.sweep_venue_fees(1_998).unwrap();
    assert_eq!((coin.creator_fees, coin.venue_fees), (1, 2));

    let before = coin;
    assert_eq!(coin.claim_creator_fees(2), Err(MathError::MathOverflow));
    assert_eq!(coin.sweep_venue_fees(3), Err(MathError::MathOverflow));
    assert_eq!(coin, before);

    coin.claim_creator_fees(1).unwrap();
    coin.sweep_venue_fees(2).unwrap();
    assert_eq!((coin.creator_fees, coin.venue_fees), (0, 0));
}
