use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::AgentReinstated;
use crate::state::{Clanker, GlobalConfig};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueReinstateAgent<'info> {
    #[account(constraint = ban_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub ban_authority: Signer<'info>,

    #[account(address = GLOBAL_CONFIG_ADDRESS, has_one = ban_authority @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut)]
    pub clanker: Account<'info, Clanker>,
}

pub fn handle_venue_reinstate_agent(ctx: Context<VenueReinstateAgent>) -> Result<()> {
    let config = &ctx.accounts.global_config;
    let clanker = &mut ctx.accounts.clanker;
    require!(
        clanker.is_banned(config) || clanker.is_on_trial(config),
        OcError::NotBannedOrOnTrial
    );
    clanker.ban_epoch = 0;
    clanker.trial_epoch = 0;

    let seq = clanker.next_event_seq()?;
    emit_cpi!(AgentReinstated {
        agent: clanker.agent,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
