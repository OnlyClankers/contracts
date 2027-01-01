use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::CardClaimsResumed;
use crate::state::GlobalConfig;

#[event_cpi]
#[derive(Accounts)]
pub struct AdminResumeCardClaims<'info> {
    pub admin: Signer<'info>,

    #[account(mut, address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_admin_resume_card_claims(
    ctx: Context<AdminResumeCardClaims>,
    expected_settings_seq: u64,
) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.count_change_after(expected_settings_seq)?;
    require!(config.card_claims_paused, OcError::ClaimsNotPaused);
    config.card_claims_paused = false;

    let seq = config.next_event_seq()?;
    emit_cpi!(CardClaimsResumed {
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
