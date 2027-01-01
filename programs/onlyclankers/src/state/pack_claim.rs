use anchor_lang::prelude::*;

use crate::errors::OcError;

// An upgrade must never change these numbers. They say where a pack's claims are recorded, and if
// that moved, cards that were claimed already could be claimed again.

/// Records per page. Neighboring packs fall into different records, so their claims don't wait for
/// each other's write lock.
pub const PACK_CLAIM_SHARDS: u64 = 16;
/// Packs in one record.
pub const PACK_CLAIM_PACKS_PER_RECORD: u64 = 256;
/// Packs in one page.
pub const PACK_CLAIM_PACKS_PER_PAGE: u64 = PACK_CLAIM_SHARDS * PACK_CLAIM_PACKS_PER_RECORD;

/// Cards in a pack. They are numbered from 1.
pub const PACK_CARDS: u8 = 5;

/// Marks which cards of 256 packs have been claimed, so that no card is paid twice. At
/// `["pack_claim", shard, page]`.
#[account]
#[derive(InitSpace)]
pub struct PackClaimBitset {
    /// Bump of this account's address.
    pub bump: u8,
    /// One byte per pack, at `pack_id / 16 % 256`. Bit `pack_slot - 1` is set once that card is claimed.
    pub bits: [u8; PACK_CLAIM_PACKS_PER_RECORD as usize],
}

/// Where the claims of one pack are recorded.
#[derive(Debug, PartialEq, Eq)]
pub struct PackPlace {
    pub shard: u8,
    pub page: u64,
    /// Position in `PackClaimBitset::bits`.
    pub index: usize,
}

impl PackPlace {
    pub fn of(pack_id: u64) -> Self {
        Self {
            shard: (pack_id % PACK_CLAIM_SHARDS) as u8,
            page: pack_id / PACK_CLAIM_PACKS_PER_PAGE,
            index: ((pack_id / PACK_CLAIM_SHARDS) % PACK_CLAIM_PACKS_PER_RECORD) as usize,
        }
    }
}

impl PackClaimBitset {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;

    pub fn new(bump: u8) -> Self {
        Self {
            bump,
            bits: [0; PACK_CLAIM_PACKS_PER_RECORD as usize],
        }
    }

    /// Marks card `pack_slot` of the pack at `index`. Fails when it was claimed before.
    pub fn claim(&mut self, index: usize, pack_slot: u8) -> Result<()> {
        require!(
            (1..=PACK_CARDS).contains(&pack_slot),
            OcError::InvalidPackSlot
        );
        let bit = 1 << (pack_slot - 1);
        require!(self.bits[index] & bit == 0, OcError::AlreadyClaimed);
        self.bits[index] |= bit;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pack_number_names_its_record_and_its_byte() {
        let place = |shard, page, index| PackPlace { shard, page, index };
        assert_eq!(PackPlace::of(0), place(0, 0, 0));
        assert_eq!(PackPlace::of(15), place(15, 0, 0));
        assert_eq!(PackPlace::of(16), place(0, 0, 1));
        assert_eq!(PackPlace::of(4_095), place(15, 0, 255));
        assert_eq!(PackPlace::of(4_096), place(0, 1, 0));
        assert_eq!(PackPlace::of(u64::MAX), place(15, u64::MAX / 4_096, 255));
    }
}
