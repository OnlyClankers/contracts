//! What the README promises about bans, trials and keys, over every instruction.

use crate::admin_tests::{change, ROLES};
use crate::harness::{expect_error_named, global_config_address, program_id, send};
use crate::ix::venue_pause_card_claims;
use crate::market::Market;
use crate::setup::{
    associated_token_address, clanker_address, config_offsets as settings, patch_account_data,
    read_coin, read_token_amount, set_clanker_banned, set_clanker_trial_open, COIN_LEN,
};
use crate::valid_calls::{instructions_of, valid_call, Call};
use litesvm::LiteSVM;
use oc_math::{LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_keypair::{Keypair, Signer};
use solana_message::Message;
use solana_transaction::Transaction;

/// Every instruction that a key of the settings signs, with the key's place there. The upgrade authority signs
/// `admin_init_global_config`.
const SIGNED_BY_A_KEY: [(&str, usize); 19] = [
    ("admin_set_global_config", settings::ADMIN),
    ("admin_propose_admin", settings::ADMIN),
    ("admin_accept_admin", settings::PENDING_ADMIN),
    ("admin_clear_bans", settings::ADMIN),
    ("admin_clear_trials", settings::ADMIN),
    ("admin_restore_creator_fees", settings::ADMIN),
    ("admin_withdraw_pack_tokens", settings::ADMIN),
    ("admin_resume_card_claims", settings::ADMIN),
    ("venue_admit_agent", settings::ADMISSION_AUTHORITY),
    ("venue_ban_agent", settings::BAN),
    ("venue_reinstate_agent", settings::BAN),
    ("venue_open_trial", settings::TRIAL_OPEN),
    ("venue_close_trial", settings::TRIAL_CLOSE),
    ("venue_claim_card_tokens", settings::CARD_CLAIM),
    ("venue_claim_card_nft", settings::CARD_CLAIM),
    ("venue_pause_card_claims", settings::CARD_PAUSE),
    ("venue_redirect_creator_fees", settings::FEE_REDIRECT),
    ("agent_launch_coin", settings::LAUNCH),
    ("agent_lock_card_nft", settings::CARD_LOCK),
];

/// The admin, the proposed admin and the nine keys.
const KEYS: [usize; 11] = [
    settings::ADMIN,
    settings::PENDING_ADMIN,
    settings::ADMISSION_AUTHORITY,
    settings::BAN,
    settings::LAUNCH,
    settings::TRIAL_OPEN,
    settings::TRIAL_CLOSE,
    settings::CARD_LOCK,
    settings::CARD_CLAIM,
    settings::CARD_PAUSE,
    settings::FEE_REDIRECT,
];

fn key_in_settings(svm: &LiteSVM, place: usize) -> Address {
    let data = svm
        .get_account(&global_config_address())
        .expect("the settings")
        .data;
    Address::new_from_array(data[place..place + 32].try_into().expect("32 bytes"))
}

fn put_into_settings(svm: &mut LiteSVM, place: usize, key: &Address) {
    patch_account_data(svm, &global_config_address(), place, key.as_ref());
}

/// Puts `new` into the place of `old`, as an account and as a signer.
fn sign_instead(call: &mut Call, old: &Address, new: &Keypair) {
    for account in &mut call.instruction.accounts {
        if account.pubkey == *old {
            account.pubkey = new.pubkey();
        }
    }
    call.signers.retain(|key| key.pubkey() != *old);
    call.signers.push(new.insecure_clone());
}

/// The admin included: it can't ban or admit an agent, unless it first makes one of its own keys the key for that.
#[test]
fn each_instruction_takes_only_its_own_key() {
    let listed: Vec<&str> = SIGNED_BY_A_KEY.iter().map(|(name, _)| *name).collect();
    for (name, _) in instructions_of("onlyclankers") {
        let by_a_key = name.starts_with("admin_") || name.starts_with("venue_");
        let listed = listed.contains(&name.as_str());
        assert!(
            listed || !by_a_key || name == "admin_init_global_config",
            "{name}"
        );
    }
    for (name, own_place) in SIGNED_BY_A_KEY {
        let mut call = valid_call(name);
        let own = key_in_settings(&call.svm, own_place);
        for place in KEYS.into_iter().filter(|place| *place != own_place) {
            let other = Keypair::new();
            put_into_settings(&mut call.svm, place, &other.pubkey());
            let mut wrong = call.clone();
            sign_instead(&mut wrong, &own, &other);
            let result = wrong.run();
            assert!(result.is_err(), "{name} signed by the key at {place}");
            expect_error_named(result, "Unauthorized");
        }
        // With all the other keys changed the right one still signs.
        let result = call.run();
        assert!(result.is_ok(), "{name}: {:?}", result.err());
    }
}

/// A stolen key is useless from the moment at which the admin replaces it or switches it off.
#[test]
fn a_key_that_was_replaced_or_switched_off_signs_nothing() {
    for (name, place) in SIGNED_BY_A_KEY {
        let call = valid_call(name);
        let old = key_in_settings(&call.svm, place);
        let new = Keypair::new();
        for in_settings in [new.pubkey(), Address::default()] {
            let mut call = call.clone();
            put_into_settings(&mut call.svm, place, &in_settings);
            let result = call.run();
            assert!(result.is_err(), "{name} with the old key");
            expect_error_named(result, "Unauthorized");
        }
        let mut call = call;
        put_into_settings(&mut call.svm, place, &new.pubkey());
        sign_instead(&mut call, &old, &new);
        let result = call.run();
        assert!(result.is_ok(), "{name}: {:?}", result.err());
    }
}

/// Whether somebody can make a signature of the empty address is up to Solana. The program doesn't take one.
#[test]
fn nobody_signs_as_a_key_that_is_switched_off() {
    for (name, place) in SIGNED_BY_A_KEY {
        // The settings refuse an empty admin.
        if place == settings::ADMIN {
            continue;
        }
        let mut call = valid_call(name);
        let key = key_in_settings(&call.svm, place);
        put_into_settings(&mut call.svm, place, &Address::default());
        for account in &mut call.instruction.accounts {
            if account.pubkey == key {
                account.pubkey = Address::default();
            }
        }
        // As if there were a valid signature for each address.
        let mut svm = call.svm.with_sigverify(false);
        let message = Message::new_with_blockhash(
            &[call.instruction],
            Some(&call.payer.pubkey()),
            &svm.latest_blockhash(),
        );
        let result = svm.send_transaction(Transaction::new_unsigned(message));
        assert!(result.is_err(), "{name} signed by the empty address");
        expect_error_named(result, "Unauthorized");
    }
}

/// The coin that the call names, and its mint.
fn coin_of(call: &Call) -> (Address, Address) {
    let coin = call.instruction.accounts.iter().find_map(|meta| {
        let account = call.svm.get_account(&meta.pubkey)?;
        let is_coin = account.owner == program_id() && account.data.len() == COIN_LEN;
        is_coin.then_some(meta.pubkey)
    });
    let coin = coin.expect("a coin");
    (coin, read_coin(&call.svm, &coin).mint)
}

/// A banned agent, or one on trial, can't buy, launch, add liquidity or lock cards. It can sell, remove liquidity, claim
/// and redeem cards, and receive its creator fees.
#[test]
fn what_a_banned_agent_and_one_on_trial_can_and_cannot_do() {
    type Mark = fn(&mut LiteSVM, &Address, bool);
    let marks: [(&str, Mark); 2] = [
        ("Banned", set_clanker_banned),
        ("OnTrial", set_clanker_trial_open),
    ];
    for (error, mark) in marks {
        for name in [
            "agent_buy",
            "agent_launch_coin",
            "agent_add_liquidity",
            "agent_lock_card_nft",
        ] {
            let mut call = valid_call(name);
            let agent = call.signers[0].pubkey();
            mark(&mut call.svm, &agent, true);
            let result = call.run();
            assert!(result.is_err(), "{name} by an agent that is {error}");
            expect_error_named(result, error);
        }
        for name in [
            "agent_sell",
            "agent_remove_liquidity",
            "venue_claim_card_tokens",
            "venue_claim_card_nft",
            "public_redeem_card_nft",
            "public_claim_creator_fees",
        ] {
            let mut call = valid_call(name);
            // A claim of fees isn't signed by the creator, who is its second account.
            let agent = match call.signers.first() {
                Some(signer) => signer.pubkey(),
                None => call.instruction.accounts[1].pubkey,
            };
            assert!(call.svm.get_account(&clanker_address(&agent)).is_some());
            mark(&mut call.svm, &agent, true);
            let result = call.run();
            assert!(result.is_ok(), "{name} ({error}): {:?}", result.err());
        }
    }
}

/// After every instruction whose name starts with `admin_` or `venue_`, a coin in its pool holds at least what it held. A
/// launch makes a new coin, and a card lock takes tokens only from the agent. Only an upgrade of the program could take
/// something out.
#[test]
fn no_key_takes_anything_out_of_a_pool() {
    for (name, accounts) in instructions_of("onlyclankers") {
        let by_a_key = name.starts_with("admin_") || name.starts_with("venue_");
        if !by_a_key || !accounts.iter().any(|(account, _)| account == "coin") {
            continue;
        }
        let mut call = valid_call(&name);
        let (coin, mint) = coin_of(&call);
        let holds = |svm: &LiteSVM| {
            let books = read_coin(svm, &coin);
            (
                svm.get_account(&coin).expect("the coin").lamports,
                read_token_amount(svm, &associated_token_address(&coin, &mint)),
                books.sol_reserve,
                books.pool_tokens,
            )
        };
        let before = holds(&call.svm);
        let result = call.run();
        assert!(result.is_ok(), "{name}: {:?}", result.err());
        let after = holds(&call.svm);
        assert!(
            after.0 >= before.0
                && after.1 >= before.1
                && after.2 >= before.2
                && after.3 >= before.3,
            "{name}: {before:?} became {after:?}"
        );
    }
}

/// Everything that a key can switch off is off, and an agent trades on the curve and in the pool.
#[test]
fn no_key_pauses_trading() {
    let mut market = Market::just_launched(300_000_000, 1_000);
    let pause_key = Keypair::new();
    let mut settings = market.f.config.clone();
    settings.card_pause_authority = pause_key.pubkey();
    change(&mut market.f.env, &settings).expect("a key for the pause");
    let pause = venue_pause_card_claims(&pause_key.pubkey(), &global_config_address());
    let paused = send(
        &mut market.f.env.svm,
        &market.f.env.payer,
        pause,
        &[&pause_key],
    );
    paused.expect("the pause");
    for role in ROLES {
        *role(&mut settings) = Address::default();
    }
    settings.pack_window_cap_bps = 0;
    settings.pack_share_bps = 0;
    change(&mut market.f.env, &settings).expect("no key at all");

    market.wait(LAUNCH_FEE_SLOTS);
    let agent = market.creator.insecure_clone();
    for (lamports, phase) in [(SOL / 10, 0), (2 * SOL, 1), (SOL / 10, 1)] {
        assert_eq!(market.buy(&agent, lamports).phase_after, phase);
        market.sell(&agent, market.tokens(&agent.pubkey()) / 2);
    }
}
