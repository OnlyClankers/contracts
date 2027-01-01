//! Buys and sells on the curve and in the pool. `Market` compares each trade that lands with `oc_math`, so the tests
//! here only say which trades there are. The amounts of the fees are worked out by hand in `promise_tests`, `fee_tests`
//! and `launch_fee_tests`.

use crate::events::{expect_coin_graduated, expect_trade, trades, CoinGraduatedEvent};
use crate::harness::{expect_error_named, program_id, send_all};
use crate::hook_setup::read_transfer_hook;
use crate::ix::{buy, sell};
use crate::market::{Market, MAINNET_VIRTUAL_SOL};
use crate::setup::{clanker_address, launch_params, set_clanker_banned};
use oc_math::{CoinState, LAUNCH_FEE_SLOTS, POOL_TOKENS, SOL};
use solana_address::Address;
use solana_keypair::Signer;

/// From the first slot with its launch fee to the pool.
#[test]
fn every_trade_moves_exactly_what_oc_math_says() {
    for pack_share_bps in [0, 1_000] {
        let mut market = Market::just_launched(300_000_000, pack_share_bps);
        let (a, b) = (market.agent(10 * SOL), market.agent(10 * SOL));
        market.buy(&a, SOL / 10);
        market.wait(100);
        market.sell(&a, market.tokens(&a.pubkey()) / 3);
        market.wait(LAUNCH_FEE_SLOTS);
        market.buy(&b, SOL / 5);
        market.sell_all(&a);
        // The rest of this buy goes on in the pool.
        let graduating = market.buy(&a, 3 * SOL);
        assert!(graduating.curve_tokens > 0 && graduating.pool_tokens > 0);
        market.buy(&b, SOL / 10);
        market.sell(&a, market.tokens(&a.pubkey()) / 2);
        market.sell_all(&b);
        market.sell_all(&a);
    }
}

/// Graduation happens within the buy that empties the curve. The pool opens with the SOL of the curve, and the mint
/// loses its transfer hook, so that the coin moves like any other token.
#[test]
fn the_buy_that_empties_the_curve_opens_the_pool() {
    let mut market = Market::on_the_curve();
    let coin = market.coin;
    let program = Some(crate::hook_setup::oc_hook_program_id());
    let hook = |market: &Market| read_transfer_hook(&market.f.env.svm, &market.mint);
    assert_eq!(hook(&market), (Some(coin), program));
    let creator = market.creator.insecure_clone();
    let quote = market.state().quote_buy(3 * SOL, market.age());
    let quote = quote.expect("oc_math's buy");
    assert!(quote.graduates && quote.pool_tokens > 0);

    let meta = market.try_buy(&creator, 3 * SOL).expect("the buy");
    let graduated = CoinGraduatedEvent {
        mint: market.mint,
        sol_reserve: quote.curve_net,
        pool_tokens: POOL_TOKENS,
        slot: market.slot(),
        seq: 2,
    };
    assert_eq!(expect_coin_graduated(&meta), graduated);
    assert_eq!(expect_trade(&meta).seq, 1);
    assert_eq!(market.read().graduation_slot, market.slot());
    assert_eq!(hook(&market), (None, None));
    market.check_books();
}

#[test]
fn a_trade_that_gives_less_than_the_trader_accepts_is_refused() {
    for mut market in [Market::on_the_curve(), Market::in_the_pool()] {
        let agent = market.agent(SOL);
        let (wallet, mint) = (agent.pubkey(), market.mint);
        let age = market.age();
        let quote = market.state().quote_buy(SOL / 10, age);
        let tokens = quote.expect("oc_math's buy").tokens_out;
        let too_much = market.send(&agent, buy(&wallet, &mint, SOL / 10, tokens + 1));
        expect_error_named(too_much, "SlippageExceeded");
        let exact = market.send(&agent, buy(&wallet, &mint, SOL / 10, tokens));
        exact.expect("a buy with the exact limit");

        let quote = market.state().quote_sell(tokens, age);
        let lamports = quote.expect("oc_math's sell").sol_out;
        let too_much = market.send(&agent, sell(&wallet, &mint, tokens, lamports + 1));
        expect_error_named(too_much, "SlippageExceeded");
        let exact = market.send(&agent, sell(&wallet, &mint, tokens, lamports));
        exact.expect("a sell with the exact limit");
    }
}

/// The fee is rounded up, so it takes the whole of a single lamport.
#[test]
fn a_trade_of_nothing_or_for_nothing_is_refused() {
    for mut market in [Market::on_the_curve(), Market::in_the_pool()] {
        let agent = market.agent(SOL);
        market.buy(&agent, SOL / 10);
        expect_error_named(market.try_buy(&agent, 0), "ZeroAmount");
        expect_error_named(market.try_buy(&agent, 1), "ZeroOutput");
        expect_error_named(market.try_sell(&agent, 0), "ZeroAmount");
        expect_error_named(market.try_sell(&agent, 1), "ZeroOutput");
    }
}

#[test]
fn nobody_sells_more_than_it_holds() {
    for mut market in [Market::on_the_curve(), Market::in_the_pool()] {
        let agent = market.agent(SOL);
        market.buy(&agent, SOL / 10);
        let tokens = market.tokens(&agent.pubkey());
        expect_error_named(market.try_sell(&agent, tokens + 1), "InsufficientTokens");
        market.sell(&agent, tokens);
    }
}

