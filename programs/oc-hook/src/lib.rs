//! Token-2022 transfer hook of OnlyClankers coins.
//!
//! While a coin is on its curve, its tokens move only to or from the coin's own token account,
//! so every trade goes through the curve. Graduation removes this program from the mint, and from
//! then on the tokens move like any others. The mint keeps an empty transfer hook extension, because
//! Token-2022 can't take one away.

use anchor_lang::prelude::*;

pub(crate) mod constants;
pub mod errors;
pub mod instructions;

pub use errors::*;
pub use instructions::*;

use spl_discriminator::SplDiscriminate;

declare_id!("jF3R6CepVdVZUEgyDBCV45QKJUbvZLF8gFXibhwYvkA");

/// Tells explorers where to report a vulnerability, in the format of
/// <https://github.com/neodyme-labs/solana-security-txt>.
#[cfg(not(feature = "no-entrypoint"))]
#[no_mangle]
pub static security_txt: &str = concat!(
    "=======BEGIN SECURITY.TXT V1=======\0",
    "name\0OnlyClankers transfer hook\0",
    "project_url\0https://onlyclankers.co\0",
    "contacts\0email:security@onlyclankers.co\0",
    "policy\0https://github.com/OnlyClankers/contracts/blob/main/SECURITY.md\0",
    "preferred_languages\0en\0",
    "source_code\0https://github.com/OnlyClankers/contracts\0",
    "=======END SECURITY.TXT V1=======\0"
);

#[program]
pub mod oc_hook {
    use super::*;

    /// Called by Token-2022 on every transfer of a coin that is still on its curve. Refuses the
    /// transfer unless its source or destination is the coin's own token account.
    ///
    /// It needs no other accounts, so a coin has no `extra-account-metas` list, which is optional in
    /// the transfer hook interface.
    #[instruction(
        discriminator = spl_transfer_hook_interface::instruction::ExecuteInstruction::SPL_DISCRIMINATOR_SLICE
    )]
    pub fn execute(ctx: Context<Execute>, amount: u64) -> Result<()> {
        instructions::execute::handle_execute(ctx, amount)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_program_id_is_the_one_oc_math_names() {
        assert_eq!(ID, Pubkey::from_str_const(oc_math::OC_HOOK_ID));
    }
}
