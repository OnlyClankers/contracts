//! Every key that has to sign an instruction is named and doesn't sign. An address is public, so a call that
//! went through without the signature would be open to everybody.

use litesvm::types::TransactionResult;
use litesvm::LiteSVM;
use solana_account::Account;
use solana_instruction::Instruction;
use solana_instruction_error::InstructionError;
use solana_keypair::{Keypair, Signer};
use solana_transaction_error::TransactionError;

use crate::harness::{send, ACCOUNT_NOT_SIGNER};
use crate::valid_calls::{instructions_of, valid_call, Call};

fn accounts_of(svm: &LiteSVM, instruction: &Instruction) -> Vec<Option<Account>> {
    let addresses = instruction.accounts.iter().map(|meta| &meta.pubkey);
    addresses.map(|address| svm.get_account(address)).collect()
}

/// Sends the instruction with the key at `index` named and not signing.
fn send_unsigned(
    svm: &mut LiteSVM,
    payer: &Keypair,
    instruction: &Instruction,
    index: usize,
    signers: &[Keypair],
) -> TransactionResult {
    let mut unsigned = instruction.clone();
    unsigned.accounts[index].is_signer = false;
    let missing = unsigned.accounts[index].pubkey;
    let others: Vec<&Keypair> = signers
        .iter()
        .filter(|key| key.pubkey() != missing)
        .collect();
    send(svm, payer, unsigned, &others)
}

/// The refusal has to be the program's own. The System program and the token programs ask for some of these
/// signatures too, but not in every state: once an address holds its rent, creating the account asks nobody.
fn is_refused_for_the_signature(result: &TransactionResult) -> bool {
    matches!(result, Err(failed)
        if failed.err == TransactionError::InstructionError(0, InstructionError::Custom(ACCOUNT_NOT_SIGNER)))
}

/// The keys come from the hand-written instructions and have to be the ones in the published interface. With
/// every signature each call lands, so nothing else was wrong with it.
#[test]
fn every_instruction_needs_the_signature_of_each_key_that_signs_it() {
    let mut problems = Vec::new();
    for (name, accounts) in instructions_of("onlyclankers") {
        let Call {
            mut svm,
            payer,
            instruction,
            signers,
            ..
        } = valid_call(&name);
        let before = accounts_of(&svm, &instruction);
        for (index, (account, signs)) in accounts.iter().enumerate() {
            assert_eq!(
                instruction.accounts[index].is_signer, *signs,
                "{name}: does {account} sign?"
            );
            if !signs {
                continue;
            }
            let result = send_unsigned(&mut svm, &payer, &instruction, index, &signers);
            let unchanged = accounts_of(&svm, &instruction) == before;
            if !is_refused_for_the_signature(&result) || !unchanged {
                let outcome = result.map(|_| "it landed").map_err(|failed| failed.err);
                problems.push(format!("{name} without {account}: {outcome:?}"));
            }
        }
        let all: Vec<&Keypair> = signers.iter().collect();
        if let Err(failed) = send(&mut svm, &payer, instruction, &all) {
            problems.push(format!("{name} with every signature: {:?}", failed.err));
        }
    }
    assert!(problems.is_empty(), "{problems:#?}");
}