/// On the curve only agents buy. In the pool every wallet trades.
#[test]
fn a_wallet_that_was_never_admitted_trades_only_in_the_pool() {
    let mut market = Market::on_the_curve();
    let outsider = market.wallet(SOL);
    expect_error_named(market.try_buy(&outsider, SOL / 10), "NotClanker");

    let mut market = Market::in_the_pool();
    let outsider = market.wallet(SOL);
    market.buy(&outsider, SOL / 10);
    market.sell_all(&outsider);
}

/// Every buy names the address of the buyer's record, also when there is none. Otherwise a banned agent would leave
/// its record out, or name another, and buy.
#[test]
fn a_buy_names_the_buyers_own_record() {
    for graduated in [false, true] {
        let mut market = if graduated {
            Market::in_the_pool()
        } else {
            Market::on_the_curve()
        };
        let (agent, other) = (market.agent(SOL), market.agent(SOL));
        market.buy(&agent, SOL / 10);
        set_clanker_banned(&mut market.f.env.svm, &agent.pubkey(), true);
        let outsider = market.wallet(SOL);
        for buyer in [&agent, &outsider] {
            let call = buy(&buyer.pubkey(), &market.mint, SOL / 10, 0);
            assert_eq!(call.accounts[1].pubkey, clanker_address(&buyer.pubkey()));
            for wrong in [
                clanker_address(&other.pubkey()),
                clanker_address(&Address::new_unique()),
                Address::new_unique(),
                // How a caller leaves an optional account out.
                program_id(),
            ] {
                let mut call = call.clone();
                call.accounts[1].pubkey = wrong;
                expect_error_named(market.send(buyer, call), "AccountMismatch");
            }
        }
        expect_error_named(market.try_buy(&agent, SOL / 10), "Banned");
        if graduated {
            market.buy(&outsider, SOL / 10);
        }
    }
}

/// A graduating buy can leave so little for the pool that the fee takes all of it. The buyer gets nothing for that
/// rest, and it is booked like any other fee.
#[test]
fn a_rest_that_the_fee_takes_whole_is_booked_to_the_lamport() {
    // In its first slot a coin takes a fee of 99%, and every fee is rounded up.
    for (age, rest) in [(LAUNCH_FEE_SLOTS, 1), (0, 99)] {
        let mut market = Market::just_launched(300_000_000, 1_000);
        market.wait(age);
        let mut expected = CoinState::launched(300_000_000, launch_params(1_000));
        let whole_curve = expected
            .quote_buy(1_000 * SOL, Some(age))
            .expect("a quote")
            .curve_gross;
        let lamports = whole_curve + rest;
        expected.buy(lamports, 0, Some(age)).expect("oc_math's buy");
        let trade = market.graduate(lamports);
        assert_eq!((trade.sol_amount, trade.pool_tokens), (lamports, 0));
        assert_eq!(market.state(), expected);
    }
}

/// Whoever buys and sells right away, in one transaction and alone in the slot, always loses the fees of both trades,
/// except for the pool's part of the buy's fee, which a large sell gets back out of the pool. The pool opens at the last
/// price of the curve, so buying the end of the curve and selling into the pool is no exception.
#[test]
fn buying_and_selling_back_costs_the_fees_of_both_trades() {
    let mut market = Market::just_launched(MAINNET_VIRTUAL_SOL, 1_000);
    let agent = market.agent(1_000 * SOL);
    let (wallet, mint) = (agent.pubkey(), market.mint);
    let round_trip = |market: &mut Market, lamports: u64| {
        let start = market.f.env.svm.clone();
        let own = market.account(&wallet);
        let had = market.lamports(&wallet) + market.lamports(&own);
        let first = market.try_buy(&agent, lamports).expect("the buy alone");
        let first = expect_trade(&first);
        let tokens = first.tokens;
        market.f.env.svm = start.clone();
        let both = [
            buy(&wallet, &mint, lamports, 0),
            sell(&wallet, &mint, tokens, 0),
        ];
        let done = send_all(&mut market.f.env.svm, &agent, &both, &[]);
        let trades = trades(&done.expect("both in one transaction"));
        assert_eq!(trades.len(), 2);
        let fees = trades.iter().map(|trade| trade.curve_fee + trade.pool_fee);
        let launch_fees = trades.iter().map(|trade| trade.launch_fee);
        let fees = fees.sum::<u64>() + launch_fees.sum::<u64>() - trades[0].lp_fee;
        market.check_books();
        // The rent of the new token account isn't lost.
        let has = market.lamports(&wallet) + market.lamports(&own);
        assert!(
            had - has >= fees,
            "{lamports} lamports lost {}, less than {fees}",
            had - has
        );
        market.f.env.svm = start;
        first.phase_after
    };
    assert_eq!(round_trip(&mut market, SOL), 0);
    market.wait(LAUNCH_FEE_SLOTS);
    let (curve, pool) = (0, 1);
    for (sol, end) in [
        (1, curve),
        (85, curve),
        (86, pool),
        (87, pool),
        (120, pool),
        (270, pool),
    ] {
        assert_eq!(round_trip(&mut market, sol * SOL), end, "{sol} SOL");
    }
    round_trip(&mut market, 1_000_000);
    // With most of the curve bought already.
    market.buy(&agent, 70 * SOL);
    for (sol, end) in [(15, curve), (17, pool), (40, pool), (200, pool)] {
        assert_eq!(round_trip(&mut market, sol * SOL), end, "{sol} SOL more");
    }
    market.graduate(100 * SOL);
    for lamports in [1_000_000, SOL, 200 * SOL] {
        round_trip(&mut market, lamports);
    }
}
