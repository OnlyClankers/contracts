use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::CardClaimsPaused;
use crate::state::GlobalConfig;

#[event_cpi]
#[derive(Accounts)]
pub struct VenuePauseCardClaims<'info> {
    #[account(constraint = card_pause_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub card_pause_authority: Signer<'info>,

    #[account(
        mut,
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = card_pause_authority @ OcError::Unauthorized
    )]
    pub global_config: Account<'info, GlobalConfig>,
}

pub fn handle_venue_pause_card_claims(ctx: Context<VenuePauseCardClaims>) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    require!(!config.card_claims_paused, OcError::ClaimsPaused);
    config.card_claims_paused = true;

    let seq = config.next_event_seq()?;
    emit_cpi!(CardClaimsPaused {
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
