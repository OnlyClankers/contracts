//! The last line against a mistake in the books: a coin that holds one lamport or one token unit less than it owes pays
//! nobody and takes nobody's money. No instruction leads there, so these tests write such a state.

use crate::crew_pay_tests::{accrue_creator_fees, launch_crew, launch_fixture, member};
use crate::harness::{expect_error_named, program_id, send};
use crate::ix::{crew_address, public_claim_creator_fees};
use crate::setup::{
    associated_token_address, coin_address, lamports_of, patch_account_data, read_coin,
    set_lamports, COIN_LEN,
};
use crate::valid_calls::{valid_call, Call};
use solana_address::Address;
use solana_keypair::Signer;

/// The coin that the call names.
fn coin_of(call: &Call) -> Address {
    let mut accounts = call.instruction.accounts.iter().map(|meta| meta.pubkey);
    let coin = accounts.find(|address| {
        let account = call.svm.get_account(address);
        account.is_some_and(|a| a.owner == program_id() && a.data.len() == COIN_LEN)
    });
    coin.expect("a coin")
}

/// With exactly what is owed the call lands, and with one unit less it is refused. `leave` takes that unit away.
#[track_caller]
fn expect_the_last_unit_to_matter(name: &str, leave: impl Fn(&mut Call, u64)) {
    for missing in [0, 1] {
        let mut call = valid_call(name);
        leave(&mut call, missing);
        let result = call.run();
        if missing == 0 {
            assert!(result.is_ok(), "{name}: {:?}", result.err());
        } else {
            assert!(result.is_err(), "{name} went through");
            expect_error_named(result, "InvariantViolated");
        }
    }
}

#[test]
fn nothing_moves_the_sol_of_a_coin_that_lacks_one_lamport() {
    for name in [
        "agent_buy",
        "agent_sell",
        "agent_add_liquidity",
        "agent_remove_liquidity",
        "public_claim_creator_fees",
        "public_sweep_venue_fees",
    ] {
        expect_the_last_unit_to_matter(name, |call, missing| {
            let coin = coin_of(call);
            let books = read_coin(&call.svm, &coin);
            let owed = books.rent_floor
                + books.sol_reserve
                + books.creator_fees
                + books.venue_fees
                + books.held_for_pool;
            set_lamports(&mut call.svm, &coin, owed - missing);
        });
    }

    // The claim of a coin with a crew.
    let mut f = launch_fixture();
    let lead = f.lead.pubkey();
    let other = member(&mut f).pubkey();
    let mint = launch_crew(&mut f, &[(lead, 5_000), (other, 5_000)]);
    let coin = coin_address(&mint);
    accrue_creator_fees(&mut f.svm, &coin, 10_000);
    let owed = lamports_of(&f.svm, &coin);
    let crew = crew_address(&mint);
    let claim = public_claim_creator_fees(&coin, &lead, Some(&crew), &[lead, other]);
    set_lamports(&mut f.svm, &coin, owed - 1);
    let refused = send(&mut f.svm, &f.lead, claim.clone(), &[]);
    expect_error_named(refused, "InvariantViolated");
    set_lamports(&mut f.svm, &coin, owed);
    send(&mut f.svm, &f.lead, claim, &[]).expect("the claim");
}

#[test]
fn nobody_trades_or_joins_or_leaves_a_pool_that_lacks_one_unit_of_its_tokens() {
    for name in [
        "agent_buy",
        "agent_sell",
        "agent_add_liquidity",
        "agent_remove_liquidity",
    ] {
        expect_the_last_unit_to_matter(name, |call, missing| {
            let coin = coin_of(call);
            let books = read_coin(&call.svm, &coin);
            let reserve = associated_token_address(&coin, &books.mint);
            let amount = books.pool_tokens - missing;
            patch_account_data(&mut call.svm, &reserve, 64, &amount.to_le_bytes());
        });
    }
}
