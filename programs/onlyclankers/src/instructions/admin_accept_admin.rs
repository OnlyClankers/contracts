use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::AdminAccepted;
use crate::state::GlobalConfig;

#[event_cpi]
#[derive(Accounts)]
pub struct AdminAcceptAdmin<'info> {
    #[account(constraint = pending_admin.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub pending_admin: Signer<'info>,

    #[account(
        mut,
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = pending_admin @ OcError::Unauthorized
    )]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_admin_accept_admin(ctx: Context<AdminAcceptAdmin>) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.count_change()?;
    let previous_admin = config.admin;
    config.admin = config.pending_admin;
    config.pending_admin = Pubkey::default();

    let seq = config.next_event_seq()?;
    emit_cpi!(AdminAccepted {
        previous_admin,
        admin: config.admin,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
