//! Proofs with the Kani model checker. Run them with `cargo kani -p oc-math`.
//!
//! Each holds for every amount its inputs can take. `kani::cover!` reports whether a proof reaches the
//! case it is about. An unreached case doesn't fail the proof: look for
//! `N of N cover properties satisfied` in the output.

use super::*;

/// On the curve.
#[kani::proof]
fn split_fee_adds_up() {
    let fee: u64 = kani::any();
    let (venue, creator) = split_fee(fee, CURVE_VENUE_BPS, FEE_BPS).unwrap();
    assert!(u128::from(venue) == u128::from(fee) * 60 / 100);
    assert!(u128::from(venue) + u128::from(creator) == u128::from(fee));
}

/// The creator gets what the venue's and the pool's part of a buy's fee leave.
#[kani::proof]
fn pool_buy_fee_covers_its_parts() {
    let fee: u64 = kani::any();
    let venue = part_rounded_down(fee, POOL_VENUE_BPS, FEE_BPS).unwrap();
    let pool = part_rounded_down(fee, POOL_LP_BPS, FEE_BPS).unwrap();
    assert!(u128::from(venue) == u128::from(fee) * 32 / 100);
    assert!(u128::from(pool) == u128::from(fee) * 20 / 100);
    assert!(u128::from(venue) + u128::from(pool) <= u128::from(fee));
}

/// Of the 0.8% that a pool sell pays in SOL.
#[kani::proof]
fn split_pool_sell_fee_adds_up() {
    let fee: u64 = kani::any();
    let (venue, creator) = split_fee(fee, POOL_VENUE_BPS, FEE_BPS - POOL_LP_BPS).unwrap();
    assert!(u128::from(venue) == u128::from(fee) * 32 / 80);
    assert!(u128::from(venue) + u128::from(creator) == u128::from(fee));
}

/// Each takes what it should from where it should and changes nothing else. The fields that aren't
/// named here are those of a new coin.
#[kani::proof]
fn claim_sweep_and_redirect_conserve_lamports() {
    let coin = CoinState {
        sol_reserve: kani::any(),
        creator_fees: kani::any(),
        venue_fees: kani::any(),
        held_for_pool: kani::any(),
        fees_to_pool: kani::any(),
        ..CoinState::launched(30 * SOL, launch_params(0).unwrap())
    };
    // An account can't hold more lamports than a number holds.
    let before = coin.tracked_lamports();
    kani::assume(before.is_ok());
    let before = before.unwrap();
    let event_seq = coin.event_seq + 1;
    let paid: u64 = kani::any();

    let mut claimed = coin;
    if claimed.claim_creator_fees(paid).is_ok() {
        let creator_fees = coin.creator_fees - paid;
        assert!(
            claimed
                == CoinState {
                    creator_fees,
                    event_seq,
                    ..coin
                }
        );
        assert!(claimed.tracked_lamports() == Ok(before - paid));
        kani::cover!(paid > 0 && creator_fees > 0);
    } else {
        assert!(paid > coin.creator_fees && claimed == coin);
    }

    let mut swept = coin;
    if swept.sweep_venue_fees(paid).is_ok() {
        let venue_fees = coin.venue_fees - paid;
        assert!(
            swept
                == CoinState {
                    venue_fees,
                    event_seq,
                    ..coin
                }
        );
        assert!(swept.tracked_lamports() == Ok(before - paid));
        kani::cover!(paid > 0 && venue_fees > 0);
    } else {
        assert!(paid > coin.venue_fees && swept == coin);
    }

    let mut redirected = coin;
    assert!(redirected.redirect_creator_fees() == Ok(coin.creator_fees));
    let held_for_pool = coin.held_for_pool + coin.creator_fees;
    assert!(
        redirected
            == CoinState {
                creator_fees: 0,
                held_for_pool,
                fees_to_pool: true,
                event_seq,
                ..coin
            }
    );
    assert!(redirected.tracked_lamports() == Ok(before));
}

/// Any four cards, whatever was claimed before them, and wherever in the window they fall.
#[kani::proof]
fn four_claims_in_one_window_never_exceed_the_cap() {
    let cap = kani::any_where(|cap: &u64| *cap <= TOTAL_SUPPLY);
    // All that counts is how many buckets lie between two claims, and four are the same as more. So
    // the first claim can always fall in bucket 4.
    let first_slot =
        4 * PACK_WINDOW_SUB_SLOTS + kani::any_where(|slot: &u64| *slot < PACK_WINDOW_SUB_SLOTS);
    let mut slot = first_slot;
    let mut last_bucket = kani::any_where(|bucket: &u64| *bucket <= 4);
    let mut buckets: [u32; PACK_WINDOW_BUCKETS] = kani::any();
    let mut claimed = 0;

    for _ in 0..4 {
        let card = [1, 10, 1_000, 10_000][kani::any_where(|kind: &usize| *kind < 4)];
        let amount = card * CARD_UNIT;
        if pack_window_try_claim(&mut last_bucket, &mut buckets, slot, amount, cap).unwrap() {
            claimed += amount;
        }
        slot =
            kani::any_where(|next: &u64| slot <= *next && *next < first_slot + PACK_WINDOW_SLOTS);
    }
    assert!(claimed <= cap);
    kani::cover!(claimed > 0 && claimed == cap);
}
