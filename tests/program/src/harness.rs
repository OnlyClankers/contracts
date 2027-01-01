//! Starts a local chain (LiteSVM) that has both programs on it, and sends transactions to it.
//!
//! The tests run the built programs, so build these first, in the root folder, each by itself:
//!
//! ```text
//! cargo build-sbf --arch v3 --manifest-path programs/onlyclankers/Cargo.toml
//! cargo build-sbf --arch v3 --manifest-path programs/oc-hook/Cargo.toml
//! cargo build-sbf --arch v3 --manifest-path tests/program/cpi-helper/Cargo.toml
//! ```
//!
//! Then `cargo test` in `tests/program` runs everything. The programs are read from `target/deploy`, or from
//! the folder that `OC_PROGRAM_DEPLOY_DIR` names.

use litesvm::types::{FailedTransactionMetadata, TransactionResult};
use litesvm::LiteSVM;
use solana_address::Address;
use solana_compute_budget::compute_budget::ComputeBudget;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};
use solana_message::Message;
use solana_sdk_ids::bpf_loader_upgradeable;
use solana_transaction::Transaction;
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, PoisonError};

/// The id of Metaplex Core.
pub fn mpl_core_id() -> Address {
    "CoREENxT6tW1HoK8ypY1SxRMZTcVPm7R94rH4PZNhX7d"
        .parse()
        .expect("valid mpl-core id")
}

/// The Metaplex Core program as it is on mainnet since slot 455,005,931.
const MPL_CORE: &[u8] = include_bytes!("../fixtures/mpl_core.so");

pub fn program_id() -> Address {
    oc_math::ONLYCLANKERS_ID.parse().expect("valid program id")
}

/// Where the loader keeps the program's code and its upgrade authority.
pub fn programdata_address() -> Address {
    let (address, _) =
        Address::find_program_address(&[program_id().as_ref()], &bpf_loader_upgradeable::id());
    address
}

pub struct TestEnv {
    pub svm: LiteSVM,
    /// Only this key can set up the program with `admin_init_global_config`.
    pub upgrade_authority: Keypair,
    pub admin: Keypair,
    /// Pays for transactions that are nobody's in particular.
    pub payer: Keypair,
}

/// The program's own account in the loader's format: it only names the account with the code.
fn encode_program_state(programdata_address: &Address) -> Vec<u8> {
    let mut data = Vec::with_capacity(4 + 32);
    data.extend_from_slice(&2u32.to_le_bytes()); // UpgradeableLoaderState::Program
    data.extend_from_slice(programdata_address.as_ref());
    data
}

/// What stands before the code in the account that holds it.
pub fn encode_programdata_state(upgrade_authority: &Address) -> Vec<u8> {
    let mut data = Vec::with_capacity(45);
    data.extend_from_slice(&3u32.to_le_bytes()); // UpgradeableLoaderState::ProgramData
    data.extend_from_slice(&0u64.to_le_bytes()); // slot
    data.push(1); // Some(upgrade_authority_address)
    data.extend_from_slice(upgrade_authority.as_ref());
    data
}

/// Reads a built program, one time for all tests of a run.
pub fn read_program(file: &str) -> Vec<u8> {
    static PROGRAMS: OnceLock<Mutex<HashMap<String, Vec<u8>>>> = OnceLock::new();
    let programs = PROGRAMS.get_or_init(Mutex::default);
    // If a file is missing, the first test panics while it holds the lock. The next one should name the missing file too,
    // and not complain about the lock.
    let mut programs = programs.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(bytes) = programs.get(file) {
        return bytes.clone();
    }
    let folders = deploy_folders();
    let bytes = folders
        .iter()
        .find_map(|folder| std::fs::read(format!("{folder}/{file}")).ok())
        .unwrap_or_else(|| {
            let package = match file {
                "onlyclankers.so" => "programs/onlyclankers",
                "oc_hook.so" => "programs/oc-hook",
                _ => "tests/program/cpi-helper",
            };
            panic!(
                "no {file} in {folders:?}. Build it first, in the root folder of the repository:\n\
                 cargo build-sbf --arch v3 --manifest-path {package}/Cargo.toml"
            )
        });
    programs.insert(file.to_string(), bytes.clone());
    bytes
}

/// Where the built programs can be. If `OC_PROGRAM_DEPLOY_DIR` is set, only there: a program that is missing in
/// that folder must not be replaced by an older one from somewhere else.
fn deploy_folders() -> Vec<String> {
    if let Ok(folder) = std::env::var("OC_PROGRAM_DEPLOY_DIR") {
        return vec![folder];
    }
    let here = env!("CARGO_MANIFEST_DIR");
    let mut folders = vec![
        format!("{here}/../../target/deploy"),
        format!("{here}/cpi-helper/target/deploy"),
    ];
    if let Ok(target) = std::env::var("CARGO_TARGET_DIR") {
        folders.insert(0, format!("{target}/deploy"));
    }
    folders
}

