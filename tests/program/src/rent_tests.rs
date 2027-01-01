//! Coins that were launched while Solana's rent was low, after it went up. Solana lowers its rent in steps from 6,960
//! lamports a byte, and has a switch that sets it back. An account from before then holds less than the new minimum.
//! The network accepts that until a transaction lowers the account's balance and leaves it below. So a payout takes
//! only what leaves today's minimum in the coin's account.

use crate::crew_pay_tests::{accrue_creator_fees, launch_crew, launch_fixture, member};
use crate::events::{
    expect_creator_fees_claimed, expect_crew_fees_claimed, expect_trade, expect_venue_fees_swept,
};
use crate::harness::{expect_error_named, failure_name, send, set_rent, with_rent_at_setup};
use crate::ix;
use crate::market::Market;
use crate::setup::{coin_address, lamports_of, COIN_LEN};
use crate::valid_calls::{instructions_of, valid_call};

use oc_math::SOL;
use solana_keypair::Signer;

/// Lamports a byte at the launch: the third and the last step down.
const LOW: [u64; 2] = [2_575, 696];
/// Lamports a byte that the switch sets again.
const HIGH: u64 = 6_960;

/// Every instruction works on a coin and on records that were made at the low rent.
#[test]
fn every_instruction_lands_after_a_rent_rise() {
    let mut refused = Vec::new();
    for low in LOW {
        for (name, _) in instructions_of("onlyclankers") {
            let mut call = with_rent_at_setup(low, || valid_call(&name));
            set_rent(&mut call.svm, HIGH);
            if let Err(failed) = call.run() {
                refused.push(format!("{low}: {name}: {:?}", failed.err));
            }
        }
    }
    assert!(refused.is_empty(), "{refused:#?}");
}

/// A coin at the low rent, past its launch window, with a treasury that can receive any amount.
fn coin_at(rent: u64) -> Market {
    with_rent_at_setup(rent, || {
        let mut market = Market::on_the_curve();
        let treasury = market.f.config.treasury;
        market.f.env.svm.airdrop(&treasury, SOL).expect("SOL");
        market
    })
}

/// The least that the coin's account can hold today.
fn minimum(market: &Market) -> u64 {
    market
        .f
        .env
        .svm
        .minimum_balance_for_rent_exemption(COIN_LEN)
}

/// The coin's account holds its rent and what it owes, and nothing that belongs to nobody.
#[track_caller]
fn check_books(market: &Market) {
    let owed = market.state().tracked_lamports().expect("what it owes");
    let coin = market.read();
    assert_eq!(market.lamports(&market.coin), coin.rent_floor + owed);
}

/// The last seller of a small coin goes without what the coin's account needs today. The unclaimed fees stay owed, and
/// can be claimed once somebody has bought again.
#[test]
fn the_last_sell_pays_what_todays_rent_leaves() {
    for low in LOW {
        let mut market = coin_at(low);
        let creator = market.creator.insecure_clone();
        market.buy(&creator, SOL / 100);
        let floor = market.read().rent_floor;
        set_rent(&mut market.f.env.svm, HIGH);

        let wallet = creator.pubkey();
        let tokens = market.tokens(&wallet);
        let state = market.state();
        let quote = state.quote_sell(tokens, market.age());
        let quote = quote.expect("oc_math's sell").sol_out;
        let paid = market.lamports(&market.coin) - minimum(&market);
        assert!(0 < paid && paid < quote);

        // The seller's limit counts what is really paid.
        let sell = |min_sol_out| ix::sell(&wallet, &market.mint, tokens, min_sol_out);
        let (too_much, all) = (sell(paid + 1), sell(paid));
        expect_error_named(market.send(&creator, too_much), "SlippageExceeded");
        let before = market.lamports(&wallet);
        let meta = market.send(&creator, all).expect("the sell");
        assert_eq!(market.lamports(&wallet) - before, paid);
        assert_eq!(expect_trade(&meta).sol_amount, paid);

        let coin = market.read();
        assert_eq!(market.lamports(&market.coin), minimum(&market));
        assert_eq!(coin.curve_sold, 0);
        assert_eq!(coin.rent_floor, floor + (quote - paid));
        check_books(&market);

        // No SOL is left that anybody could take out.
        assert!(coin.creator_fees > 0 && coin.venue_fees > 0);
        expect_error_named(market.claim(), "NothingToPay");
        expect_error_named(market.sweep(), "NothingToPay");

        market.try_buy(&creator, SOL / 100).expect("a new buy");
        let owed = market.read();
        let claim = expect_creator_fees_claimed(&market.claim().expect("the claim"));
        assert_eq!(claim.lamports, owed.creator_fees);
        let sweep = expect_venue_fees_swept(&market.sweep().expect("the sweep"));
        assert_eq!(sweep.lamports, owed.venue_fees);
        check_books(&market);
    }
}

/// The seller keeps the tokens until somebody has bought again.
#[test]
fn a_sell_that_could_pay_nothing_is_refused() {
    for low in LOW {
        let mut market = coin_at(low);
        let (creator, other) = (market.creator.insecure_clone(), market.agent(SOL));
        market.buy(&creator, 1_000_000);
        set_rent(&mut market.f.env.svm, HIGH);
        assert!(market.lamports(&market.coin) < minimum(&market));

        let tokens = market.tokens(&creator.pubkey());
        let refused = market.try_sell(&creator, tokens);
        expect_error_named(refused, "ZeroOutput");
        assert_eq!(market.tokens(&creator.pubkey()), tokens);

        market.try_buy(&other, SOL / 10).expect("the other's buy");
        market.try_sell(&creator, tokens).expect("the sell");
        check_books(&market);
    }
}

