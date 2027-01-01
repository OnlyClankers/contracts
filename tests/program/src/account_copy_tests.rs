//! Every account of an instruction has its own place. Another program or a copy of the account is refused there, and so is
//! another account of the same call. `substitution_tests` tries the accounts of other coins and wallets.

use crate::harness::{expect_error_named, mpl_core_id, program_id, send};
use crate::setup::token_2022_program_id;
use crate::substitution_tests::replace_at;
use crate::valid_calls::{instructions_of, valid_call};
use solana_address::Address;
use solana_keypair::{Keypair, Signer};

/// Places that another account can take.
const ANY_ACCOUNT_WILL_DO: [(&str, &str); 4] = [
    // Every instruction names the program for its events, but they go to the program that runs, whatever stands here.
    // A call to a program needs it among the accounts, so the other instructions fail without it. These four name it
    // a second time.
    ("admin_init_global_config", "program"),
    ("agent_launch_coin", "program"),
    ("public_claim_creator_fees", "program"),
    ("venue_redirect_creator_fees", "program"),
];

/// Places where a copy of the record would do, because nothing else in the call has to match it. The program writes these
/// records only at their own addresses, so there is no copy.
const A_COPY_WILL_DO: [(&str, &str); 7] = [
    ("admin_restore_creator_fees", "coin"),
    ("public_claim_creator_fees", "coin"),
    ("public_sweep_venue_fees", "coin"),
    ("venue_ban_agent", "clanker"),
    ("venue_open_trial", "clanker"),
    ("venue_redirect_creator_fees", "coin"),
    ("venue_reinstate_agent", "clanker"),
];

/// Another program stands in the place of a program. In the place of a token account stands a second one of the same owner
/// and coin, which anybody can open at an address of its own. In the place of a record stands a copy too. Only the program
/// could make one, and it never does.
#[test]
fn no_call_takes_another_program_or_a_copy_of_an_account() {
    let mut accepted = Vec::new();
    for (name, accounts) in instructions_of("onlyclankers") {
        let mut call = valid_call(&name);
        let right = call.instruction.clone();
        for (i, (account, _)) in accounts.iter().enumerate() {
            let original = right.accounts[i].pubkey;
            let Some(there) = call.svm.get_account(&original) else {
                continue;
            };
            let other = if there.executable {
                if original == mpl_core_id() {
                    token_2022_program_id()
                } else {
                    mpl_core_id()
                }
            } else if [program_id(), token_2022_program_id()].contains(&there.owner) {
                let copy = Address::new_unique();
                call.svm.set_account(copy, there).expect("the copy");
                copy
            } else {
                continue;
            };
            let mut wrong = call.clone();
            wrong.instruction = replace_at(&right, i, other);
            if wrong.run().is_ok() {
                accepted.push((name.clone(), account.clone()));
            }
        }
        // Nothing else was wrong with the call.
        let landed = call.run();
        assert!(landed.is_ok(), "{name}: {:?}", landed.err());
    }
    accepted.sort_unstable();
    let accepted: Vec<(&str, &str)> = accepted.iter().map(|(a, b)| (&a[..], &b[..])).collect();
    let mut expected = [&ANY_ACCOUNT_WILL_DO[..], &A_COPY_WILL_DO[..]].concat();
    expected.sort_unstable();
    assert_eq!(accepted, expected);
}

/// The program signs for several of the accounts of a call. If one of them could stand for another, its own signature
/// would count for the wrong account.
#[test]
fn no_account_of_a_call_can_take_the_place_of_another() {
    let mut accepted = Vec::new();
    for (name, accounts) in instructions_of("onlyclankers") {
        let mut call = valid_call(&name);
        let (right, before) = (call.instruction.clone(), call.svm.clone());
        let signers: Vec<&Keypair> = call.signers.iter().collect();
        for (i, (account, signs)) in accounts.iter().enumerate() {
            for other in &right.accounts {
                if *signs || other.pubkey == right.accounts[i].pubkey {
                    continue;
                }
                let wrong = replace_at(&right, i, other.pubkey);
                if send(&mut call.svm, &call.payer, wrong, &signers).is_ok() {
                    accepted.push((name.clone(), account.clone()));
                    call.svm = before.clone();
                }
            }
        }
    }
    accepted.dedup();
    let accepted: Vec<(&str, &str)> = accepted.iter().map(|(a, b)| (&a[..], &b[..])).collect();
    assert_eq!(accepted, ANY_ACCOUNT_WILL_DO);
}

/// The test above leaves out the accounts that sign. A new card signs for its address, and beside it signs a key of the
/// settings. If the key could stand for the card, its own address would become the NFT.
#[test]
fn a_new_card_cannot_be_the_key_that_signs_with_it() {
    let instructions = instructions_of("onlyclankers");
    for (name, key) in [
        ("venue_claim_card_nft", "card_claim_authority"),
        ("agent_lock_card_nft", "card_lock_authority"),
    ] {
        let mut call = valid_call(name);
        let (_, accounts) = instructions.iter().find(|(n, _)| n == name).expect(name);
        let place = |wanted: &str| accounts.iter().position(|(account, _)| account == wanted);
        let (card, key) = (place("asset").expect("asset"), place(key).expect(key));
        let mut wrong = call.clone();
        let [card_address, key] = [card, key].map(|i| call.instruction.accounts[i].pubkey);
        wrong.instruction = replace_at(&call.instruction, card, key);
        wrong
            .signers
            .retain(|signer| signer.pubkey() != card_address);
        expect_error_named(wrong.run(), "AccountMismatch");
        // Nothing else was wrong with the call.
        call.run().expect(name);
    }
}
