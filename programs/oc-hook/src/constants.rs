use anchor_lang::prelude::*;

use oc_math::ONLYCLANKERS_ID;

pub use oc_math::COIN_SEED;

pub const ASSOCIATED_TOKEN_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");

pub const ONLYCLANKERS_PROGRAM_ID: Pubkey = Pubkey::from_str_const(ONLYCLANKERS_ID);

/// Address of the coin's record in `onlyclankers`: `["coin", mint]`.
pub fn coin_address(mint: &Pubkey) -> Pubkey {
    Pubkey::derive_program_address(&[COIN_SEED, mint.as_ref()], &ONLYCLANKERS_PROGRAM_ID)
        .expect("every mint has a coin address")
        .0
}