/// Deploys the main program so that it can be upgraded, as on mainnet: `admin_init_global_config` checks the
/// upgrade authority.
fn deploy_program(svm: &mut LiteSVM, upgrade_authority: &Address) {
    let so = read_program("onlyclankers.so");
    let programdata = programdata_address();

    let mut programdata_data = encode_programdata_state(upgrade_authority);
    programdata_data.extend_from_slice(&so);
    let programdata_account = solana_account::Account {
        lamports: svm.minimum_balance_for_rent_exemption(programdata_data.len()),
        data: programdata_data,
        owner: bpf_loader_upgradeable::id(),
        executable: false,
        rent_epoch: 0,
    };
    svm.set_account(programdata, programdata_account)
        .expect("set programdata account");

    let program_data = encode_program_state(&programdata);
    let program_account = solana_account::Account {
        lamports: svm.minimum_balance_for_rent_exemption(program_data.len()),
        data: program_data,
        owner: bpf_loader_upgradeable::id(),
        executable: true,
        rent_epoch: 0,
    };
    svm.set_account(program_id(), program_account)
        .expect("set program account");
}

thread_local! {
    static RENT_AT_SETUP: Cell<Option<u64>> = const { Cell::new(None) };
}

/// Every chain that `run` sets up starts with this rent, in lamports a byte, and not with LiteSVM's.
pub fn with_rent_at_setup<T>(lamports_per_byte: u64, run: impl FnOnce() -> T) -> T {
    // Also after a panic, because the next test can run on the same thread.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            RENT_AT_SETUP.set(None);
        }
    }
    let _reset = Reset;
    RENT_AT_SETUP.set(Some(lamports_per_byte));
    run()
}

/// Changes the chain's rent. Accounts that exist already keep their lamports.
pub fn set_rent(svm: &mut LiteSVM, lamports_per_byte: u64) {
    let id = solana_sdk_ids::sysvar::rent::id();
    let mut sysvar = svm.get_account(&id).expect("the Rent sysvar");
    sysvar.data[..8].copy_from_slice(&lamports_per_byte.to_le_bytes());
    svm.set_account(id, sysvar).expect("set the Rent sysvar");
}

pub fn setup() -> TestEnv {
    let mut svm = LiteSVM::new().with_compute_budget(ComputeBudget {
        // The most that a transaction on mainnet can ask for. The compute tests measure what is used.
        compute_unit_limit: 1_400_000,
        ..ComputeBudget::new_with_defaults(false)
    });
    if let Some(rent) = RENT_AT_SETUP.get() {
        set_rent(&mut svm, rent);
    }
    // No network fee, so that the tests see only the lamports the program moves.
    svm.set_fee_structure(solana_fee_structure::FeeStructure {
        lamports_per_signature: 0,
        ..solana_fee_structure::FeeStructure::default()
    });
    // Slots that are 0 mean something in some records, so no test runs near slot 0.
    advance_slots(&mut svm, 1_000);
    let upgrade_authority = Keypair::new();
    let admin = Keypair::new();
    let payer = Keypair::new();

    deploy_program(&mut svm, &upgrade_authority.pubkey());

    crate::hook_setup::deploy_oc_hook(&mut svm);

    svm.add_program(mpl_core_id(), MPL_CORE)
        .expect("add mpl_core");

    let funded = [payer.pubkey(), upgrade_authority.pubkey(), admin.pubkey()];
    for address in &funded {
        svm.airdrop(address, 100_000_000_000).unwrap();
    }

    TestEnv {
        svm,
        upgrade_authority,
        admin,
        payer,
    }
}

/// Sends one instruction as a transaction signed by `payer` and `extra_signers`. The SVM and the payer are
/// separate arguments, so that a test can lend both out of one `TestEnv`.
pub fn send(
    svm: &mut LiteSVM,
    payer: &Keypair,
    instruction: Instruction,
    extra_signers: &[&Keypair],
) -> TransactionResult {
    send_all(svm, payer, &[instruction], extra_signers)
}

/// Sends several instructions in one transaction.
pub fn send_all(
    svm: &mut LiteSVM,
    payer: &Keypair,
    instructions: &[Instruction],
    extra_signers: &[&Keypair],
) -> TransactionResult {
    let mut signers: Vec<&Keypair> = vec![payer];
    signers.extend_from_slice(extra_signers);
    // Each transaction gets its own blockhash: LiteSVM doesn't move it by itself, and the same
    // instruction sent twice would be the same transaction.
    svm.expire_blockhash();
    let message = Message::new(instructions, Some(&payer.pubkey()));
    let transaction = Transaction::new(&signers, message, svm.latest_blockhash());
    svm.send_transaction(transaction)
}

