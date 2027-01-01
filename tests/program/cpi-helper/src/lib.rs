//! Stands in for other people's programs in the tests: it calls the program at `accounts[0]` with the other accounts
//! and with its own instruction data. It passes signatures on, and signs for its own address, as a multisig's program
//! does.

use solana_account_info::AccountInfo;
use solana_cpi::invoke_signed;
use solana_instruction::{AccountMeta, Instruction};
use solana_program_entrypoint::entrypoint;
use solana_program_error::{ProgramError, ProgramResult};
use solana_pubkey::Pubkey;

entrypoint!(process_instruction);

fn process_instruction(
    program_id: &Pubkey,
    accounts: &[AccountInfo],
    data: &[u8],
) -> ProgramResult {
    let (called, rest) = accounts
        .split_first()
        .ok_or(ProgramError::NotEnoughAccountKeys)?;
    let (own_address, bump) = Pubkey::find_program_address(&[b"cpi-helper"], program_id);
    let account_metas = rest
        .iter()
        .map(|account| AccountMeta {
            pubkey: *account.key,
            is_signer: account.is_signer || *account.key == own_address,
            is_writable: account.is_writable,
        })
        .collect();
    let instruction = Instruction::new_with_bytes(*called.key, data, account_metas);
    invoke_signed(&instruction, accounts, &[&[b"cpi-helper", &[bump]]])
}
