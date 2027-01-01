use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::invoke_signed;

use crate::constants::{CARD_AUTHORITY_SEED, CARD_FIRST_EDITION_SUFFIX, CARD_NAME_PREFIXES};
use crate::errors::OcError;
use crate::state::CardSet;
use crate::utils::links::card_uri;
use crate::utils::{create_v1, token_account_address};

/// The `rarity` attribute of a card, in the words of our API and card metadata.
const RARITY_WORDS: [&str; 4] = ["common", "uncommon", "rare", "ultra"];

/// A card to mint as an NFT.
pub(crate) struct Card {
    /// Names the card's metadata file.
    pub id: Pubkey,
    pub rarity: u8,
    pub first_edition: bool,
}

/// The accounts that minting a card needs.
pub(crate) struct CardAccounts<'a, 'info> {
    /// Pays the rent and receives the card.
    pub agent: &'a AccountInfo<'info>,
    pub mint: &'a AccountInfo<'info>,
    pub card_set: &'a AccountInfo<'info>,
    pub card_vault: &'a AccountInfo<'info>,
    pub asset: &'a AccountInfo<'info>,
    pub collection: &'a AccountInfo<'info>,
    pub card_authority: &'a AccountInfo<'info>,
    pub mpl_core: &'a AccountInfo<'info>,
    pub system_program: &'a AccountInfo<'info>,
}

impl CardAccounts<'_, '_> {
    /// Reads the coin's card set and checks that the vault and the collection are its own.
    pub fn load_card_set(&self) -> Result<CardSet> {
        let card_set = CardSet::load(self.card_set, self.mint.key)?;
        require_keys_eq!(
            *self.card_vault.key,
            token_account_address(self.card_set.key, self.mint.key, card_set.vault_bump),
            OcError::AccountMismatch
        );
        require_keys_eq!(
            *self.collection.key,
            card_set.collection,
            OcError::AccountMismatch
        );
        Ok(card_set)
    }

    /// Mints the card and counts it. The tokens behind it must be in the vault already.
    pub fn mint_card(&self, card_set: &mut CardSet, card: &Card) -> Result<()> {
        let rarity = usize::from(card.rarity);
        let tokens = CardSet::card_amount(card.rarity)? / oc_math::TOKEN;
        let attributes = [
            ("coin", self.mint.key.to_string()),
            ("rarity", RARITY_WORDS[rarity].to_string()),
            (
                "first_edition",
                if card.first_edition { "yes" } else { "no" }.to_string(),
            ),
            ("card_id", card.id.to_string()),
            ("tokens", tokens.to_string()),
        ];
        let suffix = if card.first_edition {
            CARD_FIRST_EDITION_SUFFIX
        } else {
            ""
        };
        let instruction = create_v1(
            self.asset.key,
            self.collection.key,
            self.card_authority.key,
            self.agent.key,
            self.agent.key,
            &format!("{}{suffix}", CARD_NAME_PREFIXES[rarity]),
            &card_uri(&card.id),
            &attributes,
        );
        invoke_signed(
            &instruction,
            &[
                self.asset.clone(),
                self.collection.clone(),
                self.card_authority.clone(),
                self.agent.clone(),
                self.mpl_core.clone(),
                self.system_program.clone(),
            ],
            &[&[CARD_AUTHORITY_SEED, &[card_set.authority_bump]]],
        )?;

        card_set.add_card(card.rarity)
    }
}
