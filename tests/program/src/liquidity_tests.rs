//! Adding liquidity to a graduated coin's pool and taking it out again. `Market` compares each step that lands with
//! `oc_math`.

use crate::harness::{expect_error_named, program_id, send};
use crate::holder_tests::close_account;
use crate::ix::{add_liquidity, remove_liquidity, token_transfer_checked};
use crate::market::{Market, MAINNET_VIRTUAL_SOL};
use crate::setup::{
    clanker_address, set_account_bytes, set_clanker_banned, set_clanker_trial_open,
    LP_MIN_HOLD_SLOTS,
};
use crate::substitution_tests::expect_wrong_account;
use oc_math::{LAUNCH_FEE_SLOTS, LOCKED_SHARES, SOL};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

/// A coin of mainnet's size, graduated with the smallest buy that does it. The amounts in the tests that use it are
/// worked out by hand.
fn mainnet_pool() -> Market {
    let mut market = Market::just_launched(MAINNET_VIRTUAL_SOL, 0);
    market.wait(LAUNCH_FEE_SLOTS);
    market.graduate(85_863_999_048);
    market
}

/// A coin in its pool and a wallet that has bought some of it. The wallet was never admitted: every wallet can provide.
fn pool_with_a_provider() -> (Market, Keypair) {
    let mut market = Market::in_the_pool();
    let provider = market.wallet(20 * SOL);
    market.buy(&provider, SOL);
    (market, provider)
}

/// The provider's share of the pool grows with the fees of the trades.
#[test]
fn removing_everything_pays_the_providers_share_of_the_pool() {
    let mut market = mainnet_pool();
    // The creator graduated the coin, so it has the tokens to provide with.
    let provider = market.creator.insecure_clone();
    let added = market.add(&provider, 10 * SOL);
    assert_eq!(added.tokens_in, 24_339_641_911_432);
    assert_eq!(added.shares, 117_639_641_911);
    assert_eq!(added.lp_shares_total_after, LOCKED_SHARES + added.shares);

    let trader = market.wallet(20 * SOL);
    market.buy(&trader, 5 * SOL);
    market.sell_all(&trader);
    market.wait(LP_MIN_HOLD_SLOTS);
    let removed = market.remove(&provider, added.shares);
    assert!(removed.sol_out > 10 * SOL);
    assert_eq!(removed.lp_shares_total_after, LOCKED_SHARES);
}

/// What rounding takes stays in the pool.
#[test]
fn one_lamport_of_liquidity_does_not_come_back() {
    let mut market = mainnet_pool();
    let provider = market.creator.insecure_clone();
    let added = market.add(&provider, 1);
    assert_eq!((added.tokens_in, added.shares), (2_434, 11));
    market.wait(LP_MIN_HOLD_SLOTS);
    let removed = market.remove(&provider, 11);
    assert_eq!((removed.sol_out, removed.tokens_out), (0, 2_275));
}

#[test]
fn liquidity_that_gives_less_than_the_provider_accepts_is_refused() {
    let (mut market, provider) = pool_with_a_provider();
    let (wallet, mint) = (provider.pubkey(), market.mint);
    let quote = market.state().quote_add_liquidity(SOL / 10);
    let quote = quote.expect("oc_math's add");
    let (tokens, shares) = (quote.tokens_in, quote.shares);
    for (max_tokens, min_shares) in [(tokens - 1, 0), (u64::MAX, shares + 1)] {
        let add = add_liquidity(&wallet, &mint, SOL / 10, max_tokens, min_shares);
        expect_error_named(market.send(&provider, add), "SlippageExceeded");
    }
    let exact = add_liquidity(&wallet, &mint, SOL / 10, tokens, shares);
    market.send(&provider, exact).expect("the exact limits");

    market.wait(LP_MIN_HOLD_SLOTS);
    let quote = market.state().quote_remove_liquidity(shares);
    let quote = quote.expect("oc_math's remove");
    let (lamports, tokens) = (quote.sol_out, quote.tokens_out);
    for (min_lamports, min_tokens) in [(lamports + 1, 0), (0, tokens + 1)] {
        let remove = remove_liquidity(&wallet, &mint, shares, min_lamports, min_tokens);
        expect_error_named(market.send(&provider, remove), "SlippageExceeded");
    }
    let exact = remove_liquidity(&wallet, &mint, shares, lamports, tokens);
    market.send(&provider, exact).expect("the exact limits");
}

#[test]
fn nobody_adds_or_removes_what_it_does_not_have() {
    let (mut market, provider) = pool_with_a_provider();
    let without_tokens = market.wallet(20 * SOL);
    let from = market.account(&provider.pubkey());
    let to = crate::hook_setup::create_wallet_token_account(
        &mut market.f.env.svm,
        &market.f.env.payer,
        &without_tokens.pubkey(),
        &market.mint,
    );
    let one = token_transfer_checked(&from, &market.mint, &to, &provider.pubkey(), 1, 6);
    market.send(&provider, one).expect("one token unit");
    expect_error_named(market.try_add(&without_tokens, SOL), "InsufficientTokens");

    expect_error_named(market.try_add(&provider, 0), "ZeroAmount");
    let added = market.add(&provider, SOL / 10);
    market.wait(LP_MIN_HOLD_SLOTS);
    let too_many = market.try_remove(&provider, added.shares + 1);
    expect_error_named(too_many, "InsufficientShares");
    expect_error_named(market.try_remove(&provider, 0), "ZeroAmount");
    market.remove(&provider, added.shares / 3);
    market.remove(&provider, added.shares - added.shares / 3);
}

