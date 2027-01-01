use anchor_lang::prelude::*;

pub(crate) const METADATA_HOST: &str = "https://api.onlyclankers.co/m/";

/// Address of a coin's metadata file.
pub(crate) fn coin_uri(mint: &Pubkey) -> String {
    format!("{METADATA_HOST}{mint}.json")
}

/// Address of a card collection's metadata file.
pub(crate) fn collection_uri(mint: &Pubkey) -> String {
    format!("{METADATA_HOST}cards-{mint}.json")
}

/// Address of a card's metadata file.
pub(crate) fn card_uri(card_id: &Pubkey) -> String {
    format!("{METADATA_HOST}card-{card_id}.json")
}
