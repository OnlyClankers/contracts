//! A wrong account in a call that has the right form: it belongs to another coin or another agent, or it has another
//! purpose. These tests go through every instruction of the published interface. `account_copy_tests` tries copies of the
//! right accounts.

use crate::card_tests::{card_set_address, card_vault_address, init_card_set};
use crate::harness::{error_number, send, CONSTRAINT_ADDRESS, CONSTRAINT_SEEDS};
use crate::ix::add_liquidity;
use crate::market::launch_and_graduate;
use crate::pack_tests::set_card_config;
use crate::setup::{
    associated_token_address, card_collection_address, card_oracle_address, clanker_address,
    coin_address, fixture, inject_admitted_agent, liquidity_position_address, pack_vault_address,
    read_global_config, set_account_bytes, token_2022_program_id, token_account_bytes,
};
use crate::valid_calls::{instructions_of, valid_call, Call};
use litesvm::types::TransactionResult;
use litesvm::LiteSVM;
use oc_math::{SOL, TOKEN};
use solana_account::Account;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_instruction_error::InstructionError;
use solana_keypair::{Keypair, Signer};
use solana_transaction_error::TransactionError;
use std::collections::BTreeSet;

/// Exchanges the account at `index`.
pub(crate) fn replace_at(instruction: &Instruction, index: usize, to: Address) -> Instruction {
    let mut replaced = instruction.clone();
    replaced.accounts[index].pubkey = to;
    replaced
}

/// The errors that say that an account is the wrong one. Which of the three it is depends on the check that comes first.
fn names_a_wrong_account(result: &TransactionResult) -> bool {
    let errors = [
        error_number("AccountMismatch"),
        CONSTRAINT_SEEDS,
        CONSTRAINT_ADDRESS,
    ]
    .map(|number| TransactionError::InstructionError(0, InstructionError::Custom(number)));
    matches!(result, Err(failed) if errors.contains(&failed.err))
}

/// Asserts that the transaction was refused because of a wrong account.
#[track_caller]
pub(crate) fn expect_wrong_account(result: TransactionResult) {
    let refused = names_a_wrong_account(&result);
    let outcome = result.map(|_| "it landed").map_err(|failed| failed.err);
    assert!(refused, "{outcome:?}");
}

/// The call is refused with each of the wrong accounts, and lands as it is, so nothing else was wrong with it.
fn assert_refused(name: &str, mut call: Call, wrong: &[(usize, String, Address)]) {
    let signers: Vec<&Keypair> = call.signers.iter().collect();
    for (index, what, address) in wrong {
        let changed = replace_at(&call.instruction, *index, *address);
        let result = send(&mut call.svm, &call.payer, changed, &signers);
        let refused = names_a_wrong_account(&result);
        let outcome = result.map(|_| "it landed").map_err(|failed| failed.err);
        assert!(refused, "{name} with {what}: {outcome:?}");
    }
    let landed = send(&mut call.svm, &call.payer, call.instruction, &signers);
    assert!(landed.is_ok(), "{name} as it is: {:?}", landed.err());
}

/// The accounts that belong to a coin, by their names in the interface. `wallet` is the user of the call.
fn accounts_of_a_coin(
    svm: &LiteSVM,
    mint: &Address,
    wallet: &Address,
) -> Vec<(&'static str, Address)> {
    let coin = coin_address(mint);
    let card_set = card_set_address(mint);
    let treasury = read_global_config(svm).treasury;
    vec![
        ("mint", *mint),
        ("coin", coin),
        ("coin_token_account", associated_token_address(&coin, mint)),
        ("pack_vault", pack_vault_address(mint)),
        ("card_set", card_set),
        ("card_vault", card_vault_address(&card_set, mint)),
        ("collection", card_collection_address(mint)),
        ("card_oracle", card_oracle_address(mint)),
        ("position", liquidity_position_address(mint, wallet)),
        (
            "agent_token_account",
            associated_token_address(wallet, mint),
        ),
        (
            "holder_token_account",
            associated_token_address(wallet, mint),
        ),
        (
            "treasury_token_account",
            associated_token_address(&treasury, mint),
        ),
    ]
}

fn place_of(accounts: &[(String, bool)], name: &str) -> Option<usize> {
    accounts.iter().position(|(account, _)| account == name)
}

/// Another coin in its pool, with a card set: its mint, and its accounts to put next to the coin of a call.
fn another_coin() -> (Address, Vec<(Address, Account)>) {
    let mut f = fixture();
    let (claim_key, pause_key) = (Keypair::new(), Keypair::new());
    set_card_config(&mut f, 1_000, &claim_key, &pause_key);
    let (_, mint) = launch_and_graduate(&mut f, 0xcc);
    init_card_set(&mut f, &mint);
    let svm = &f.env.svm;
    let accounts = accounts_of_a_coin(svm, &mint, &f.env.payer.pubkey())
        .into_iter()
        .filter_map(|(_, address)| Some((address, svm.get_account(&address)?)))
        .collect();
    (mint, accounts)
}

/// Gives the wallet tokens of the coin.
fn add_tokens(svm: &mut LiteSVM, wallet: &Address, mint: &Address) {
    set_account_bytes(
        svm,
        associated_token_address(wallet, mint),
        token_account_bytes(mint, wallet, 100_000_000 * TOKEN),
        token_2022_program_id(),
    );
}

