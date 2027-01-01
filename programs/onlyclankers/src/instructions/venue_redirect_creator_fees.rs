use anchor_lang::prelude::*;

use crate::constants::{CREW_SEED, GLOBAL_CONFIG_ADDRESS};
use crate::errors::OcError;
use crate::events::CreatorFeesRedirected;
use crate::state::{Coin, Crew, GlobalConfig};
use crate::trade::{coin_state, store_coin_state};

#[event_cpi]
#[derive(Accounts)]
pub struct VenueRedirectCreatorFees<'info> {
    #[account(constraint = fee_redirect_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub fee_redirect_authority: Signer<'info>,

    #[account(
        address = GLOBAL_CONFIG_ADDRESS,
        has_one = fee_redirect_authority @ OcError::Unauthorized
    )]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut)]
    pub coin: Box<Account<'info, Coin>>,

    /// The coin's crew, required when it has one.
    #[account(mut, seeds = [CREW_SEED, coin.mint.as_ref()], bump = crew.bump)]
    pub crew: Option<Box<Account<'info, Crew>>>,
}

pub fn handle_venue_redirect_creator_fees(ctx: Context<VenueRedirectCreatorFees>) -> Result<()> {
    let coin = &mut ctx.accounts.coin;
    require!(!coin.fees_to_pool, OcError::AlreadyRedirected);
    if coin.crew {
        let crew = ctx.accounts.crew.as_mut().ok_or(OcError::AccountMismatch)?;
        // All unclaimed fees move to the pool, so the count of what each member is owed starts again.
        crew.paid = Default::default();
    }

    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let moved = state.redirect_creator_fees().map_err(OcError::from)?;
    store_coin_state(coin, &state);

    emit_cpi!(CreatorFeesRedirected {
        mint: coin.mint,
        moved,
        held_for_pool_after: coin.held_for_pool,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
