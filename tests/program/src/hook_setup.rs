//! The transfer hook, and transfers with it. The instructions are encoded by hand, so that the tests don't share an
//! encoder with the programs under test.

use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::{Keypair, Signer};
use spl_token_2022_interface::extension::{BaseStateWithExtensions, StateWithExtensions};
use spl_token_2022_interface::state::Mint;

use crate::harness;
use crate::ix::{open_token_account, token_transfer_checked};
use crate::setup::{associated_token_address, token_2022_program_id, TOKEN_DECIMALS};

/// The transfer hook interface fixes this one.
pub const EXECUTE_DISCRIMINATOR: [u8; 8] = [105, 37, 101, 197, 75, 251, 102, 26];

pub fn oc_hook_program_id() -> Address {
    oc_math::OC_HOOK_ID.parse().expect("valid program id")
}

/// Where the tests put `cpi-helper`. Any address would do.
pub fn cpi_helper_program_id() -> Address {
    "7uDGGvhiX6BDQvn5wxWWGVWZgaBBVLnxw4WJGNA26vz"
        .parse()
        .expect("valid program id")
}

/// `InitializeAccount3` (18).
pub fn initialize_account3(account: &Address, mint: &Address, owner: &Address) -> Instruction {
    let mut data = vec![18u8];
    data.extend_from_slice(&owner.to_bytes());
    Instruction::new_with_bytes(
        token_2022_program_id(),
        &data,
        vec![
            AccountMeta::new(*account, false),
            AccountMeta::new_readonly(*mint, false),
        ],
    )
}

pub fn deploy_oc_hook(svm: &mut LiteSVM) {
    svm.add_program(oc_hook_program_id(), &harness::read_program("oc_hook.so"))
        .expect("add oc_hook");
}

pub fn deploy_cpi_helper(svm: &mut LiteSVM) {
    svm.add_program(
        cpi_helper_program_id(),
        &harness::read_program("cpi_helper.so"),
    )
    .expect("add cpi helper");
}

/// Opens the owner's associated token account and returns its address.
pub fn create_wallet_token_account(
    svm: &mut LiteSVM,
    payer: &Keypair,
    owner: &Address,
    mint: &Address,
) -> Address {
    let account = associated_token_address(owner, mint);
    harness::send(
        svm,
        payer,
        open_token_account(&payer.pubkey(), &account, owner, mint),
        &[],
    )
    .expect("open the token account");
    account
}

/// A `transfer_checked` with the hook program appended, which Token-2022 needs on a hooked mint.
pub fn hooked_transfer_checked(
    source: &Address,
    mint: &Address,
    destination: &Address,
    authority: &Address,
    amount: u64,
) -> Instruction {
    let mut instruction =
        token_transfer_checked(source, mint, destination, authority, amount, TOKEN_DECIMALS);
    instruction
        .accounts
        .push(AccountMeta::new_readonly(oc_hook_program_id(), false));
    instruction
}

/// `Approve` (4).
pub fn approve(source: &Address, delegate: &Address, owner: &Address, amount: u64) -> Instruction {
    let mut data = vec![4u8];
    data.extend_from_slice(&amount.to_le_bytes());
    Instruction::new_with_bytes(
        token_2022_program_id(),
        &data,
        vec![
            AccountMeta::new(*source, false),
            AccountMeta::new_readonly(*delegate, false),
            AccountMeta::new_readonly(*owner, true),
        ],
    )
}

/// The address with which `cpi-helper` signs. It stands for the wallet of another program, a multisig for example: no
/// key exists for it.
pub fn helper_address() -> Address {
    Address::find_program_address(&[b"cpi-helper"], &cpi_helper_program_id()).0
}

/// `inner`, called by `cpi-helper`, which signs it with its own address. Put around itself, it is called two programs
/// deep.
pub fn through_helper(inner: &Instruction) -> Instruction {
    let mut accounts = vec![AccountMeta::new_readonly(inner.program_id, false)];
    for meta in &inner.accounts {
        accounts.push(AccountMeta {
            is_signer: meta.is_signer && meta.pubkey != helper_address(),
            ..meta.clone()
        });
    }
    Instruction::new_with_bytes(cpi_helper_program_id(), &inner.data, accounts)
}

/// The hook's `execute`, called directly and not by Token-2022.
pub fn hook_execute(
    source: &Address,
    mint: &Address,
    destination: &Address,
    owner: &Address,
    amount: u64,
) -> Instruction {
    let mut data = EXECUTE_DISCRIMINATOR.to_vec();
    data.extend_from_slice(&amount.to_le_bytes());
    Instruction::new_with_bytes(
        oc_hook_program_id(),
        &data,
        vec![
            AccountMeta::new_readonly(*source, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new_readonly(*destination, false),
            AccountMeta::new_readonly(*owner, false),
        ],
    )
}

/// The hook's authority and program in a mint, both `None` after graduation.
pub fn read_transfer_hook(svm: &LiteSVM, mint: &Address) -> (Option<Address>, Option<Address>) {
    use spl_token_2022_interface::extension::transfer_hook::TransferHook;
    let account = svm.get_account(mint).expect("mint account");
    let state = StateWithExtensions::<Mint>::unpack(&account.data).expect("unpack mint extensions");
    let hook = state
        .get_extension::<TransferHook>()
        .expect("transfer hook extension");
    // The extension stores "none" as 32 zero bytes.
    let authority_bytes = hook.authority.0.to_bytes();
    let program_bytes = hook.program_id.0.to_bytes();
    let authority =
        (authority_bytes != [0u8; 32]).then(|| Address::new_from_array(authority_bytes));
    let program = (program_bytes != [0u8; 32]).then(|| Address::new_from_array(program_bytes));
    (authority, program)
}
