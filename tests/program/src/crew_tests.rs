//! Launches with a crew. What a crew is paid is tested in `crew_pay_tests`.

use crate::crew_pay_tests::{crew_args, launch_fixture, member, plain_args, send_launch};
use crate::events::{event_discriminator, expect_crew_set, raw_events, CrewSetEvent};
use crate::harness::{current_slot, expect_error_named, program_id, send};
use crate::ix::crew_address;
use crate::launch_tests::{launch_ix, launch_mint};
use crate::setup::{coin_address, coin_offsets, read_crew};
use litesvm::types::TransactionMetadata;
use solana_address::Address;
use solana_instruction::AccountMeta;
use solana_keypair::Signer;

/// The transaction has exactly these events, numbered from 0. Every event ends with its number.
#[track_caller]
fn expect_events(meta: &TransactionMetadata, names: &[&str]) {
    let events = raw_events(meta);
    assert_eq!(events.len(), names.len());
    for (seq, (event, name)) in (0u64..).zip(events.iter().zip(names)) {
        assert_eq!(event[8..16], event_discriminator(name), "{name}");
        assert_eq!(event[event.len() - 8..], seq.to_le_bytes(), "{name}");
    }
}

#[test]
fn a_launch_without_a_crew_has_no_crew_record() {
    let mut f = launch_fixture();
    let meta = send_launch(&mut f, &plain_args()).expect("the launch");
    let mint = launch_mint(&f.lead.pubkey(), 0);
    assert_eq!(f.svm.get_account(&crew_address(&mint)), None);
    let coin = f.svm.get_account(&coin_address(&mint)).expect("the coin");
    assert_eq!(coin.data[coin_offsets::CREW], 0);
    expect_events(&meta, &["CoinLaunched"]);
}

/// Two members is the smallest crew and ten the largest. An app reads them in the order in which they were named.
#[test]
fn a_launch_records_its_crew() {
    for size in [2, 10] {
        let mut f = launch_fixture();
        let mut members = vec![(f.lead.pubkey(), 10_000 / size)];
        for _ in 1..size {
            members.push((member(&mut f).pubkey(), 10_000 / size));
        }
        let mut args = crew_args(&members);
        args.dev_buy_lamports = 50_000_000;
        let meta = send_launch(&mut f, &args).expect("the launch");
        let mint = launch_mint(&f.lead.pubkey(), 0);

        let crew = read_crew(&f.svm, &mint);
        assert_eq!(crew.members, members);
        assert_eq!(crew.paid, vec![0; usize::from(size)]);
        let coin = f.svm.get_account(&coin_address(&mint)).expect("the coin");
        assert_eq!(coin.data[coin_offsets::CREW], 1);
        expect_events(&meta, &["CoinLaunched", "CrewSet", "Trade"]);
        let set = CrewSetEvent {
            mint,
            members,
            slot: current_slot(&f.svm),
            seq: 1,
        };
        assert_eq!(expect_crew_set(&meta), set);
    }
}

#[test]
fn a_crew_that_breaks_a_rule_is_refused() {
    let mut f = launch_fixture();
    let lead = f.lead.pubkey();
    let a = member(&mut f).pubkey();
    let mut eleven = vec![(lead, 1_000)];
    eleven.resize_with(11, || (Address::new_unique(), 900));
    for (members, error) in [
        (vec![], "CrewSize"),
        (vec![(lead, 10_000)], "CrewSize"),
        (eleven, "CrewSize"),
        (vec![(lead, 0), (a, 10_000)], "CrewShareZero"),
        (vec![(lead, 5_000), (a, 4_999)], "CrewSharesSum"),
        (vec![(lead, 5_000), (a, 5_001)], "CrewSharesSum"),
        (vec![(lead, 5_000), (a, 2_500), (a, 2_500)], "CrewDuplicate"),
    ] {
        expect_error_named(send_launch(&mut f, &crew_args(&members)), error);
        let mint = launch_mint(&lead, 0);
        assert_eq!(f.svm.get_account(&crew_address(&mint)), None, "{error}");
        assert_eq!(f.svm.get_account(&coin_address(&mint)), None, "{error}");
    }
}

#[test]
fn a_launch_with_a_crew_needs_the_crews_own_account() {
    let mut f = launch_fixture();
    let lead = f.lead.pubkey();
    let other = member(&mut f).pubkey();
    let args = crew_args(&[(lead, 5_000), (other, 5_000)]);
    let launch = launch_ix(&lead, &f.launch_auth.pubkey(), 0, &args);
    let crew = crew_address(&launch_mint(&lead, 0));
    let place = launch
        .accounts
        .iter()
        .position(|account| account.pubkey == crew)
        .expect("the crew's account");
    // The program's own address stands for an optional account that isn't there.
    for (account, error) in [
        (
            AccountMeta::new_readonly(program_id(), false),
            "CrewIncomplete",
        ),
        (AccountMeta::new(other, false), "AccountMismatch"),
    ] {
        let mut launch = launch.clone();
        launch.accounts[place] = account;
        let refused = send(&mut f.svm, &f.lead, launch, &[&f.launch_auth]);
        expect_error_named(refused, error);
    }

    // A crew's account without members is a mistake of the caller, who would think that the coin has a crew.
    let mut launch = launch_ix(&lead, &f.launch_auth.pubkey(), 0, &plain_args());
    launch.accounts[place] = AccountMeta::new(crew, false);
    let refused = send(&mut f.svm, &f.lead, launch, &[&f.launch_auth]);
    expect_error_named(refused, "CrewIncomplete");
}
