//! Sending a coin's creator fees to its pool.

use oc_math::*;

const AFTER_LAUNCH: Option<u64> = Some(LAUNCH_FEE_SLOTS);

/// A coin on its curve after two buys of 1 SOL.
fn curve_coin() -> CoinState {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.buy(SOL, 0, None).unwrap();
    coin.buy(SOL, 0, AFTER_LAUNCH).unwrap();
    coin
}

/// A coin whose curve was sold out by one exact buy.
fn pool_coin() -> CoinState {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.buy(85_863_999_048, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(coin.phase, Phase::Pool);
    coin
}

#[test]
fn on_the_curve_the_creators_part_is_held_for_the_pool() {
    let mut coin = curve_coin();
    assert_eq!(
        (coin.creator_fees, coin.venue_fees),
        (8_000_000, 12_000_000)
    );
    assert_eq!(coin.redirect_creator_fees(), Ok(8_000_000));
    assert_eq!((coin.creator_fees, coin.held_for_pool), (0, 8_000_000));

    let bought = coin.buy(SOL, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(bought.curve_creator_fee, 0);
    assert_eq!(bought.curve_redirected_fee, 4_000_000);
    let sold = coin.sell(1_000_000 * TOKEN, 0, AFTER_LAUNCH).unwrap();
    assert_eq!((sold.creator_fee, sold.redirected_fee), (0, 134_938));
    assert_eq!((coin.creator_fees, coin.held_for_pool), (0, 12_134_938));
}

#[test]
fn the_launch_fee_stays_with_the_venue() {
    let mut coin = curve_coin();
    coin.redirect_creator_fees().unwrap();
    let quote = coin.buy(SOL, 0, Some(0)).unwrap();
    assert_eq!(quote.curve_launch_fee, 980_000_000);
    assert_eq!(quote.curve_redirected_fee, 4_000_000);
    assert_eq!(quote.curve_creator_fee, 0);
    // The venue had 12,000,000 and gets 6,000,000 of the normal fee and the whole launch fee.
    assert_eq!(coin.venue_fees, 998_000_000);
    assert_eq!((coin.creator_fees, coin.held_for_pool), (0, 12_000_000));
}

/// The held SOL would move the price if it all entered the pool at once.
#[test]
fn graduation_does_not_release_what_is_held() {
    let mut coin = curve_coin();
    coin.redirect_creator_fees().unwrap();
    let held = coin.held_for_pool;
    let quote = coin.buy(100 * SOL, 0, AFTER_LAUNCH).unwrap();
    assert!(quote.graduates);
    assert_eq!(quote.drip_lamports, quote.pool_venue_fee / 2);
    assert_eq!(
        coin.held_for_pool,
        held + quote.curve_redirected_fee - quote.drip_lamports
    );
    assert_eq!(
        coin.sol_reserve,
        quote.graduation_sol_reserve
            + quote.pool_net
            + quote.pool_lp_fee
            + quote.pool_redirected_fee
            + quote.drip_lamports
    );
}

#[test]
fn pool_buys_release_it_little_by_little() {
    let mut coin = pool_coin();
    let reserve = coin.sol_reserve;
    assert_eq!(coin.redirect_creator_fees(), Ok(343_455_997));
    assert_eq!(coin.sol_reserve, reserve);

    let bought = coin.buy(SOL, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(bought.pool_venue_fee, 3_200_000);
    assert_eq!(bought.pool_creator_fee, 0);
    assert_eq!(bought.pool_redirected_fee, 4_800_000);
    assert_eq!(bought.drip_lamports, 1_600_000);
    assert_eq!(coin.held_for_pool, 341_855_997);
    // Everything but the venue's part of the fee is in the pool now, and the drip on top.
    assert_eq!(coin.sol_reserve, reserve + SOL - 3_200_000 + 1_600_000);

    let mut buys = 0;
    while coin.held_for_pool > 0 {
        coin.buy(10 * SOL, 0, AFTER_LAUNCH).unwrap();
        buys += 1;
    }
    assert_eq!(buys, 22);
}

/// A pool of 1,000,000 lamports and 1,000,000 base units, and a sell of 10,000: 68 (0.68%) stay in
/// the pool, 9,932 are swapped for 1,000,000 × 9,932 ÷ 1,009,932 = 9,834 lamports, and the venue
/// takes 0.32% of those, rounded up to 32.
#[test]
fn a_pool_sell_leaves_the_creators_part_in_the_pool() {
    let mut coin = pool_coin();
    coin.redirect_creator_fees().unwrap();
    coin.sol_reserve = 1_000_000;
    coin.pool_tokens = 1_000_000;
    let (held, venue) = (coin.held_for_pool, coin.venue_fees);

    let sold = coin.sell(10_000, 0, AFTER_LAUNCH).unwrap();
    assert_eq!(sold.lp_token_fee, 68);
    assert_eq!((sold.sol_gross, sold.fee), (9_834, 32));
    assert_eq!((sold.venue_fee, sold.creator_fee), (32, 0));
    assert_eq!(sold.sol_out, 9_802);
    assert_eq!(coin.pool_tokens, 1_010_000);
    assert_eq!((coin.held_for_pool, coin.venue_fees), (held, venue + 32));
}

#[test]
fn a_provider_gains_nothing_by_joining_just_before_it() {
    let mut coin = pool_coin();
    let sol_in = 10 * coin.sol_reserve;
    let added = coin.add_liquidity(sol_in, u64::MAX, 0).unwrap();
    coin.redirect_creator_fees().unwrap();
    let removed = coin.remove_liquidity(added.shares, 0, 0).unwrap();
    assert!(removed.sol_out <= sol_in && removed.tokens_out <= added.tokens_in);
}

#[test]
fn a_second_redirect_moves_nothing() {
    let mut coin = curve_coin();
    assert_eq!(coin.redirect_creator_fees(), Ok(8_000_000));
    assert_eq!(coin.redirect_creator_fees(), Ok(0));
    assert_eq!(coin.held_for_pool, 8_000_000);
}
