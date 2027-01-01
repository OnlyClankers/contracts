use anchor_lang::prelude::*;

use crate::constants::PACK_VAULT_SEED;

pub const OC_HOOK_PROGRAM_ID: Pubkey = Pubkey::from_str_const(oc_math::OC_HOOK_ID);

/// Address and bump of a wallet's token account for a coin.
pub fn find_token_account(wallet: &Pubkey, mint: &Pubkey) -> (Pubkey, u8) {
    Pubkey::derive_program_address(
        &[
            wallet.as_ref(),
            anchor_spl::token_2022::ID.as_ref(),
            mint.as_ref(),
        ],
        &anchor_spl::associated_token::ID,
    )
    .expect("every wallet has a token account address")
}

/// Same address as [`find_token_account`], from its bump. That costs less than searching for it.
pub fn token_account_address(wallet: &Pubkey, mint: &Pubkey, bump: u8) -> Pubkey {
    Pubkey::derive_address(
        &[
            wallet.as_ref(),
            anchor_spl::token_2022::ID.as_ref(),
            mint.as_ref(),
        ],
        Some(bump),
        &anchor_spl::associated_token::ID,
    )
}

/// Address of a coin's pack vault.
pub fn pack_vault_address(mint: &Pubkey, bump: u8) -> Pubkey {
    Pubkey::derive_address(&[PACK_VAULT_SEED, mint.as_ref()], Some(bump), &crate::ID)
}
