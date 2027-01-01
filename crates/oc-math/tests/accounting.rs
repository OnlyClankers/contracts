//! What a coin's accounts must hold: lamports and tokens.

use oc_math::*;

#[test]
fn a_buy_adds_exactly_what_was_paid() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    assert_eq!(coin.tracked_lamports(), Ok(0));
    coin.buy(SOL, 0, Some(0)).unwrap();
    assert_eq!(coin.tracked_lamports(), Ok(SOL));
}

#[test]
fn a_redirect_moves_lamports_inside_the_coin_only() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.buy(SOL, 0, None).unwrap();
    coin.redirect_creator_fees().unwrap();
    assert!(coin.held_for_pool > 0);
    assert_eq!(coin.tracked_lamports(), Ok(SOL));
}

#[test]
fn tracked_lamports_add_up_the_reserve_and_all_fees() {
    let mut coin = CoinState::launched(30 * SOL, launch_params(0).unwrap());
    coin.sol_reserve = 7;
    coin.creator_fees = 11;
    coin.venue_fees = 13;
    coin.held_for_pool = 17;
    assert_eq!(coin.tracked_lamports(), Ok(48));
}

#[test]
fn a_coin_holds_everything_that_was_not_sold() {
    for pack_share_bps in [0, 1_000] {
        let launch = launch_params(pack_share_bps).unwrap();
        let mut coin = CoinState::launched(30 * SOL, launch);
        assert_eq!(coin.held_tokens(), Ok(TOTAL_SUPPLY));

        let first = coin.buy(SOL, 0, None).unwrap();
        assert_eq!(coin.held_tokens(), Ok(TOTAL_SUPPLY - first.tokens_out));

        // The pack share leaves for its own vault at graduation.
        let last = coin.buy(100 * SOL, 0, Some(LAUNCH_FEE_SLOTS));
        let sold = first.tokens_out + last.unwrap().tokens_out;
        assert_eq!(coin.phase, Phase::Pool);
        assert_eq!(
            coin.held_tokens(),
            Ok(TOTAL_SUPPLY - sold - launch.pack_tokens)
        );
    }
}
