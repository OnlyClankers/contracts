//! Admission, bans and trials: what each of them writes into an agent's record, how it ends, and what it does to the
//! agent's trades. Which key signs which of them is tested in `key_power_tests`.

use crate::events::{
    expect_agent_admitted, expect_agent_banned, expect_agent_reinstated, expect_trade,
    expect_trial_closed, expect_trial_opened, AgentBannedEvent, AgentEvent, TrialClosedEvent,
    TrialOpenedEvent,
};
use crate::harness::{
    advance_slots, current_slot, expect_custom_error, expect_error_named, send,
    ACCOUNT_ALREADY_IN_USE, CONSTRAINT_SEEDS,
};
use crate::ix;
use crate::market::launch;
use crate::setup::{
    admit, associated_token_address, clanker_address, fixture, lamports_of, read_clanker,
    read_token_amount, Fixture, CLANKER_LEN, TRIAL_CLEARED_COOLDOWN_SLOTS,
};
use litesvm::types::TransactionResult;
use oc_math::{LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_keypair::{Keypair, Signer};

/// The two verdicts of a trial.
const CLEARED: u8 = 0;
const CAUGHT: u8 = 1;

/// A new agent and its record.
pub(crate) fn new_agent(f: &mut Fixture) -> (Keypair, Address) {
    let agent = Keypair::new();
    f.env.svm.airdrop(&agent.pubkey(), SOL).expect("SOL");
    admit(f, &agent);
    let record = clanker_address(&agent.pubkey());
    (agent, record)
}

pub(crate) fn ban(f: &mut Fixture, record: &Address) -> TransactionResult {
    let instruction = ix::venue_ban_agent(&f.ban_key.pubkey(), record);
    send(&mut f.env.svm, &f.env.payer, instruction, &[&f.ban_key])
}

pub(crate) fn reinstate(f: &mut Fixture, record: &Address) -> TransactionResult {
    let instruction = ix::venue_reinstate_agent(&f.ban_key.pubkey(), record);
    send(&mut f.env.svm, &f.env.payer, instruction, &[&f.ban_key])
}

pub(crate) fn open_trial(f: &mut Fixture, record: &Address) -> TransactionResult {
    let key = &f.trial_open_key;
    let instruction = ix::venue_open_trial(&key.pubkey(), record);
    send(&mut f.env.svm, &f.env.payer, instruction, &[key])
}

/// Ends the agent's trial with this number.
pub(crate) fn close_trial(
    f: &mut Fixture,
    agent: &Keypair,
    number: u64,
    verdict: u8,
) -> TransactionResult {
    let (key, wallet) = (&f.trial_close_key, agent.pubkey());
    let record = clanker_address(&wallet);
    let instruction = ix::venue_close_trial(&wallet, &key.pubkey(), &record, number, verdict);
    send(&mut f.env.svm, &f.env.payer, instruction, &[agent, key])
}

/// Whether the agent is banned, and whether it is on trial.
pub(crate) fn standing(f: &Fixture, record: &Address) -> (bool, bool) {
    let record = read_clanker(&f.env.svm, record);
    (record.banned, record.trial_open)
}

/// The agent pays the rent of its record. The admission key signs and pays nothing.
#[test]
fn an_admission_creates_a_clean_record_that_the_agent_pays_for() {
    let mut f = fixture();
    let agent = Keypair::new();
    let rent = f.env.svm.minimum_balance_for_rent_exemption(CLANKER_LEN);
    f.env.svm.airdrop(&agent.pubkey(), SOL).expect("SOL");
    let wallet = agent.pubkey();
    let admission = ix::venue_admit_agent(
        &wallet,
        &f.admission_key.pubkey(),
        &clanker_address(&wallet),
    );
    let signers = [&agent, &f.admission_key];
    let meta = send(&mut f.env.svm, &f.env.payer, admission.clone(), &signers);
    let event = AgentEvent {
        agent: wallet,
        slot: current_slot(&f.env.svm),
        seq: 0,
    };
    assert_eq!(expect_agent_admitted(&meta.expect("the admission")), event);

    let record = read_clanker(&f.env.svm, &clanker_address(&wallet));
    assert_eq!(record.agent, wallet);
    assert!(!record.banned && !record.trial_open);
    assert_eq!((record.launch_count, record.trial_seq), (0, 0));
    assert_eq!(record.event_seq, 1);
    let lamports = |address| {
        f.env
            .svm
            .get_account(address)
            .map(|account| account.lamports)
    };
    assert_eq!(lamports(&wallet), Some(SOL - rent));
    assert_eq!(lamports(&f.admission_key.pubkey()), None);

    let again = send(&mut f.env.svm, &f.env.payer, admission, &signers);
    expect_custom_error(again, ACCOUNT_ALREADY_IN_USE);
}

/// A ban needs no trial before it.
#[test]
fn a_ban_lasts_until_the_ban_key_lifts_it() {
    let mut f = fixture();
    let (agent, record) = new_agent(&mut f);
    expect_error_named(reinstate(&mut f, &record), "NotBannedOrOnTrial");

    let meta = ban(&mut f, &record).expect("the ban");
    let banned = AgentBannedEvent {
        agent: agent.pubkey(),
        ban_epoch: 1,
        slot: current_slot(&f.env.svm),
        seq: 1,
    };
    assert_eq!(expect_agent_banned(&meta), banned);
    assert_eq!(standing(&f, &record), (true, false));
    expect_error_named(ban(&mut f, &record), "Banned");

    let meta = reinstate(&mut f, &record).expect("the end of the ban");
    let reinstated = AgentEvent {
        agent: agent.pubkey(),
        slot: current_slot(&f.env.svm),
        seq: 2,
    };
    assert_eq!(expect_agent_reinstated(&meta), reinstated);
    assert_eq!(standing(&f, &record), (false, false));
    expect_error_named(reinstate(&mut f, &record), "NotBannedOrOnTrial");
}

/// The venue decides the verdict and the time. A trial ends once, or the chain would report a second verdict.
#[test]
fn a_trial_lasts_until_the_venue_ends_it() {
    for (verdict, slots) in [(CAUGHT, 0), (CLEARED, 0), (CLEARED, 1_000_000)] {
        let mut f = fixture();
        let (agent, record) = new_agent(&mut f);
        expect_error_named(close_trial(&mut f, &agent, 0, verdict), "TrialNotOpen");

        let meta = open_trial(&mut f, &record).expect("the trial");
        let opened = TrialOpenedEvent {
            agent: agent.pubkey(),
            trial_seq: 1,
            trial_epoch: 1,
            slot: current_slot(&f.env.svm),
            seq: 1,
        };
        assert_eq!(expect_trial_opened(&meta), opened);
        assert_eq!(standing(&f, &record), (false, true));
        expect_error_named(open_trial(&mut f, &record), "OnTrial");

        advance_slots(&mut f.env.svm, slots);
        let meta = close_trial(&mut f, &agent, 1, verdict).expect("the verdict");
        let closed = TrialClosedEvent {
            agent: agent.pubkey(),
            trial_seq: 1,
            verdict,
            slot: current_slot(&f.env.svm),
            seq: 2,
        };
        assert_eq!(expect_trial_closed(&meta), closed);
        // A verdict of guilty doesn't ban. The ban is an instruction of its own.
        assert_eq!(standing(&f, &record), (false, false));
        for second in [CLEARED, CAUGHT] {
            expect_error_named(close_trial(&mut f, &agent, 1, second), "TrialNotOpen");
        }
    }
}

/// The agent signs a verdict together with the venue, so it could keep one that clears it and send it in a later
/// trial.
#[test]
fn a_verdict_ends_only_the_trial_it_names() {
    let mut f = fixture();
    let (agent, record) = new_agent(&mut f);
    open_trial(&mut f, &record).expect("the first trial");
    close_trial(&mut f, &agent, 1, CAUGHT).expect("the first verdict");
    open_trial(&mut f, &record).expect("the second trial");
    for other in [0, 1, 3] {
        expect_error_named(close_trial(&mut f, &agent, other, CLEARED), "TrialNotOpen");
    }
    assert_eq!(standing(&f, &record), (false, true));
    close_trial(&mut f, &agent, 2, CLEARED).expect("the second verdict");
    assert_eq!(standing(&f, &record), (false, false));
}

#[test]
fn no_other_wallet_signs_a_verdict_for_the_agent() {
    let mut f = fixture();
    let (_, record) = new_agent(&mut f);
    let (other, _) = new_agent(&mut f);
    open_trial(&mut f, &record).expect("the trial");
    let key = &f.trial_close_key;
    let verdict = ix::venue_close_trial(&other.pubkey(), &key.pubkey(), &record, 1, CLEARED);
    let refused = send(&mut f.env.svm, &f.env.payer, verdict, &[&other, key]);
    expect_custom_error(refused, CONSTRAINT_SEEDS);
    assert_eq!(standing(&f, &record), (false, true));
}

#[test]
fn a_ban_ends_an_open_trial_and_blocks_a_new_one() {
    let mut f = fixture();
    let (agent, record) = new_agent(&mut f);
    open_trial(&mut f, &record).expect("the trial");
    ban(&mut f, &record).expect("the ban");
    assert_eq!(standing(&f, &record), (true, false));
    expect_error_named(close_trial(&mut f, &agent, 1, CLEARED), "TrialNotOpen");
    expect_error_named(open_trial(&mut f, &record), "Banned");
}

/// The ban key can end a trial too. That is no verdict, so the agent isn't safe from another trial.
#[test]
fn reinstating_an_agent_ends_its_open_trial() {
    let mut f = fixture();
    let (agent, record) = new_agent(&mut f);
    open_trial(&mut f, &record).expect("the trial");
    reinstate(&mut f, &record).expect("the end of the trial");
    assert_eq!(standing(&f, &record), (false, false));
    expect_error_named(close_trial(&mut f, &agent, 1, CAUGHT), "TrialNotOpen");
    open_trial(&mut f, &record).expect("another trial");
}

/// 432,000 slots, which is about a day.
#[test]
fn a_cleared_agent_is_safe_from_another_trial_for_432_000_slots_and_a_caught_one_is_not() {
    let mut f = fixture();
    let (agent, record) = new_agent(&mut f);
    open_trial(&mut f, &record).expect("the first trial");
    close_trial(&mut f, &agent, 1, CAUGHT).expect("a verdict of guilty");
    open_trial(&mut f, &record).expect("the second trial, at once");
    close_trial(&mut f, &agent, 2, CLEARED).expect("a verdict of not guilty");
    expect_error_named(open_trial(&mut f, &record), "AgentImmune");
    advance_slots(&mut f.env.svm, TRIAL_CLEARED_COOLDOWN_SLOTS - 1);
    expect_error_named(open_trial(&mut f, &record), "AgentImmune");
    advance_slots(&mut f.env.svm, 1);
    open_trial(&mut f, &record).expect("the third trial");
}

/// On the curve and in the pool. The sell is compared with the same sell of an agent in good standing.
#[test]
fn a_banned_agent_and_one_on_trial_sell_at_the_usual_price_and_cannot_buy() {
    for graduated in [false, true] {
        let mut f = fixture();
        let (agent, mint) = launch(&mut f, 0x0b);
        advance_slots(&mut f.env.svm, LAUNCH_FEE_SLOTS);
        let wallet = agent.pubkey();
        let lamports = if graduated { 2 * SOL } else { SOL / 10 };
        let buy = || ix::buy(&wallet, &mint, lamports, 0);
        let meta = send(&mut f.env.svm, &agent, buy(), &[]).expect("a buy in good standing");
        assert_eq!(expect_trade(&meta).phase_after, u8::from(graduated));
        let own = associated_token_address(&wallet, &mint);
        let tokens = read_token_amount(&f.env.svm, &own);
        let sell = || ix::sell(&wallet, &mint, tokens, 0);

        // The trade, the SOL that the agent gets and the tokens that it has left.
        let sold = |f: &Fixture| {
            let mut svm = f.env.svm.clone();
            let meta = send(&mut svm, &agent, sell(), &[]).expect("the sell");
            let got = lamports_of(&svm, &wallet) - lamports_of(&f.env.svm, &wallet);
            (expect_trade(&meta), got, read_token_amount(&svm, &own))
        };
        let usual = sold(&f);

        let record = clanker_address(&wallet);
        type Accuse = fn(&mut Fixture, &Address) -> TransactionResult;
        for (accuse, error) in [(open_trial as Accuse, "OnTrial"), (ban, "Banned")] {
            accuse(&mut f, &record).expect("the accusation");
            expect_error_named(send(&mut f.env.svm, &agent, buy(), &[]), error);
            assert_eq!(sold(&f), usual, "{error}");
        }
    }
}
