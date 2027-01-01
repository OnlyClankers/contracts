//! The part of a coin's supply that is set aside for its card packs.

use oc_math::*;

/// The program's settings allow pack shares of up to 10%.
const MOST: u16 = 1_000;

fn millions(tokens: u64) -> u64 {
    tokens * 1_000_000 * TOKEN
}

#[test]
fn the_pack_share_comes_off_the_supply_first() {
    let none = launch_params(0).unwrap();
    assert_eq!(none.pack_tokens, 0);
    assert_eq!(none.curve_tokens, 793_100_000 * TOKEN);
    assert_eq!(none.pool_tokens, 206_900_000 * TOKEN);
    assert_eq!(none.virtual_tokens_0, millions(1_073));

    let ten_percent = launch_params(1_000).unwrap();
    assert_eq!(ten_percent.pack_tokens, millions(100));
    assert_eq!(ten_percent.curve_tokens, 713_790_000 * TOKEN);
    assert_eq!(ten_percent.pool_tokens, 186_210_000 * TOKEN);
    assert_eq!(ten_percent.virtual_tokens_0, 965_700_000 * TOKEN);
}

#[test]
fn every_pack_share_graduates_at_the_same_amount_of_sol() {
    for share_bps in 0..=MOST {
        let launch = launch_params(share_bps).unwrap();
        assert_eq!(
            launch.pack_tokens + launch.curve_tokens + launch.pool_tokens,
            TOTAL_SUPPLY,
        );
        let mut coin = CoinState::launched(30 * SOL, launch);
        let quote = coin.buy(100 * SOL, 0, Some(LAUNCH_FEE_SLOTS)).unwrap();
        assert!(quote.graduates);
        assert_eq!(quote.curve_net, 85_005_359_057);
        assert_eq!(coin.curve_sold, launch.curve_tokens);
    }
}

/// The price is SOL per token on both sides: the curve's virtual reserves after its last buy, and
/// the new pool's.
#[test]
fn every_pack_share_opens_the_pool_at_the_curve_price() {
    for share_bps in 0..=MOST {
        let launch = launch_params(share_bps).unwrap();
        let virtual_tokens = launch.virtual_tokens_0 - launch.curve_tokens;
        // Cross-multiplied: the pool's price is at most the curve's and at least 99.99% of it.
        let pool = u128::from(launch.curve_tokens) * u128::from(virtual_tokens);
        let curve = u128::from(launch.pool_tokens) * u128::from(launch.virtual_tokens_0);
        assert!(pool <= curve && pool * 10_000 >= curve * 9_999);
    }
}
