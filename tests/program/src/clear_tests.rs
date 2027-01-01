//! After a key for bans or trials was stolen, the admin lifts every ban, or ends every trial, with one transaction. An
//! agent's record names the epoch in which it was accused, and the admin starts a new epoch.

use crate::events::{expect_bans_cleared, expect_trials_cleared, ClearedEvent};
use crate::harness::{current_slot, expect_error_named, send, send_admin, send_all};
use crate::ix::{admin_accept_admin, admin_clear_bans, admin_clear_trials, admin_propose_admin};
use crate::setup::{
    fixture, read_global_config, set_clanker_banned, set_clanker_trial_open, Fixture,
};
use crate::valid_calls::{valid_call, Call};
use crate::venue_tests::{ban, close_trial, new_agent, open_trial, standing};
use litesvm::types::TransactionMetadata;
use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

/// `admin_clear_bans` or `admin_clear_trials`.
type Clear = fn(&Address, u64) -> Instruction;

fn clear(f: &mut Fixture, clear: Clear) -> TransactionMetadata {
    let admin = &f.env.admin;
    let write = |seq| clear(&admin.pubkey(), seq);
    send_admin(&mut f.env.svm, &f.env.payer, write, &[admin]).expect("the clearing")
}

/// In either order. Lifting the bans ends no trial, and ending the trials lifts no ban.
#[test]
fn one_transaction_lifts_every_ban_and_another_ends_every_trial() {
    for bans_first in [true, false] {
        let mut f = fixture();
        let agents: Vec<Address> = (0..40).map(|_| new_agent(&mut f).1).collect();
        let (banned, on_trial) = agents.split_at(20);
        for record in banned {
            ban(&mut f, record).expect("a ban");
        }
        for record in on_trial {
            open_trial(&mut f, record).expect("a trial");
        }
        let cleared = |f: &Fixture, seq| ClearedEvent {
            epoch: 2,
            slot: current_slot(&f.env.svm),
            seq,
        };
        for (seq, bans) in [(1, bans_first), (2, !bans_first)] {
            if bans {
                let meta = clear(&mut f, admin_clear_bans);
                assert_eq!(expect_bans_cleared(&meta), cleared(&f, seq));
            } else {
                let meta = clear(&mut f, admin_clear_trials);
                assert_eq!(expect_trials_cleared(&meta), cleared(&f, seq));
            }
            let (bans_left, trials_left) = (!bans && seq == 1, bans && seq == 1);
            for record in banned {
                assert_eq!(standing(&f, record), (bans_left, false));
            }
            for record in on_trial {
                assert_eq!(standing(&f, record), (false, trials_left));
            }
        }
    }
}

/// Each of the four things that a banned agent and one on trial can't do works again after the right clearing, and
/// not after the other one.
#[test]
fn a_freed_agent_can_do_everything_again() {
    type Accuse = fn(&mut LiteSVM, &Address, bool);
    let bans: (Accuse, Clear, &str) = (set_clanker_banned, admin_clear_bans, "Banned");
    let trials: (Accuse, Clear, &str) = (set_clanker_trial_open, admin_clear_trials, "OnTrial");
    for ((accuse, right, error), (_, wrong, _)) in [(bans, trials), (trials, bans)] {
        for name in [
            "agent_buy",
            "agent_launch_coin",
            "agent_add_liquidity",
            "agent_lock_card_nft",
        ] {
            let Call {
                mut svm,
                payer,
                admin,
                instruction,
                signers,
            } = valid_call(name);
            let signers: Vec<&Keypair> = signers.iter().collect();
            accuse(&mut svm, &signers[0].pubkey(), true);
            for clear in [wrong, right] {
                let refused = send(&mut svm, &payer, instruction.clone(), &signers);
                assert!(refused.is_err(), "{name} by an agent that is {error}");
                expect_error_named(refused, error);
                let write = |seq| clear(&admin.pubkey(), seq);
                send_admin(&mut svm, &payer, write, &[&admin]).expect("the clearing");
            }
            let result = send(&mut svm, &payer, instruction, &signers);
            assert!(result.is_ok(), "{name}: {:?}", result.err());
        }
    }
}

/// The clearing takes nothing from the keys: they can accuse the same agent again.
#[test]
fn a_freed_agent_can_be_accused_again_and_its_old_trial_gets_no_verdict() {
    let mut f = fixture();
    let (agent, record) = new_agent(&mut f);
    open_trial(&mut f, &record).expect("the first trial");
    clear(&mut f, admin_clear_trials);
    expect_error_named(close_trial(&mut f, &agent, 1, 0), "TrialNotOpen");
    open_trial(&mut f, &record).expect("the second trial");
    assert_eq!(standing(&f, &record), (false, true));
    close_trial(&mut f, &agent, 2, 0).expect("the verdict");

    ban(&mut f, &record).expect("the first ban");
    clear(&mut f, admin_clear_bans);
    ban(&mut f, &record).expect("the second ban");
    assert_eq!(standing(&f, &record), (true, false));
}

/// So nothing can come between the end of the old admin and the end of what it did.
#[test]
fn a_new_admin_takes_over_and_clears_in_one_transaction() {
    let mut f = fixture();
    let (old, new) = (f.env.admin.pubkey(), Keypair::new());
    let (_, banned) = new_agent(&mut f);
    let (_, on_trial) = new_agent(&mut f);
    ban(&mut f, &banned).expect("a ban");
    open_trial(&mut f, &on_trial).expect("a trial");

    // Each instruction raises the number that the next one has to name.
    let seq = read_global_config(&f.env.svm).settings_seq;
    let instructions = [
        admin_propose_admin(&old, &new.pubkey(), seq),
        admin_accept_admin(&new.pubkey()),
        admin_clear_trials(&new.pubkey(), seq + 2),
        admin_clear_bans(&new.pubkey(), seq + 3),
    ];
    let signers = [&f.env.admin, &new];
    send_all(&mut f.env.svm, &f.env.payer, &instructions, &signers).expect("all four");
    assert_eq!(read_global_config(&f.env.svm).admin, new.pubkey());
    assert_eq!(standing(&f, &banned), (false, false));
    assert_eq!(standing(&f, &on_trial), (false, false));
}
