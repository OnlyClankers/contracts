use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::BansCleared;
use crate::state::GlobalConfig;

#[event_cpi]
#[derive(Accounts)]
pub struct AdminClearBans<'info> {
    pub admin: Signer<'info>,

    #[account(mut, address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_admin_clear_bans(
    ctx: Context<AdminClearBans>,
    expected_settings_seq: u64,
) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.count_change_after(expected_settings_seq)?;
    config.ban_epoch = config
        .ban_epoch
        .checked_add(1)
        .ok_or(OcError::MathOverflow)?;

    let seq = config.next_event_seq()?;
    emit_cpi!(BansCleared {
        ban_epoch: config.ban_epoch,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
