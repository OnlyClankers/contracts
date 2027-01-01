//! The launch fee. With it a trade pays 99% in the first slot, falling to the normal 1% over 300
//! slots.

use oc_math::*;

fn new_coin() -> CoinState {
    CoinState::launched(30 * SOL, launch_params(0).unwrap())
}

#[test]
fn the_rate_falls_from_99_percent_to_1_percent() {
    for (age, fee) in [
        (Some(0), 990_000_000),
        (Some(1), 986_733_334),
        (Some(150), 500_000_000),
        (Some(299), 13_266_667),
        (Some(300), 10_000_000),
        (Some(301), 10_000_000),
        (Some(u64::MAX), 10_000_000),
        (None, 10_000_000),
    ] {
        assert_eq!(total_fee(SOL, age), Ok(fee), "at slot {age:?}");
    }
}

#[test]
fn the_part_above_the_normal_fee_goes_to_the_venue() {
    let mut coin = new_coin();
    let quote = coin.buy(SOL, 0, Some(0)).unwrap();
    assert_eq!(quote.curve_fee, 10_000_000);
    assert_eq!(quote.curve_launch_fee, 980_000_000);
    assert_eq!(quote.curve_net, 10_000_000);
    assert_eq!(quote.tokens_out, 357_547_484_171);
    assert_eq!(coin.sol_reserve, 10_000_000);
    assert_eq!(coin.venue_fees, 986_000_000);
    assert_eq!(coin.creator_fees, 4_000_000);
}

#[test]
fn a_buy_gets_more_the_later_it_comes() {
    for (age, launch_fee, net, tokens_out) in [
        (Some(150), 490_000_000, 500_000_000, 17_590_163_934_426),
        (Some(299), 3_266_667, 986_733_333, 34_168_327_939_926),
        (Some(300), 0, 990_000_000, 34_277_831_558_567),
        (None, 0, 990_000_000, 34_277_831_558_567),
    ] {
        let quote = new_coin().buy(SOL, 0, age).unwrap();
        assert_eq!(quote.curve_fee, 10_000_000);
        assert_eq!(quote.curve_launch_fee, launch_fee);
        assert_eq!((quote.curve_net, quote.tokens_out), (net, tokens_out));
    }
}

#[test]
fn both_fees_round_up_together() {
    for gross in [1, 2, 3] {
        assert_eq!(
            new_coin().buy(gross, 0, Some(0)),
            Err(MathError::ZeroOutput)
        );
    }
    for (gross, age, fee, launch_fee, net) in [
        (100, 0, 1, 98, 1),
        (101, 0, 2, 98, 1),
        (100, 299, 1, 1, 98),
        (101, 299, 2, 0, 99),
    ] {
        let quote = new_coin().buy(gross, 0, Some(age)).unwrap();
        assert_eq!(
            (quote.curve_fee, quote.curve_launch_fee, quote.curve_net),
            (fee, launch_fee, net)
        );
    }
}

#[test]
fn a_sell_inside_the_window_pays_it_too() {
    for (sol_in, age, gross, fee, launch_fee, sol_out) in [
        (10 * SOL, 10, 99_999_999, 1_000_000, 94_733_333, 4_266_666),
        (10 * SOL, 300, 99_999_999, 1_000_000, 0, 98_999_999),
        (SOL, 299, 9_999_999, 100_000, 32_667, 9_867_332),
        (SOL, 300, 9_999_999, 100_000, 0, 9_899_999),
    ] {
        let mut coin = new_coin();
        let bought = coin.buy(sol_in, 0, Some(0)).unwrap();
        let sold = coin.sell(bought.tokens_out, 0, Some(age)).unwrap();
        assert_eq!(
            (sold.sol_gross, sold.fee, sold.launch_fee, sold.sol_out),
            (gross, fee, launch_fee, sol_out)
        );
    }
}

/// A pool sell pays one part of the fee in tokens and the other in SOL. Together they are as much as
/// a sell that pays everything in SOL. The sell is small, so it hardly moves the price.
#[test]
fn both_parts_of_a_pool_sells_fee_add_up() {
    for redirected in [false, true] {
        let mut coin = new_coin();
        coin.buy(100 * SOL, 0, Some(300)).unwrap();
        if redirected {
            coin.redirect_creator_fees().unwrap();
        }
        let tokens = 1_000 * TOKEN;
        let price = u128::from(coin.sol_reserve) * u128::from(tokens)
            / u128::from(coin.pool_tokens + tokens);
        let price = u64::try_from(price).unwrap();
        for age in [0, 1, 150, 298, 299] {
            let quote = coin.quote_sell(tokens, Some(age)).unwrap();
            let kept = price - total_fee(price, Some(age)).unwrap();
            let off = quote.sol_out.abs_diff(kept);
            assert!(
                off <= 2,
                "{} instead of {kept} at slot {age}",
                quote.sol_out
            );
        }
    }
}

#[test]
fn a_sell_that_the_fee_eats_whole_is_refused() {
    let mut coin = new_coin();
    coin.buy(SOL, 0, Some(0)).unwrap();
    assert_eq!(coin.sell(1_787_142, 0, Some(0)), Err(MathError::ZeroOutput));
    let sold = coin.sell(1_787_142, 0, Some(300)).unwrap();
    assert_eq!((sold.sol_gross, sold.fee, sold.sol_out), (50, 1, 49));
}

#[test]
fn a_coin_can_graduate_inside_the_window() {
    let mut coin = new_coin();
    let quote = coin.buy(200 * SOL, 0, Some(299)).unwrap();
    assert!(quote.graduates);
    assert_eq!(quote.curve_gross, 86_148_259_298);
    assert_eq!(quote.curve_fee, 861_482_593);
    assert_eq!(quote.curve_launch_fee, 281_417_648);
    assert_eq!(quote.curve_net, 85_005_359_057);
    assert_eq!(quote.pool_gross, 113_851_740_702);
    assert_eq!(quote.pool_fee, 1_138_517_408);
    assert_eq!(quote.pool_launch_fee, 371_915_686);
    assert_eq!(quote.pool_net, 112_341_307_608);
    assert_eq!(quote.tokens_out, 793_100_000_000_000 + 117_779_625_756_493);
    assert_eq!(coin.sol_reserve, 197_574_370_146);
    assert_eq!(coin.venue_fees, 1_534_548_459);
    assert_eq!(coin.creator_fees, 891_081_395);

    let sold = coin.sell(1_000_000 * TOKEN, 0, Some(299)).unwrap();
    assert_eq!(sold.lp_token_fee, 2_000 * TOKEN);
    assert_eq!(sold.sol_gross, 2_188_002_425);
    assert_eq!((sold.fee, sold.launch_fee), (17_504_020, 7_196_876));
    assert_eq!(sold.sol_out, 2_163_301_529);
    let later = coin.sell(1_000_000 * TOKEN, 0, Some(300)).unwrap();
    assert_eq!(later.launch_fee, 0);
}