/// Sends one of the admin's instructions. `write` gets the number that the instruction has to name.
pub fn send_admin(
    svm: &mut LiteSVM,
    payer: &Keypair,
    write: impl FnOnce(u64) -> Instruction,
    extra_signers: &[&Keypair],
) -> TransactionResult {
    let instruction = write(crate::setup::read_global_config(svm).settings_seq);
    send(svm, payer, instruction, extra_signers)
}

/// The address of the settings: `["global_config"]`.
pub fn global_config_address() -> Address {
    let (address, _) = Address::find_program_address(&[b"global_config"], &program_id());
    address
}

/// The address with which the program signs its events, by Anchor's rule: `["__event_authority"]`.
pub fn event_authority_address() -> Address {
    let (address, _) = Address::find_program_address(&[b"__event_authority"], &program_id());
    address
}

/// Moves the chain `slots` forward.
pub fn advance_slots(svm: &mut LiteSVM, slots: u64) {
    let mut clock = svm.get_sysvar::<solana_clock::Clock>();
    clock.slot += slots;
    svm.set_sysvar::<solana_clock::Clock>(&clock);
}

pub fn current_slot(svm: &LiteSVM) -> u64 {
    svm.get_sysvar::<solana_clock::Clock>().slot
}

/// Asserts the transaction failed with `InstructionError(_, Custom(code))` and returns its metadata.
#[track_caller]
pub fn expect_custom_error(result: TransactionResult, code: u32) -> FailedTransactionMetadata {
    use solana_instruction_error::InstructionError;
    use solana_transaction_error::TransactionError;

    let failed = result.expect_err("transaction should have failed");
    match failed.err {
        TransactionError::InstructionError(_, InstructionError::Custom(actual)) => {
            assert_eq!(
                actual, code,
                "unexpected custom error code, logs: {:?}",
                failed.meta.logs
            );
        }
        other => panic!(
            "expected Custom({code}), got {other:?}, logs: {:?}",
            failed.meta.logs
        ),
    }
    failed
}

/// The System program's `AccountAlreadyInUse`.
pub const ACCOUNT_ALREADY_IN_USE: u32 = 0;

// Anchor's own errors, by their names in `anchor_lang::error::ErrorCode`.
/// The account isn't at the address that its seeds give.
pub const CONSTRAINT_SEEDS: u32 = 2006;
/// The account isn't the one address that is allowed.
pub const CONSTRAINT_ADDRESS: u32 = 2012;
/// The key is named and didn't sign.
pub const ACCOUNT_NOT_SIGNER: u32 = 3010;

/// The names and numbers of one program's errors.
type Errors = Vec<(String, u32)>;

/// Reads a program's errors from its IDL, as an app does.
fn read_errors(program: &str) -> Errors {
    let path = format!("{}/../../idl/{program}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let idl: serde_json::Value = serde_json::from_str(&text).expect("valid IDL JSON");
    let errors = idl["errors"].as_array().expect("the IDL's error list");
    errors
        .iter()
        .map(|error| {
            let name = error["name"].as_str().expect("an error's name");
            let number = error["code"].as_u64().expect("an error's number");
            (name.to_string(), number as u32)
        })
        .collect()
}

fn program_errors() -> &'static Errors {
    static ERRORS: OnceLock<Errors> = OnceLock::new();
    ERRORS.get_or_init(|| read_errors("onlyclankers"))
}

fn hook_errors() -> &'static Errors {
    static ERRORS: OnceLock<Errors> = OnceLock::new();
    ERRORS.get_or_init(|| read_errors("oc_hook"))
}

fn number_of(errors: &Errors, name: &str) -> u32 {
    errors
        .iter()
        .find(|(known, _)| known == name)
        .unwrap_or_else(|| panic!("the IDL has no error {name}"))
        .1
}

/// The number of the program's error `name`.
pub fn error_number(name: &str) -> u32 {
    number_of(program_errors(), name)
}

/// Asserts that the transaction failed with the program's error `name`.
#[track_caller]
pub fn expect_error_named(result: TransactionResult, name: &str) -> FailedTransactionMetadata {
    expect_custom_error(result, error_number(name))
}

/// Asserts that the transaction failed with the transfer hook's error `name`.
#[track_caller]
pub fn expect_hook_error_named(result: TransactionResult, name: &str) -> FailedTransactionMetadata {
    expect_custom_error(result, number_of(hook_errors(), name))
}

/// The name of the error that ended a transaction, or its number if it isn't an error of the two programs. No number
/// belongs to both: the main program counts from 6000 and the hook from 7000.
pub fn failure_name(failure: &FailedTransactionMetadata) -> String {
    use solana_instruction_error::InstructionError;
    use solana_transaction_error::TransactionError;

    let TransactionError::InstructionError(_, InstructionError::Custom(number)) = &failure.err
    else {
        return format!("other: {:?}", failure.err);
    };
    let mut errors = program_errors().iter().chain(hook_errors());
    match errors.find(|(_, known)| known == number) {
        Some((name, _)) => name.clone(),
        None => format!("code {number}"),
    }
}
