//! The settings: who creates them, which values are refused, how the admin changes them, and how it hands over its
//! role. Which key signs what is tested in `key_power_tests`.

use crate::events::{
    expect_admin_accepted, expect_admin_proposed, expect_global_config_set, AdminAcceptedEvent,
    AdminProposedEvent, GlobalConfigSetEvent,
};
use crate::harness::{
    current_slot, encode_programdata_state, expect_custom_error, expect_error_named,
    global_config_address, programdata_address, send, send_admin, setup, TestEnv,
    ACCOUNT_ALREADY_IN_USE,
};
use crate::ix::{
    admin_accept_admin, admin_clear_bans, admin_clear_trials, admin_init_global_config,
    admin_propose_admin, admin_resume_card_claims, admin_set_global_config, valid_params,
    venue_pause_card_claims, ParamsArgs,
};
use crate::market::Market;
use crate::setup::{
    config_offsets as offsets, fixture, global_config_bytes, patch_account_data,
    read_global_config, set_account_bytes, Fixture,
};
use crate::setup::{launch_params, pack_vault_address, read_token_amount};
use litesvm::types::TransactionResult;
use oc_math::{CoinState, LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

/// The nine keys of the settings.
pub(crate) const ROLES: [fn(&mut ParamsArgs) -> &mut Address; 9] = [
    |p| &mut p.admission_authority,
    |p| &mut p.ban_authority,
    |p| &mut p.launch_authority,
    |p| &mut p.trial_open_authority,
    |p| &mut p.trial_close_authority,
    |p| &mut p.card_lock_authority,
    |p| &mut p.card_claim_authority,
    |p| &mut p.card_pause_authority,
    |p| &mut p.fee_redirect_authority,
];

/// Creates the settings with the program's upgrade authority.
fn create(env: &mut TestEnv, params: &ParamsArgs) -> TransactionResult {
    let instruction = admin_init_global_config(params, &env.upgrade_authority.pubkey());
    let signers = [&env.upgrade_authority];
    send(&mut env.svm, &env.payer, instruction, &signers)
}

pub(crate) fn change(env: &mut TestEnv, params: &ParamsArgs) -> TransactionResult {
    let set = |seq| admin_set_global_config(params, &env.admin.pubkey(), seq);
    send_admin(&mut env.svm, &env.payer, set, &[&env.admin])
}

/// The record holds these settings. No other admin is proposed, claims run and both epochs are 1. The two counters aren't
/// compared here.
#[track_caller]
fn expect_stored(env: &TestEnv, params: &ParamsArgs) {
    let stored = env.svm.get_account(&global_config_address());
    let stored = stored.expect("the settings").data;
    let mut wanted = global_config_bytes(params);
    let counters = offsets::EVENT_SEQ..offsets::SETTINGS_SEQ + 8;
    wanted[counters.clone()].copy_from_slice(&stored[counters]);
    assert_eq!(stored, wanted);
}

/// Otherwise the first person to call the new program would be its admin.
#[test]
fn only_the_upgrade_authority_creates_the_settings_and_only_once() {
    let mut env = setup();
    let params = valid_params();
    let stranger = Keypair::new();
    env.svm.airdrop(&stranger.pubkey(), SOL).expect("SOL");
    let by_stranger = admin_init_global_config(&params, &stranger.pubkey());
    let refused = send(&mut env.svm, &env.payer, by_stranger.clone(), &[&stranger]);
    expect_error_named(refused, "Unauthorized");

    // The stranger names the data of a program that it may upgrade itself.
    let its_program_data = Address::new_unique();
    set_account_bytes(
        &mut env.svm,
        its_program_data,
        encode_programdata_state(&stranger.pubkey()),
        solana_sdk_ids::bpf_loader_upgradeable::id(),
    );
    let mut instruction = by_stranger;
    instruction.accounts[3].pubkey = its_program_data;
    let refused = send(&mut env.svm, &env.payer, instruction, &[&stranger]);
    expect_error_named(refused, "AccountMismatch");
    assert!(env.svm.get_account(&global_config_address()).is_none());

    let meta = create(&mut env, &params).expect("the settings");
    expect_stored(&env, &params);
    let event = GlobalConfigSetEvent::of(&params, current_slot(&env.svm), 0);
    assert_eq!(expect_global_config_set(&meta), event);

    expect_custom_error(create(&mut env, &params), ACCOUNT_ALREADY_IN_USE);
}

/// Solana notes in the program's data account that nobody can upgrade it any more. Then the settings can't be created
/// either, so this has to happen before.
#[test]
fn without_an_upgrade_authority_nobody_creates_the_settings() {
    let mut env = setup();
    let before = env.svm.clone();
    let has_an_authority = 12;
    patch_account_data(&mut env.svm, &programdata_address(), has_an_authority, &[0]);
    let stranger = Keypair::new();
    env.svm.airdrop(&stranger.pubkey(), SOL).expect("SOL");
    let by_stranger = admin_init_global_config(&valid_params(), &stranger.pubkey());
    let refused = send(&mut env.svm, &env.payer, by_stranger, &[&stranger]);
    expect_error_named(refused, "Unauthorized");
    expect_error_named(create(&mut env, &valid_params()), "Unauthorized");
    env.svm = before;
    create(&mut env, &valid_params()).expect("the settings while there is one");
}

/// Each value alone is refused, when the settings are created as well as when they are changed.
#[test]
fn settings_outside_their_limits_are_refused() {
    type Case = (&'static str, fn(&mut ParamsArgs));
    let cases: [Case; 6] = [
        ("a pack share above 10%", |p| p.pack_share_bps = 1_001),
        ("a claim limit above 100%", |p| {
            p.pack_window_cap_bps = 10_001;
        }),
        ("a pack share below 1%", |p| p.pack_share_bps = 99),
        ("a virtual reserve below 0.1 SOL", |p| {
            p.virtual_sol_0 = 99_999_999;
        }),
        ("a virtual reserve above 10,000,000 SOL", |p| {
            p.virtual_sol_0 = 10_000_000 * SOL + 1;
        }),
        ("no treasury", |p| p.treasury = Address::default()),
    ];
    for (name, break_it) in cases {
        let mut env = setup();
        let mut good = valid_params();
        good.admin = env.admin.pubkey();
        let mut bad = good.clone();
        break_it(&mut bad);
        let created = create(&mut env, &bad);
        create(&mut env, &good).expect("the settings");
        for refused in [created, change(&mut env, &bad)] {
            assert!(refused.is_err(), "{name}");
            expect_error_named(refused, "InvalidConfig");
        }
        expect_stored(&env, &good);
    }
}

/// The pack share is nothing, or 1% to 10%. The claim limit goes from nothing to 100%.
#[test]
fn settings_at_their_limits_are_accepted() {
    for (pack_share_bps, pack_window_cap_bps) in [(1_000, 10_000), (100, 0), (0, 0)] {
        for virtual_sol_0 in [SOL / 10, 10_000_000 * SOL] {
            let mut env = setup();
            let params = ParamsArgs {
                virtual_sol_0,
                pack_share_bps,
                pack_window_cap_bps,
                ..valid_params()
            };
            create(&mut env, &params).expect("the settings");
            expect_stored(&env, &params);
        }
    }
}

/// Without an admin nobody could change the settings again.
#[test]
fn the_settings_are_not_created_without_an_admin() {
    let mut env = setup();
    let nobody = ParamsArgs {
        admin: Address::default(),
        ..valid_params()
    };
    expect_error_named(create(&mut env, &nobody), "InvalidConfig");
    create(&mut env, &valid_params()).expect("the settings with an admin");
}

/// The empty address switches a key off. One wallet can have every role, also next to the admin's.
#[test]
fn the_keys_can_all_be_switched_off_or_all_be_one_wallet() {
    let mut f = fixture();
    for key in [Address::default(), f.config.admin] {
        let mut params = f.config.clone();
        for role in ROLES {
            *role(&mut params) = key;
        }
        change(&mut f.env, &params).expect("the settings");
        expect_stored(&f.env, &params);
    }
}

#[test]
fn the_admin_changes_every_setting_but_the_admin() {
    let mut f = fixture();
    let next = ParamsArgs {
        admin: f.config.admin,
        virtual_sol_0: 400_000_000,
        pack_share_bps: 700,
        pack_window_cap_bps: 1_800,
        ..valid_params()
    };
    let meta = change(&mut f.env, &next).expect("the change");
    expect_stored(&f.env, &next);
    let event = GlobalConfigSetEvent::of(&next, current_slot(&f.env.svm), 1);
    assert_eq!(expect_global_config_set(&meta), event);
}

/// Each instruction of the admin that changes the settings, written for the settings as they are.
fn every_change(f: &Fixture) -> [Instruction; 5] {
    let admin = f.env.admin.pubkey();
    let seq = read_global_config(&f.env.svm).settings_seq;
    [
        admin_set_global_config(&f.config, &admin, seq),
        admin_propose_admin(&admin, &Address::new_unique(), seq),
        admin_clear_bans(&admin, seq),
        admin_clear_trials(&admin, seq),
        admin_resume_card_claims(&admin, &global_config_address(), seq),
    ]
}

fn pause_claims(f: &mut Fixture, pause_key: &Keypair) {
    let pause = venue_pause_card_claims(&pause_key.pubkey(), &global_config_address());
    send(&mut f.env.svm, &f.env.payer, pause, &[pause_key]).expect("the pause");
}

/// A signed instruction can stay unsent for a long time. If an admin has changed the settings since then, it fails,
/// or it would undo what it knows nothing of. The change of admin counts too.
#[test]
fn an_instruction_written_for_older_settings_is_refused() {
    let mut f = fixture();
    let old = f.env.admin.insecure_clone();
    let new = Keypair::new();
    let pause_key = Keypair::new();
    let mut params = f.config.clone();
    params.card_pause_authority = pause_key.pubkey();
    change(&mut f.env, &params).expect("the pause key");
    pause_claims(&mut f, &pause_key);

    let start = f.env.svm.clone();
    for i in 0..every_change(&f).len() {
        f.env.svm = start.clone();
        let written = every_change(&f);
        let change = written[i].clone();
        send(&mut f.env.svm, &old, change, &[]).expect("the first change");
        let settings = f.env.svm.get_account(&global_config_address());
        for instruction in written {
            let refused = send(&mut f.env.svm, &old, instruction, &[]);
            expect_error_named(refused, "SettingsChanged");
        }
        assert!(f.env.svm.get_account(&global_config_address()) == settings);
    }

    f.env.svm = start;
    let propose = |seq| admin_propose_admin(&old.pubkey(), &new.pubkey(), seq);
    send_admin(&mut f.env.svm, &old, propose, &[]).expect("the offer");
    // The next admin writes a change before it accepts.
    let seq = read_global_config(&f.env.svm).settings_seq;
    let early = admin_clear_bans(&new.pubkey(), seq);
    let accept = admin_accept_admin(&new.pubkey());
    send(&mut f.env.svm, &old, accept, &[&new]).expect("the acceptance");
    let refused = send(&mut f.env.svm, &old, early, &[&new]);
    expect_error_named(refused, "SettingsChanged");
}

/// Otherwise whoever has the pause key could stop the admin by pausing again and again, also from replacing that key.
#[test]
fn a_pause_of_the_card_claims_does_not_stop_the_admin() {
    let mut f = fixture();
    let admin = f.env.admin.insecure_clone();
    let pause_key = Keypair::new();
    let mut params = f.config.clone();
    params.card_pause_authority = pause_key.pubkey();
    change(&mut f.env, &params).expect("the pause key");
    let start = f.env.svm.clone();
    for instruction in every_change(&f) {
        f.env.svm = start.clone();
        pause_claims(&mut f, &pause_key);
        let done = send(&mut f.env.svm, &admin, instruction, &[]);
        done.expect("a change that was signed before the pause");
    }
}

/// The new admin has to accept with its own key, so a mistyped address can't take the role. From then on the old
/// admin's signature is worth nothing.
#[test]
fn a_new_admin_has_to_accept() {
    let mut f = fixture();
    let old = f.env.admin.insecure_clone();
    let new = Keypair::new();
    let propose = |seq| admin_propose_admin(&old.pubkey(), &new.pubkey(), seq);
    let meta = send_admin(&mut f.env.svm, &f.env.payer, propose, &[&old]).expect("the offer");
    let offered = AdminProposedEvent {
        admin: old.pubkey(),
        pending_admin: new.pubkey(),
        slot: current_slot(&f.env.svm),
        seq: 1,
    };
    assert_eq!(expect_admin_proposed(&meta), offered);
    let settings = read_global_config(&f.env.svm);
    assert_eq!(settings.admin, old.pubkey());
    assert_eq!(settings.pending_admin, new.pubkey());

    // New settings leave the offer open.
    let params = f.config.clone();
    change(&mut f.env, &params).expect("a change by the old admin");

    let accept = admin_accept_admin(&new.pubkey());
    let meta = send(&mut f.env.svm, &f.env.payer, accept, &[&new]).expect("the acceptance");
    let accepted = AdminAcceptedEvent {
        previous_admin: old.pubkey(),
        admin: new.pubkey(),
        slot: current_slot(&f.env.svm),
        seq: 3,
    };
    assert_eq!(expect_admin_accepted(&meta), accepted);
    let settings = read_global_config(&f.env.svm);
    assert_eq!(settings.admin, new.pubkey());
    assert_eq!(settings.pending_admin, Address::default());

    expect_error_named(change(&mut f.env, &params), "Unauthorized");
    let set = |seq| admin_set_global_config(&params, &new.pubkey(), seq);
    send_admin(&mut f.env.svm, &f.env.payer, set, &[&new]).expect("a change by the new admin");
}

/// The admin withdraws an offer by offering the role to nobody.
#[test]
fn an_offer_to_a_new_admin_can_be_withdrawn() {
    let mut f = fixture();
    let admin = f.env.admin.insecure_clone();
    let candidate = Keypair::new();
    for next in [candidate.pubkey(), Address::default()] {
        let propose = |seq| admin_propose_admin(&admin.pubkey(), &next, seq);
        send_admin(&mut f.env.svm, &f.env.payer, propose, &[&admin]).expect("the offer");
    }
    let accept = admin_accept_admin(&candidate.pubkey());
    let refused = send(&mut f.env.svm, &f.env.payer, accept, &[&candidate]);
    expect_error_named(refused, "Unauthorized");
    assert_eq!(read_global_config(&f.env.svm).admin, admin.pubkey());
}

/// A coin keeps the price and the pack share that the settings had at its launch.
#[test]
fn new_settings_do_not_change_a_coin_that_exists() {
    let mut market = Market::just_launched(300_000_000, 1_000);
    market.wait(LAUNCH_FEE_SLOTS);
    let mut params = market.f.config.clone();
    (params.virtual_sol_0, params.pack_share_bps) = (30 * SOL, 0);
    change(&mut market.f.env, &params).expect("the new settings");
    let trade = market.graduate(SOL);
    let mut old = CoinState::launched(300_000_000, launch_params(1_000));
    let quote = old
        .buy(SOL, 0, Some(LAUNCH_FEE_SLOTS))
        .expect("oc_math's buy");
    assert_eq!(trade.tokens, quote.tokens_out);
    let vault = pack_vault_address(&market.mint);
    let packed = read_token_amount(&market.f.env.svm, &vault);
    assert_eq!(packed, launch_params(1_000).pack_tokens);
}
