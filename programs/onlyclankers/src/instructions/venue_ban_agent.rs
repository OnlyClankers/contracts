use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::AgentBanned;
use crate::state::{Clanker, GlobalConfig};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueBanAgent<'info> {
    #[account(constraint = ban_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub ban_authority: Signer<'info>,

    #[account(address = GLOBAL_CONFIG_ADDRESS, has_one = ban_authority @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut)]
    pub clanker: Account<'info, Clanker>,
}

pub fn handle_venue_ban_agent(ctx: Context<VenueBanAgent>) -> Result<()> {
    let config = &ctx.accounts.global_config;
    let clanker = &mut ctx.accounts.clanker;
    require!(!clanker.is_banned(config), OcError::Banned);
    clanker.ban_epoch = config.ban_epoch;
    clanker.trial_epoch = 0;

    let seq = clanker.next_event_seq()?;
    emit_cpi!(AgentBanned {
        agent: clanker.agent,
        ban_epoch: clanker.ban_epoch,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
