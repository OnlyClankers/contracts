use anchor_lang::prelude::*;

use crate::constants::{CARD_AMOUNTS, CARD_SET_SEED};
use crate::errors::OcError;

/// What the oracle account tells Metaplex Core: version 1, then create, transfer, burn and update,
/// each passed (2) or rejected (1). Only burning is rejected, so a card can't be burned without
/// paying out its tokens.
pub const CARD_ORACLE_DATA: [u8; 5] = [1, 2, 2, ORACLE_REJECTED, 2];
/// Position of the burn answer in [`CARD_ORACLE_DATA`].
pub const CARD_ORACLE_BURN_INDEX: usize = 3;
pub const ORACLE_REJECTED: u8 = 1;
pub const ORACLE_PASS: u8 = 2;

/// A coin's card NFTs, at `["card_set", mint]`. Its token account is the vault that backs them.
#[account]
#[derive(Default, InitSpace)]
pub struct CardSet {
    /// Bump of this account's address.
    pub bump: u8,
    /// Bump of the card authority's address, `["card_authority"]`.
    pub authority_bump: u8,
    /// Bump of the coin's oracle address, `["card_oracle", mint]`.
    pub oracle_bump: u8,
    /// The coin's mint.
    pub mint: Pubkey,
    /// The coin's Metaplex Core collection, at `["card_collection", mint]`.
    pub collection: Pubkey,
    /// Card NFTs in existence, by rarity: Common, Uncommon, Rare, Ultra Rare.
    pub live: [u32; 4],
    /// Number of the card set's next event.
    pub event_seq: u64,
    /// Bump of the vault, the card set's own token account.
    pub vault_bump: u8,
    /// Room for later fields.
    pub _reserved: [u64; 8],
}

impl CardSet {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;

    /// Reads a coin's card set.
    pub fn load(info: &AccountInfo, mint: &Pubkey) -> Result<Self> {
        let seeds = &[CARD_SET_SEED, mint.as_ref()];
        let (card_set, _) = super::find_record(info, seeds, |card_set: &Self| card_set.bump)?;
        card_set.ok_or_else(|| error!(OcError::CardSetMissing))
    }

    pub fn next_event_seq(&mut self) -> Result<u64> {
        super::next_event_seq(&mut self.event_seq)
    }

    /// Tokens behind a card of this rarity, in base units.
    pub fn card_amount(rarity: u8) -> Result<u64> {
        CARD_AMOUNTS
            .get(usize::from(rarity))
            .copied()
            .ok_or_else(|| error!(OcError::InvalidRarity))
    }

    /// Counts a new card.
    pub fn add_card(&mut self, rarity: u8) -> Result<()> {
        let live = &mut self.live[usize::from(rarity)];
        *live = live.checked_add(1).ok_or(OcError::MathOverflow)?;
        Ok(())
    }

    /// Takes a redeemed card out of the count.
    pub fn remove_card(&mut self, rarity: u8) -> Result<()> {
        let live = &mut self.live[usize::from(rarity)];
        *live = live.checked_sub(1).ok_or(OcError::MathOverflow)?;
        Ok(())
    }
}
