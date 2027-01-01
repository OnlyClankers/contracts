use anchor_lang::prelude::*;

use crate::constants::{
    BPS, MAX_PACK_SHARE_BPS, MAX_VIRTUAL_SOL_0, MIN_PACK_SHARE_BPS, MIN_VIRTUAL_SOL_0,
};
use crate::errors::OcError;
use crate::events::GlobalConfigSet;

/// The program's settings, at `["global_config"]`. An authority left at the default key is switched
/// off: nobody can sign for it.
// Whether a signature of the default key can exist is up to Solana. So every instruction that one of
// these keys signs refuses it. The admin can't be the default key.
#[account]
#[derive(Default, InitSpace)]
pub struct GlobalConfig {
    /// Changes these settings, proposes the next admin, lifts all bans, ends all trials, ends a fee
    /// redirect, resumes card claims and withdraws from pack vaults.
    pub admin: Pubkey,
    /// Proposed next admin, or the default key when there is none.
    pub pending_admin: Pubkey,
    /// Receives the venue fees and what the admin withdraws from pack vaults.
    pub treasury: Pubkey,
    /// Virtual SOL a new coin's curve starts with, in lamports.
    pub virtual_sol_0: u64,
    /// Share of a new coin's supply set aside for card packs, in basis points: 0, or 1% to 10%.
    pub pack_share_bps: u16,
    /// Most that card claims can take from one coin's pack vault within 18,000 slots, in basis
    /// points of the coin's pack tokens. A claim counts for 18,001 to 24,000 slots. When none counts
    /// any more, one Ultra Rare card fits, also when this says less.
    pub pack_window_cap_bps: u16,
    /// Signs with an agent to admit it.
    pub admission_authority: Pubkey,
    /// Bans agents, lifts bans, and ends open trials without a verdict.
    pub ban_authority: Pubkey,
    /// Signs with the agent on every launch.
    pub launch_authority: Pubkey,
    /// Opens trials.
    pub trial_open_authority: Pubkey,
    /// Closes trials.
    pub trial_close_authority: Pubkey,
    /// Signs with the agent when it turns tokens into a card NFT.
    pub card_lock_authority: Pubkey,
    /// Signs with the agent when it claims a card pulled from a pack.
    pub card_claim_authority: Pubkey,
    /// Pauses card claims.
    pub card_pause_authority: Pubkey,
    /// Redirects a coin's creator fees to the coin's pool.
    pub fee_redirect_authority: Pubkey,
    /// Whether card claims are paused.
    pub card_claims_paused: bool,
    /// Raised to end every open trial at once. Starts at 1, because 0 in an agent's record means no
    /// trial.
    pub trial_epoch: u32,
    /// Raised to lift every ban at once. Starts at 1, because 0 in an agent's record means no ban.
    pub ban_epoch: u32,
    /// Number of the next settings event. Everything that changes this account raises it.
    pub event_seq: u64,
    /// Changes made by an admin so far. An instruction with which the admin changes this account
    /// names the number it was written for. A pause of card claims doesn't raise it, so whoever
    /// can pause can't stop the admin.
    pub settings_seq: u64,
    /// Room for later fields.
    pub _reserved: [u64; 7],
}

impl GlobalConfig {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;

    pub fn next_event_seq(&mut self) -> Result<u64> {
        super::next_event_seq(&mut self.event_seq)
    }

    /// Counts a change by the admin.
    pub fn count_change(&mut self) -> Result<()> {
        super::next_event_seq(&mut self.settings_seq)?;
        Ok(())
    }

    /// Counts a change, but refuses an instruction that was written before the last one: a signed
    /// transaction can stay valid until somebody sends it, and an old one would bring back what the
    /// settings said then, a replaced key for example.
    pub fn count_change_after(&mut self, expected_settings_seq: u64) -> Result<()> {
        require!(
            self.settings_seq == expected_settings_seq,
            OcError::SettingsChanged
        );
        self.count_change()
    }

    pub fn set(&mut self, params: &GlobalConfigParams) -> Result<()> {
        self.treasury = params.treasury;
        self.virtual_sol_0 = params.virtual_sol_0;
        self.pack_share_bps = params.pack_share_bps;
        self.pack_window_cap_bps = params.pack_window_cap_bps;
        self.admission_authority = params.admission_authority;
        self.ban_authority = params.ban_authority;
        self.launch_authority = params.launch_authority;
        self.trial_open_authority = params.trial_open_authority;
        self.trial_close_authority = params.trial_close_authority;
        self.card_lock_authority = params.card_lock_authority;
        self.card_claim_authority = params.card_claim_authority;
        self.card_pause_authority = params.card_pause_authority;
        self.fee_redirect_authority = params.fee_redirect_authority;
        self.check()
    }

    fn check(&self) -> Result<()> {
        let numbers = (MIN_VIRTUAL_SOL_0..=MAX_VIRTUAL_SOL_0).contains(&self.virtual_sol_0)
            && (self.pack_share_bps == 0
                || (MIN_PACK_SHARE_BPS..=MAX_PACK_SHARE_BPS).contains(&self.pack_share_bps))
            && u64::from(self.pack_window_cap_bps) <= BPS;
        let keys = self.admin != Pubkey::default() && self.treasury != Pubkey::default();
        require!(numbers && keys, OcError::InvalidConfig);
        Ok(())
    }

    pub fn set_event(&mut self, slot: u64) -> Result<GlobalConfigSet> {
        Ok(GlobalConfigSet {
            admin: self.admin,
            treasury: self.treasury,
            virtual_sol_0: self.virtual_sol_0,
            pack_share_bps: self.pack_share_bps,
            pack_window_cap_bps: self.pack_window_cap_bps,
            admission_authority: self.admission_authority,
            ban_authority: self.ban_authority,
            launch_authority: self.launch_authority,
            trial_open_authority: self.trial_open_authority,
            trial_close_authority: self.trial_close_authority,
            card_lock_authority: self.card_lock_authority,
            card_claim_authority: self.card_claim_authority,
            card_pause_authority: self.card_pause_authority,
            fee_redirect_authority: self.fee_redirect_authority,
            slot,
            seq: self.next_event_seq()?,
        })
    }
}

/// What the admin sets in `GlobalConfig`, where each field is described.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Debug, PartialEq, Eq)]
pub struct GlobalConfigParams {
    pub treasury: Pubkey,
    pub virtual_sol_0: u64,
    pub pack_share_bps: u16,
    pub pack_window_cap_bps: u16,
    pub admission_authority: Pubkey,
    pub ban_authority: Pubkey,
    pub launch_authority: Pubkey,
    pub trial_open_authority: Pubkey,
    pub trial_close_authority: Pubkey,
    pub card_lock_authority: Pubkey,
    pub card_claim_authority: Pubkey,
    pub card_pause_authority: Pubkey,
    pub fee_redirect_authority: Pubkey,
}
