//! A fee redirect takes the creator's fees away, for example from a banned creator. It moves what the creator hasn't
//! claimed, and what the coin earns later, into its pool.

use crate::crew_pay_tests::crew_args;
use crate::events::{
    expect_creator_fees_redirected, expect_creator_fees_restored, CreatorFeesRedirectedEvent,
    CreatorFeesRestoredEvent,
};
use crate::harness::{expect_error_named, send};
use crate::ix::{crew_address, venue_redirect_creator_fees};
use crate::launch_tests::{launch_args, launch_ix, launch_mint};
use crate::market::{Market, MAINNET_VIRTUAL_SOL};
use crate::setup::{admit, coin_address, fixture, read_coin};
use oc_math::{LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_keypair::Signer;

/// What the creator claimed stays with it. The rest waits in the coin until buys move it into the pool.
#[test]
fn a_redirect_takes_only_what_the_creator_has_not_claimed() {
    let mut market = Market::just_launched(MAINNET_VIRTUAL_SOL, 0);
    market.wait(LAUNCH_FEE_SLOTS);
    let agent = market.agent(5 * SOL);
    let creator = market.creator.pubkey();
    // The creator's 40% of a fee of 1%.
    assert_eq!(market.buy(&agent, SOL).creator_fee, 4_000_000);
    let had = market.lamports(&creator);
    market.claim().expect("the claim");
    assert_eq!(market.lamports(&creator) - had, 4_000_000);
    market.buy(&agent, SOL);

    let before = (market.lamports(&creator), market.lamports(&market.coin));
    let reserve = market.read().sol_reserve;
    let meta = market.redirect().expect("the redirect");
    let event = CreatorFeesRedirectedEvent {
        mint: market.mint,
        moved: 4_000_000,
        held_for_pool_after: 4_000_000,
        slot: market.slot(),
        // After the launch, two buys and a claim.
        seq: 4,
    };
    assert_eq!(expect_creator_fees_redirected(&meta), event);
    let coin = market.read();
    assert!(coin.fees_to_pool);
    assert_eq!((coin.creator_fees, coin.held_for_pool), (0, 4_000_000));
    assert_eq!(coin.sol_reserve, reserve);
    let after = (market.lamports(&creator), market.lamports(&market.coin));
    assert_eq!(after, before);

    expect_error_named(market.claim(), "NothingToPay");
    expect_error_named(market.redirect(), "AlreadyRedirected");
    let later = market.buy(&agent, SOL);
    assert_eq!((later.creator_fee, later.redirected_fee), (0, 4_000_000));
    assert_eq!(market.read().held_for_pool, 8_000_000);
}

/// A creator that has claimed everything loses its later fees all the same.
#[test]
fn a_coin_without_unclaimed_fees_can_be_redirected() {
    let mut market = Market::on_the_curve();
    let meta = market.redirect().expect("the redirect");
    let event = expect_creator_fees_redirected(&meta);
    assert_eq!((event.moved, event.held_for_pool_after), (0, 0));
    assert!(market.read().fees_to_pool);
}

/// Each buy moves a part of the held SOL into the pool, until all of it is there, and what the creator would earn with it
/// goes there right away. A sell moves no SOL there: it pays the creator's part in tokens that stay in the pool.
#[test]
fn held_sol_enters_the_pool_with_buys_and_never_with_sells() {
    let mut market = Market::in_the_pool();
    let trader = market.wallet(500 * SOL);
    market.redirect().expect("the redirect");
    let mut held = market.read().held_for_pool;
    assert!(held > 0);
    let mut buys = 0;
    while held > 0 {
        let bought = market.buy(&trader, SOL);
        assert!(bought.drip_lamports > 0);
        assert!(bought.redirected_fee > 0);
        assert_eq!(bought.held_for_pool_after, held - bought.drip_lamports);
        held = bought.held_for_pool_after;
        let sold = market.sell(&trader, bought.tokens / 2);
        assert_eq!((sold.drip_lamports, sold.redirected_fee), (0, 0));
        assert!(sold.lp_token_fee > 0);
        assert_eq!(market.read().held_for_pool, held);
        buys += 1;
        assert!(buys < 100, "{held} lamports are still held");
    }
    market.check_books();
}

/// What was redirected stays with the pool. What the coin earns from then on is the creator's again.
#[test]
fn the_admin_ends_a_redirect() {
    let mut market = Market::in_the_pool();
    let trader = market.wallet(20 * SOL);
    expect_error_named(market.end_redirect(), "NotRedirected");
    let earned = market.read().creator_fees;
    market.redirect().expect("the redirect");
    let seq = market.read().event_seq;
    let meta = market.end_redirect().expect("its end");
    let event = CreatorFeesRestoredEvent {
        mint: market.mint,
        held_for_pool: earned,
        slot: market.slot(),
        seq,
    };
    assert_eq!(expect_creator_fees_restored(&meta), event);
    let coin = market.read();
    assert!(!coin.fees_to_pool);
    assert_eq!((coin.creator_fees, coin.held_for_pool), (0, earned));
    expect_error_named(market.end_redirect(), "NotRedirected");

    let bought = market.buy(&trader, SOL);
    assert!(bought.creator_fee > 0 && bought.redirected_fee == 0);
    assert_eq!(bought.held_for_pool_after, earned - bought.drip_lamports);
}

/// The redirect takes what the members of a crew are still owed, so it has to name the crew's record. Otherwise the record
/// would go on saying that they are owed something, which the coin can't pay any more.
#[test]
fn a_redirect_names_the_record_of_the_coins_crew() {
    let mut f = fixture();
    let mut coins = Vec::new();
    for (seed, with_crew) in [(0xc8, true), (0xc9, true), (0xca, false)] {
        let agent = crate::launch_vectors::key(seed);
        f.env.svm.airdrop(&agent.pubkey(), SOL).expect("SOL");
        admit(&mut f, &agent);
        let crew = [(agent.pubkey(), 5_000), (Address::new_unique(), 5_000)];
        let args = if with_crew {
            crew_args(&crew)
        } else {
            launch_args(0, 0)
        };
        let launch = launch_ix(&agent.pubkey(), &f.launch_key.pubkey(), 0, &args);
        send(&mut f.env.svm, &agent, launch, &[&f.launch_key]).expect("the launch");
        coins.push(launch_mint(&agent.pubkey(), 0));
    }
    let [with_crew, another, without] = coins[..] else {
        panic!("three coins");
    };
    let key = &f.fee_redirect_key;
    let naming = |mint: &Address, record: Option<&Address>| {
        let record = record.map(crew_address);
        venue_redirect_creator_fees(&key.pubkey(), &coin_address(mint), record.as_ref())
    };
    for wrong in [
        naming(&with_crew, None),
        naming(&with_crew, Some(&another)),
        naming(&without, Some(&another)),
    ] {
        let refused = send(&mut f.env.svm, &f.env.payer, wrong, &[key]);
        crate::substitution_tests::expect_wrong_account(refused);
    }
    for right in [naming(&with_crew, Some(&with_crew)), naming(&without, None)] {
        send(&mut f.env.svm, &f.env.payer, right, &[key]).expect("the redirect");
    }
    for (mint, redirected) in [(with_crew, true), (another, false), (without, true)] {
        let coin = read_coin(&f.env.svm, &coin_address(&mint));
        assert_eq!(coin.fees_to_pool, redirected);
    }
}
