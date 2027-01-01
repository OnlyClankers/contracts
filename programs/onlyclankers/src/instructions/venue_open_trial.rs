use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::TrialOpened;
use crate::state::{Clanker, GlobalConfig};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueOpenTrial<'info> {
    #[account(constraint = trial_open_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub trial_open_authority: Signer<'info>,

    #[account(
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = trial_open_authority @ OcError::Unauthorized
    )]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut)]
    pub clanker: Account<'info, Clanker>,
}

pub fn handle_venue_open_trial(ctx: Context<VenueOpenTrial>) -> Result<()> {
    let config = &ctx.accounts.global_config;
    let clanker = &mut ctx.accounts.clanker;
    clanker.check_standing(config)?;
    let slot = Clock::get()?.slot;
    require!(
        slot >= clanker.trial_immune_until_slot,
        OcError::AgentImmune
    );

    clanker.trial_seq = clanker
        .trial_seq
        .checked_add(1)
        .ok_or(OcError::MathOverflow)?;
    clanker.trial_epoch = config.trial_epoch;

    let seq = clanker.next_event_seq()?;
    emit_cpi!(TrialOpened {
        agent: clanker.agent,
        trial_seq: clanker.trial_seq,
        trial_epoch: clanker.trial_epoch,
        slot,
        seq,
    });
    Ok(())
}