/// A crew's members are paid in their order for as long as the coin can pay. The rest stays owed to them.
#[test]
fn a_crew_is_paid_what_the_coin_can_pay_and_the_rest_later() {
    for low in LOW {
        let (mut f, second, mint) = with_rent_at_setup(low, || {
            let mut f = launch_fixture();
            let second = member(&mut f).pubkey();
            let members = [(f.lead.pubkey(), 5_000), (second, 5_000)];
            let mint = launch_crew(&mut f, &members);
            (f, second, mint)
        });
        let coin = coin_address(&mint);
        let lead = f.lead.pubkey();
        let wallets = [lead, second];
        let record = ix::crew_address(&mint);
        let claim = ix::public_claim_creator_fees(&coin, &lead, Some(&record), &wallets);
        accrue_creator_fees(&mut f.svm, &coin, SOL / 100);
        set_rent(&mut f.svm, HIGH);
        let minimum = f.svm.minimum_balance_for_rent_exemption(COIN_LEN);
        let half = SOL / 200;
        let left = lamports_of(&f.svm, &coin) - minimum - half;
        assert!(0 < left && left < half);

        let before = lamports_of(&f.svm, &second);
        let payer = f.lead.insecure_clone();
        let sent = send(&mut f.svm, &payer, claim.clone(), &[]);
        let paid = expect_crew_fees_claimed(&sent.expect("the claim"));
        let owed = half - left;
        assert_eq!(paid.payments, [(lead, half, 0), (second, left, owed)]);
        assert_eq!(paid.creator_fees_after, owed);
        assert_eq!(lamports_of(&f.svm, &second) - before, left);
        assert_eq!(lamports_of(&f.svm, &coin), minimum);

        let nothing = send(&mut f.svm, &payer, claim.clone(), &[]);
        expect_error_named(nothing, "NothingToPay");

        accrue_creator_fees(&mut f.svm, &coin, SOL / 100);
        set_rent(&mut f.svm, low);
        let sent = send(&mut f.svm, &payer, claim, &[]);
        let paid = expect_crew_fees_claimed(&sent.expect("the claim"));
        assert_eq!(paid.payments, [(lead, half, 0), (second, half + owed, 0)]);
    }
}

/// Small trades, claims and sweeps in any order, while the rent goes up and down. Each pays what the rent leaves, and is
/// refused only when that is nothing.
#[test]
fn every_payout_gives_all_that_the_rent_leaves() {
    let mut rng = crate::fuzz_tests::Mix::new(0x5E17);
    let (mut short_sells, mut short_payouts) = (0, 0);
    for round in 0..30 {
        let mut market = coin_at(LOW[round % 2]);
        let creator = market.creator.insecure_clone();
        let wallet = creator.pubkey();
        for _ in 0..60 {
            let state = market.state();
            let payable = market
                .lamports(&market.coin)
                .saturating_sub(minimum(&market));
            match rng.below(10) {
                0 => {
                    let rent = [696, 2_575, HIGH][rng.below(3) as usize];
                    set_rent(&mut market.f.env.svm, rent);
                }
                1..=3 => {
                    let lamports = 1_000 + rng.below(6_000_000);
                    market.try_buy(&creator, lamports).expect("the buy");
                }
                4..=6 if market.tokens(&wallet) > 0 => {
                    let held = market.tokens(&wallet);
                    let tokens = if rng.below(2) == 0 {
                        held
                    } else {
                        1 + rng.below(held)
                    };
                    let quote = state.quote_sell(tokens, market.age());
                    let wanted = quote.map_or(0, |quote| quote.sol_out);
                    match market.try_sell(&creator, tokens) {
                        Ok(meta) => {
                            let paid = expect_trade(&meta).sol_amount;
                            assert!(paid > 0);
                            assert_eq!(paid, wanted.min(payable));
                            short_sells += u32::from(paid < wanted);
                        }
                        Err(failure) => {
                            assert_eq!(failure_name(&failure), "ZeroOutput");
                            assert_eq!(wanted.min(payable), 0);
                        }
                    }
                }
                4..=6 => {}
                7 | 8 => {
                    let owed = state.creator_fees;
                    match market.claim() {
                        Ok(meta) => {
                            let paid = expect_creator_fees_claimed(&meta).lamports;
                            assert!(paid > 0);
                            assert_eq!(paid, owed.min(payable));
                            short_payouts += u32::from(paid < owed);
                        }
                        Err(failure) => {
                            assert_eq!(failure_name(&failure), "NothingToPay");
                            assert_eq!(owed.min(payable), 0);
                        }
                    }
                }
                _ => {
                    let owed = state.venue_fees;
                    match market.sweep() {
                        Ok(meta) => {
                            let paid = expect_venue_fees_swept(&meta).lamports;
                            assert!(paid > 0);
                            assert_eq!(paid, owed.min(payable));
                            short_payouts += u32::from(paid < owed);
                        }
                        Err(failure) => {
                            assert_eq!(failure_name(&failure), "NothingToPay");
                            assert_eq!(owed.min(payable), 0);
                        }
                    }
                }
            }
            check_books(&market);
        }
    }
    assert!(short_sells > 0 && short_payouts > 0);
}
