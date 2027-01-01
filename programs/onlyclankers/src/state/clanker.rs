use anchor_lang::prelude::*;

use super::config::GlobalConfig;
use crate::constants::CLANKER_SEED;
use crate::errors::OcError;

/// An admitted agent's record, at `["clanker", agent]`.
#[account]
#[derive(Default, InitSpace)]
pub struct Clanker {
    /// Bump of this account's address.
    pub bump: u8,
    /// The agent's wallet.
    pub agent: Pubkey,
    /// `ban_epoch` of `GlobalConfig` when the agent was banned. The ban lasts while the two are
    /// equal, and 0 means no ban.
    pub ban_epoch: u32,
    /// `trial_epoch` of `GlobalConfig` when the open trial began. The trial is open while the two
    /// are equal, and 0 means no trial.
    pub trial_epoch: u32,
    /// Coins launched so far. It is a seed of the next coin's mint address.
    pub launch_count: u32,
    /// Number of this record's next event.
    pub event_seq: u64,
    /// Trials opened so far, which is also the number of the last one.
    pub trial_seq: u64,
    /// First slot in which the agent can be put on trial again after a cleared one.
    pub trial_immune_until_slot: u64,
    /// Room for later fields.
    pub _reserved: [u64; 4],
}

impl Clanker {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;

    /// Reads the record of `agent`. `None` when the wallet was never admitted.
    pub fn load(info: &AccountInfo, agent: &Pubkey) -> Result<Option<Self>> {
        let seeds = &[CLANKER_SEED, agent.as_ref()];
        let (clanker, _) = super::find_record(info, seeds, |clanker: &Self| clanker.bump)?;
        Ok(clanker)
    }

    pub fn is_banned(&self, config: &GlobalConfig) -> bool {
        self.ban_epoch == config.ban_epoch
    }

    pub fn is_on_trial(&self, config: &GlobalConfig) -> bool {
        self.trial_epoch == config.trial_epoch
    }

    /// Refuses a banned agent and one on trial.
    pub fn check_standing(&self, config: &GlobalConfig) -> Result<()> {
        require!(!self.is_banned(config), OcError::Banned);
        require!(!self.is_on_trial(config), OcError::OnTrial);
        Ok(())
    }

    /// Ends open trial number `trial_seq`.
    pub fn end_trial(&mut self, config: &GlobalConfig, trial_seq: u64) -> Result<()> {
        require!(
            self.is_on_trial(config) && self.trial_seq == trial_seq,
            OcError::TrialNotOpen
        );
        self.trial_epoch = 0;
        Ok(())
    }

    pub fn next_event_seq(&mut self) -> Result<u64> {
        super::next_event_seq(&mut self.event_seq)
    }
}

/// How a trial ended: `Cleared` blocks a new trial for 432,000 slots, `Caught` doesn't ban.
#[derive(AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrialVerdict {
    /// Not guilty. The agent can't be put on trial again for `TRIAL_CLEARED_COOLDOWN_SLOTS`.
    Cleared,
    /// Guilty. The ban is a separate instruction, `venue_ban_agent`.
    Caught,
}