#[test]
fn there_is_no_liquidity_before_graduation() {
    let mut market = Market::on_the_curve();
    let agent = market.agent(2 * SOL);
    market.buy(&agent, SOL / 10);
    expect_error_named(market.try_add(&agent, SOL / 10), "NotGraduated");
}

/// 300 slots, about a minute. Otherwise somebody could add right before a large trade, take most of its fee, and be gone
/// in the same block.
#[test]
fn liquidity_stays_in_for_300_slots_after_the_last_add() {
    let (mut market, provider) = pool_with_a_provider();
    market.add(&provider, SOL / 10);
    market.wait(200);
    // The hold starts again for all shares.
    market.add(&provider, SOL / 10);
    let shares = market.shares(&provider.pubkey());
    market.wait(299);
    let early = market.try_remove(&provider, shares);
    expect_error_named(early, "LpCooldownActive");
    market.wait(1);
    market.remove(&provider, shares);
}

/// A banned provider can't put its record aside to add. It can always leave, which `key_power_tests` shows.
#[test]
fn an_add_names_the_providers_own_record() {
    let mut market = Market::in_the_pool();
    let (provider, other) = (market.agent(5 * SOL), market.agent(SOL));
    market.buy(&provider, SOL);
    let (wallet, mint) = (provider.pubkey(), market.mint);
    // The record as it was before the ban, at another address.
    let record = market.f.env.svm.get_account(&clanker_address(&wallet));
    let copy = Address::new_unique();
    let copied = market
        .f
        .env
        .svm
        .set_account(copy, record.expect("the record"));
    copied.expect("the copy");
    let add = add_liquidity(&wallet, &mint, SOL / 10, u64::MAX, 0);
    set_clanker_banned(&mut market.f.env.svm, &wallet, true);
    for wrong in [
        clanker_address(&other.pubkey()),
        copy,
        Address::new_unique(),
        // How a caller leaves an optional account out.
        program_id(),
    ] {
        let mut add = add.clone();
        add.accounts[1].pubkey = wrong;
        expect_error_named(market.send(&provider, add), "AccountMismatch");
    }
    expect_error_named(market.send(&provider, add), "Banned");
    set_clanker_banned(&mut market.f.env.svm, &wallet, false);
    set_clanker_trial_open(&mut market.f.env.svm, &wallet, true);
    expect_error_named(market.try_add(&provider, SOL / 10), "OnTrial");
    set_clanker_trial_open(&mut market.f.env.svm, &wallet, false);
    market.add(&provider, SOL / 10);
}

#[test]
fn a_position_belongs_to_one_provider() {
    let (mut market, provider) = pool_with_a_provider();
    let other = market.wallet(5 * SOL);
    market.buy(&other, SOL);
    let (wallet, mint) = (provider.pubkey(), market.mint);
    let shares = market.add(&provider, SOL / 5).shares;
    let own = market.position(&wallet);
    let anothers = market.add(&other, SOL / 10);
    let anothers_position = market.position(&other.pubkey());
    let copy = Address::new_unique();
    let data = market
        .f
        .env
        .svm
        .get_account(&own)
        .expect("the position")
        .data;
    set_account_bytes(&mut market.f.env.svm, copy, data, program_id());
    market.wait(LP_MIN_HOLD_SLOTS);

    let empty = Address::new_unique();
    let add = add_liquidity(&wallet, &mint, SOL / 10, u64::MAX, 0);
    let remove = remove_liquidity(&wallet, &mint, anothers.shares, 0, 0);
    let try_with = |market: &mut Market, call: &Instruction, place: usize, wrong: Address| {
        let mut call = call.clone();
        assert_eq!(call.accounts[place].pubkey, own);
        call.accounts[place].pubkey = wrong;
        market.send(&provider, call)
    };
    for wrong in [anothers_position, copy, empty] {
        expect_wrong_account(try_with(&mut market, &add, 7, wrong));
    }
    for wrong in [anothers_position, copy] {
        expect_wrong_account(try_with(&mut market, &remove, 5, wrong));
    }
    assert!(try_with(&mut market, &remove, 5, empty).is_err());

    // Closed and opened again, a position starts at nothing.
    market.remove(&provider, shares);
    let again = market.add(&provider, SOL / 10);
    assert_eq!(again.position_shares_after, again.shares);
    assert_eq!(market.shares(&other.pubkey()), anothers.shares);
}

/// A provider that closed its empty token account still gets its tokens.
#[test]
fn a_remove_opens_the_providers_token_account_again() {
    let (mut market, provider) = pool_with_a_provider();
    let shares = market.add(&provider, SOL / 10).shares;
    market.sell_all(&provider);
    let (wallet, own) = (provider.pubkey(), market.account(&provider.pubkey()));
    let close = close_account(&own, &wallet);
    market.send(&provider, close).expect("the close");
    assert_eq!(market.lamports(&own), 0);
    market.wait(LP_MIN_HOLD_SLOTS);

    // Not to anybody else's.
    let mut remove = remove_liquidity(&wallet, &market.mint, shares, 0, 0);
    remove.accounts[4].pubkey = market.account(&market.creator.pubkey());
    let refused = send(&mut market.f.env.svm, &provider, remove, &[]);
    expect_error_named(refused, "AccountMismatch");
    let expected = market.state().quote_remove_liquidity(shares);
    market.try_remove(&provider, shares).expect("the remove");
    let paid = expected.expect("oc_math's remove").tokens_out;
    assert_eq!(market.tokens(&wallet), paid);
    market.check_books();
}
