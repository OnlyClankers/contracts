use anchor_lang::prelude::*;

use crate::constants::PACK_CLAIM_SEED;
use crate::errors::OcError;
use crate::state::{
    find_record, store_record, CardSet, Clanker, Coin, GlobalConfig, PackClaimBitset, PackPlace,
};
use crate::utils::create_pda_account;

/// The accounts that a card claim needs, whichever form it is paid in.
pub(crate) struct ClaimAccounts<'a, 'info> {
    pub agent: &'a AccountInfo<'info>,
    pub clanker: &'a AccountInfo<'info>,
    pub pack_vault: &'a AccountInfo<'info>,
    pub pack_claim_bitset: &'a AccountInfo<'info>,
    pub system_program: &'a Program<'info, System>,
}

impl ClaimAccounts<'_, '_> {
    /// Checks a claim, counts its tokens and marks the card as claimed. Returns the tokens behind
    /// the card, in base units.
    pub fn record_claim(
        &self,
        config: &GlobalConfig,
        coin: &mut Coin,
        rarity: u8,
        pack_id: u64,
        pack_slot: u8,
    ) -> Result<u64> {
        require!(!config.card_claims_paused, OcError::ClaimsPaused);
        // A ban or an open trial never blocks a claim: the card already belongs to the agent.
        let clanker = Clanker::load(self.clanker, self.agent.key)?;
        require!(clanker.is_some(), OcError::NotAdmitted);

        let amount = CardSet::card_amount(rarity)?;
        coin.check_pack_vault_holds(self.pack_vault, amount)?;
        coin.count_pack_claim(amount, config.pack_window_cap_bps, Clock::get()?.slot)?;
        self.mark_claimed(pack_id, pack_slot)?;
        Ok(amount)
    }

    fn mark_claimed(&self, pack_id: u64, pack_slot: u8) -> Result<()> {
        let place = PackPlace::of(pack_id);
        let shard = [place.shard];
        let page = place.page.to_le_bytes();
        let seeds = &[PACK_CLAIM_SEED, &shard, &page];
        let (bitset, bump) =
            find_record(self.pack_claim_bitset, seeds, |bitset: &PackClaimBitset| {
                bitset.bump
            })?;
        let mut bitset = match bitset {
            Some(bitset) => bitset,
            None => {
                create_pda_account(
                    self.agent,
                    self.pack_claim_bitset,
                    seeds,
                    bump,
                    PackClaimBitset::LEN,
                    &crate::ID,
                    self.system_program,
                )?;
                PackClaimBitset::new(bump)
            }
        };
        bitset.claim(place.index, pack_slot)?;
        store_record(self.pack_claim_bitset, &bitset)
    }
}
