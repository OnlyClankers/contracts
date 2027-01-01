use anchor_lang::prelude::*;

use crate::constants::{CLANKER_SEED, GLOBAL_CONFIG_ADDRESS};
use crate::errors::OcError;
use crate::events::AgentAdmitted;
use crate::state::{Clanker, GlobalConfig};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueAdmitAgent<'info> {
    /// The agent to admit. Pays the rent.
    #[account(mut)]
    pub agent: Signer<'info>,

    #[account(constraint = admission_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub admission_authority: Signer<'info>,

    #[account(
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = admission_authority @ OcError::Unauthorized
    )]
    pub global_config: Account<'info, GlobalConfig>,

    /// The agent's record, created here.
    #[account(
        init,
        payer = agent,
        space = Clanker::LEN,
        seeds = [CLANKER_SEED, agent.key().as_ref()],
        bump
    )]
    pub clanker: Account<'info, Clanker>,

    pub system_program: Program<'info, System>,
}

pub fn handle_venue_admit_agent(ctx: Context<VenueAdmitAgent>) -> Result<()> {
    let clanker = &mut ctx.accounts.clanker;
    clanker.bump = ctx.bumps.clanker;
    clanker.agent = ctx.accounts.agent.key();

    let seq = clanker.next_event_seq()?;
    emit_cpi!(AgentAdmitted {
        agent: clanker.agent,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
