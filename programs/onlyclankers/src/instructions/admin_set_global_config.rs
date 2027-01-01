use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::state::{GlobalConfig, GlobalConfigParams};

#[event_cpi]
#[derive(Accounts)]
pub struct AdminSetGlobalConfig<'info> {
    pub admin: Signer<'info>,

    #[account(mut, address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_admin_set_global_config(
    ctx: Context<AdminSetGlobalConfig>,
    params: GlobalConfigParams,
    expected_settings_seq: u64,
) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.count_change_after(expected_settings_seq)?;
    config.set(&params)?;

    emit_cpi!(config.set_event(Clock::get()?.slot)?);
    Ok(())
}
