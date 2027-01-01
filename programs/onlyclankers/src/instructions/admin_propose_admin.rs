use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::AdminProposed;
use crate::state::GlobalConfig;

#[event_cpi]
#[derive(Accounts)]
pub struct AdminProposeAdmin<'info> {
    pub admin: Signer<'info>,

    #[account(mut, address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_admin_propose_admin(
    ctx: Context<AdminProposeAdmin>,
    new_admin: Pubkey,
    expected_settings_seq: u64,
) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.count_change_after(expected_settings_seq)?;
    config.pending_admin = new_admin;

    let seq = config.next_event_seq()?;
    emit_cpi!(AdminProposed {
        admin: config.admin,
        pending_admin: new_admin,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