/// Puts a part of the agent's tokens into the coin's pool.
fn add_position(svm: &mut LiteSVM, agent: &Keypair, mint: &Address) {
    let add = add_liquidity(&agent.pubkey(), mint, SOL / 10, u64::MAX, 0);
    send(svm, agent, add, &[]).expect("the position");
}

#[test]
fn no_call_takes_an_account_of_another_coin() {
    let (other_mint, accounts_of_the_other) = another_coin();
    let mut tried = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (name, accounts) in instructions_of("onlyclankers") {
        // A call that names nothing of a coin but its record is simply a call for that coin.
        let Some(mint_place) = place_of(&accounts, "mint") else {
            continue;
        };
        let mut call = valid_call(&name);
        let mint = call.instruction.accounts[mint_place].pubkey;
        for (address, account) in &accounts_of_the_other {
            call.svm
                .set_account(*address, account.clone())
                .expect("the other coin");
        }
        let wallet = call.instruction.accounts[0].pubkey;
        let treasury = read_global_config(&call.svm).treasury;
        for owner in [&wallet, &treasury] {
            add_tokens(&mut call.svm, owner, &other_mint);
        }
        if place_of(&accounts, "position").is_some() {
            add_position(&mut call.svm, &call.signers[0], &other_mint);
        }
        let own = accounts_of_a_coin(&call.svm, &mint, &wallet);
        let others = accounts_of_a_coin(&call.svm, &other_mint, &wallet);
        let mut wrong = Vec::new();
        for ((account, right), (_, other)) in own.into_iter().zip(others) {
            names.insert(account);
            if let Some(index) = place_of(&accounts, account) {
                assert_eq!(call.instruction.accounts[index].pubkey, right, "{account}");
                wrong.push((index, format!("another coin's {account}"), other));
                tried.insert(account);
            }
        }
        assert_refused(&name, call, &wrong);
    }
    assert_eq!(tried, names);
}

/// The accounts that belong to a wallet, by their names in the interface.
fn accounts_of_a_wallet(wallet: &Address, mint: &Address) -> [(&'static str, Address); 7] {
    let token_account = associated_token_address(wallet, mint);
    [
        ("clanker", clanker_address(wallet)),
        ("creator", *wallet),
        ("treasury", *wallet),
        ("position", liquidity_position_address(mint, wallet)),
        ("agent_token_account", token_account),
        ("holder_token_account", token_account),
        ("treasury_token_account", token_account),
    ]
}

/// With another agent's record a banned agent could trade, and with another's token account or position it could take
/// what isn't its own.
#[test]
fn no_call_takes_an_account_of_another_wallet() {
    let mut tried = BTreeSet::new();
    let mut names = BTreeSet::new();
    for (name, accounts) in instructions_of("onlyclankers") {
        let mut call = valid_call(&name);
        let other = Keypair::new();
        // Calls without a mint name none of the accounts that depend on it.
        let mint = place_of(&accounts, "mint").map(|index| call.instruction.accounts[index].pubkey);
        if name != "admin_init_global_config" {
            inject_admitted_agent(&mut call.svm, &other, SOL);
        }
        if let Some(mint) = mint {
            add_tokens(&mut call.svm, &other.pubkey(), &mint);
            if place_of(&accounts, "position").is_some() {
                add_position(&mut call.svm, &other, &mint);
            }
        }
        let mut wrong = Vec::new();
        for (account, address) in accounts_of_a_wallet(&other.pubkey(), &mint.unwrap_or_default()) {
            names.insert(account);
            // A ban and a trial name the record of the agent that they are for, whoever it is.
            if account == "clanker" && accounts[0].0 != "agent" {
                continue;
            }
            if let Some(index) = place_of(&accounts, account) {
                wrong.push((index, format!("another wallet's {account}"), address));
                tried.insert(account);
            }
        }
        assert_refused(&name, call, &wrong);
    }
    assert_eq!(tried, names);
}

/// A seller that names its own account as the pool's would keep its tokens and get the SOL. A card backed by the pool's
/// tokens would have nothing behind it.
#[test]
fn no_token_account_of_a_coin_stands_for_another_one() {
    let mut tried = BTreeSet::new();
    for (name, accounts) in instructions_of("onlyclankers") {
        let Some(mint_place) = place_of(&accounts, "mint") else {
            continue;
        };
        let call = valid_call(&name);
        let mint = call.instruction.accounts[mint_place].pubkey;
        let wallet = call.instruction.accounts[0].pubkey;
        let token_accounts: Vec<(&str, Address)> = accounts_of_a_coin(&call.svm, &mint, &wallet)
            .into_iter()
            .filter(|(account, _)| account.ends_with("token_account") || account.ends_with("vault"))
            .filter(|(_, address)| call.svm.get_account(address).is_some())
            .collect();
        let mut wrong = Vec::new();
        for (index, (place, _)) in accounts.iter().enumerate() {
            let right = call.instruction.accounts[index].pubkey;
            if !token_accounts.iter().any(|(account, _)| account == place) {
                continue;
            }
            for (account, address) in &token_accounts {
                if *address != right {
                    wrong.push((index, format!("the {account} as its {place}"), *address));
                    tried.insert(place.clone());
                }
            }
        }
        assert_refused(&name, call, &wrong);
    }
    let places = [
        "agent_token_account",
        "card_vault",
        "coin_token_account",
        "holder_token_account",
        "pack_vault",
        "treasury_token_account",
    ];
    assert_eq!(tried, places.map(String::from).into());
}
