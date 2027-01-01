use anchor_lang::prelude::*;

use crate::constants::{CLANKER_SEED, GLOBAL_CONFIG_ADDRESS, TRIAL_CLEARED_COOLDOWN_SLOTS};
use crate::errors::OcError;
use crate::events::TrialClosed;
use crate::state::{Clanker, GlobalConfig, TrialVerdict};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueCloseTrial<'info> {
    /// The agent on trial.
    pub agent: Signer<'info>,

    #[account(constraint = trial_close_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub trial_close_authority: Signer<'info>,

    #[account(
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = trial_close_authority @ OcError::Unauthorized
    )]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut, seeds = [CLANKER_SEED, agent.key().as_ref()], bump = clanker.bump)]
    pub clanker: Account<'info, Clanker>,
}

pub fn handle_venue_close_trial(
    ctx: Context<VenueCloseTrial>,
    trial_seq: u64,
    verdict: TrialVerdict,
) -> Result<()> {
    let clanker = &mut ctx.accounts.clanker;
    clanker.end_trial(&ctx.accounts.global_config, trial_seq)?;
    let slot = Clock::get()?.slot;
    if verdict == TrialVerdict::Cleared {
        clanker.trial_immune_until_slot = slot.saturating_add(TRIAL_CLEARED_COOLDOWN_SLOTS);
    }

    let seq = clanker.next_event_seq()?;
    emit_cpi!(TrialClosed {
        agent: clanker.agent,
        trial_seq,
        verdict,
        slot,
        seq,
    });
    Ok(())
}
