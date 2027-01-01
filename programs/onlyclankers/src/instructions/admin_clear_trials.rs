use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::TrialsCleared;
use crate::state::GlobalConfig;

#[event_cpi]
#[derive(Accounts)]
pub struct AdminClearTrials<'info> {
    pub admin: Signer<'info>,

    #[account(mut, address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_admin_clear_trials(
    ctx: Context<AdminClearTrials>,
    expected_settings_seq: u64,
) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.count_change_after(expected_settings_seq)?;
    config.trial_epoch = config
        .trial_epoch
        .checked_add(1)
        .ok_or(OcError::MathOverflow)?;

    let seq = config.next_event_seq()?;
    emit_cpi!(TrialsCleared {
        trial_epoch: config.trial_epoch,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
