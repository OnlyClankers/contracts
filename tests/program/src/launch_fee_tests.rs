//! The launch fee, which starts at 99% and falls to the normal 1% within 300 slots. The creator's own buy in the launch
//! doesn't pay it, and what it adds goes to the venue. The amounts are worked out by hand.

use crate::events::{expect_coin_launched, trades, TradeEvent};
use crate::harness::{expect_error_named, send_all};
use crate::ix::buy;
use crate::launch_tests::{launch_args, launch_ix, launch_mint};
use crate::market::{Market, MAINNET_VIRTUAL_SOL};
use crate::setup::{coin_address, fixture, read_coin, set_clanker_banned};
use oc_math::SOL;
use solana_keypair::Signer;

/// A launch with a first buy of 1 SOL, and a second buy of 1 SOL in the same slot.
fn two_buys_in_the_first_slot(one_transaction: bool) -> (Vec<TradeEvent>, [u64; 4]) {
    let mut f = fixture();
    f.config.virtual_sol_0 = MAINNET_VIRTUAL_SOL;
    crate::admin_tests::change(&mut f.env, &f.config).expect("the settings");
    let creator = crate::launch_vectors::key(0x0b);
    let wallet = creator.pubkey();
    f.env.svm.airdrop(&wallet, 5 * SOL).expect("SOL");
    crate::setup::admit(&mut f, &creator);
    let mint = launch_mint(&wallet, 0);
    let launch = launch_ix(&wallet, &f.launch_key.pubkey(), 0, &launch_args(SOL, 0));
    let second = buy(&wallet, &mint, SOL, 0);

    let svm = &mut f.env.svm;
    let done = if one_transaction {
        let both = [launch, second];
        vec![send_all(svm, &creator, &both, &[&f.launch_key]).expect("both")]
    } else {
        vec![
            send_all(svm, &creator, &[launch], &[&f.launch_key]).expect("the launch"),
            send_all(svm, &creator, &[second], &[]).expect("the second buy"),
        ]
    };
    assert_eq!(expect_coin_launched(&done[0]).mint, mint);
    let coin = read_coin(svm, &coin_address(&mint));
    let books = [
        coin.curve_sold,
        coin.sol_reserve,
        coin.venue_fees,
        coin.creator_fees,
    ];
    (done.iter().flat_map(trades).collect(), books)
}

/// Whether both are in one transaction or in two makes no difference.
#[test]
fn the_creators_first_buy_pays_1_percent_and_its_second_one_99() {
    for one_transaction in [false, true] {
        let (trades, books) = two_buys_in_the_first_slot(one_transaction);
        let [first, second] = &trades[..] else {
            panic!("{trades:?}");
        };
        assert_eq!((first.curve_fee, first.launch_fee), (10_000_000, 0));
        assert_eq!(first.venue_fee, 6_000_000);
        assert_eq!(first.tokens, 34_277_831_558_567);

        // 99% of 1 SOL are the normal 1% and a launch fee of 98%.
        assert_eq!(second.curve_fee, 10_000_000);
        assert_eq!(second.launch_fee, 980_000_000);
        assert_eq!(second.venue_fee, 6_000_000);
        assert_eq!(second.tokens, 335_071_667_239);

        let sold = 34_277_831_558_567 + 335_071_667_239;
        let venue = 2 * 6_000_000 + 980_000_000;
        assert_eq!(books, [sold, 1_000_000_000, venue, 8_000_000]);
    }
}

/// Selling in the launch window costs the launch fee too. A banned agent sells at the same price as everybody else.
#[test]
fn a_banned_agent_sells_in_the_launch_window_at_the_same_price_as_everybody_else() {
    let mut market = Market::just_launched(MAINNET_VIRTUAL_SOL, 0);
    let agent = market.agent(3 * SOL);
    let bought = market.buy(&agent, SOL);
    assert_eq!(bought.launch_fee, 980_000_000);
    assert_eq!(bought.tokens, 357_547_484_171);
    market.wait(20);

    let before_the_sell = market.f.env.svm.clone();
    let mut sells = Vec::new();
    for banned in [false, true] {
        market.f.env.svm = before_the_sell.clone();
        set_clanker_banned(&mut market.f.env.svm, &agent.pubkey(), banned);
        sells.push(market.sell_all(&agent));
        // The tokens are worth 9,999,999 lamports. 20 slots after the launch the fee is 92.47% of that.
        let sold = &sells[sells.len() - 1];
        assert_eq!(sold.sol_amount, 753_333);
        assert_eq!((sold.curve_fee, sold.launch_fee), (100_000, 9_146_666));
        assert_eq!((sold.venue_fee, sold.creator_fee), (60_000, 40_000));
        let coin = market.read();
        assert_eq!(coin.venue_fees, 986_000_000 + 60_000 + 9_146_666);
        assert_eq!(coin.creator_fees, 4_000_000 + 40_000);
    }
    assert_eq!(sells[0], sells[1]);
    expect_error_named(market.try_buy(&agent, SOL), "Banned");
}

/// `oc_math` has the whole table of fees by age. This is the last slot of the launch fee and the one after it, on the
/// chain's clock.
#[test]
fn the_launch_fee_ends_300_slots_after_the_launch() {
    let mut market = Market::just_launched(300_000_000, 1_000);
    market.wait(299);
    let creator = market.creator.insecure_clone();
    // 1% of the buy, and on top of it the last 300th of the 98 points that the launch fee starts with.
    let trade = market.buy(&creator, 1_000_000);
    assert_eq!((trade.curve_fee, trade.launch_fee), (10_000, 3_267));
    market.wait(1);
    let trade = market.buy(&creator, 1_000_000);
    assert_eq!((trade.curve_fee, trade.launch_fee), (10_000, 0));
}
