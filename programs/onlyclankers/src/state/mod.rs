pub mod card;
pub mod clanker;
pub mod coin;
pub mod config;
pub mod crew;
pub mod liquidity;
pub mod pack_claim;

pub use card::*;
pub use clanker::*;
pub use coin::*;
pub use config::*;
pub use crew::*;
pub use liquidity::*;
pub use pack_claim::*;

use anchor_lang::prelude::*;

use crate::errors::OcError;

/// Returns the number to use for an event and raises the counter.
fn next_event_seq(counter: &mut u64) -> Result<u64> {
    let seq = *counter;
    *counter = seq.checked_add(1).ok_or(OcError::MathOverflow)?;
    Ok(seq)
}

/// Reads a record that Anchor didn't load, and checks its address. Returns the address's bump too,
/// and `None` when the record doesn't exist.
///
/// A record keeps its bump, which saves searching for it.
pub(crate) fn find_record<T: AccountDeserialize, const N: usize>(
    info: &AccountInfo,
    seeds: &[&[u8]; N],
    bump_of: impl Fn(&T) -> u8,
) -> Result<(Option<T>, u8)> {
    if info.data_is_empty() {
        let (address, bump) = Pubkey::find_program_address(seeds, &crate::ID);
        require_keys_eq!(*info.key, address, OcError::AccountMismatch);
        return Ok((None, bump));
    }
    require_keys_eq!(*info.owner, crate::ID, OcError::AccountMismatch);
    let record = T::try_deserialize(&mut &info.try_borrow_data()?[..])
        .map_err(|_| OcError::AccountMismatch)?;
    let bump = bump_of(&record);
    require_keys_eq!(
        *info.key,
        Pubkey::derive_address(seeds, Some(bump), &crate::ID),
        OcError::AccountMismatch
    );
    Ok((Some(record), bump))
}

/// Writes a record that Anchor didn't load and so doesn't write back itself.
pub(crate) fn store_record<T: AccountSerialize>(info: &AccountInfo, record: &T) -> Result<()> {
    let mut data = info.try_borrow_mut_data()?;
    let mut writer: &mut [u8] = &mut data;
    record.try_serialize(&mut writer)
}
