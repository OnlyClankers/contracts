//! The cap on how many pack tokens can be claimed in any 18,000 slots. Claims are counted in buckets
//! of 6,000 slots, so a claim counts for up to 24,000.

use oc_math::*;

const CAP: u64 = 15_000 * CARD_UNIT;

/// The newest bucket's number and the counts, as a coin's record keeps them.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Window(u64, [u32; PACK_WINDOW_BUCKETS]);

impl Window {
    fn claim(&mut self, slot: u64, amount: u64) -> bool {
        pack_window_try_claim(&mut self.0, &mut self.1, slot, amount, CAP).unwrap()
    }
}

#[test]
fn a_full_window_stays_full_for_18_000_slots() {
    // The first and the last slot of a bucket.
    for claimed_at in [0, 5_999] {
        let mut window = Window(0, [0; PACK_WINDOW_BUCKETS]);
        assert!(window.claim(claimed_at, 10_000 * CARD_UNIT));
        assert!(window.claim(claimed_at, 5_000 * CARD_UNIT));
        assert!(!window.claim(claimed_at + 18_000, CARD_UNIT));
        assert!(!window.claim(23_999, CARD_UNIT));
        assert!(window.claim(24_000, CAP));
    }
}

#[test]
fn a_claim_counts_once_while_the_window_moves_on() {
    let mut window = Window(0, [0; PACK_WINDOW_BUCKETS]);
    for slot in [0, 6_000, 12_000] {
        assert!(window.claim(slot, CAP / 3));
    }
    assert!(!window.claim(18_000, CARD_UNIT));
    // The first claim has left the window, the other two have not.
    assert!(window.claim(24_000, CAP / 3));
    assert!(!window.claim(24_000, CARD_UNIT));
}

#[test]
fn a_refused_claim_changes_nothing() {
    let mut window = Window(0, [0; PACK_WINDOW_BUCKETS]);
    assert!(window.claim(0, CARD_UNIT));
    let before = window;
    assert!(!window.claim(6_000, CAP));
    assert_eq!(window, before);
}

#[test]
fn a_cap_between_two_card_units_rounds_down() {
    let mut window = Window(0, [0; PACK_WINDOW_BUCKETS]);
    let mut claim =
        |cap| pack_window_try_claim(&mut window.0, &mut window.1, 0, CARD_UNIT, cap).unwrap();
    assert!(!claim(CARD_UNIT - 1));
    assert!(claim(2 * CARD_UNIT - 1));
    assert!(!claim(2 * CARD_UNIT - 1));
}
