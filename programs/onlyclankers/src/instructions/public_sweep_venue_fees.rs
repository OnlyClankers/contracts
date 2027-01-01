use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::VenueFeesSwept;
use crate::state::{Coin, GlobalConfig};
use crate::trade::{coin_state, store_coin_state};
use crate::utils::{check_coin_lamports_invariant, lamports_above_rent, move_lamports};

#[event_cpi]
#[derive(Accounts)]
pub struct PublicSweepVenueFees<'info> {
    #[account(mut)]
    pub coin: Box<Account<'info, Coin>>,

    #[account(address = GLOBAL_CONFIG_ADDRESS)]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// The treasury in the settings.
    /// CHECK: It only receives SOL, so its owner and its data don't matter.
    #[account(mut, address = global_config.treasury @ OcError::AccountMismatch)]
    pub treasury: UncheckedAccount<'info>,
}

pub fn handle_public_sweep_venue_fees(ctx: Context<PublicSweepVenueFees>) -> Result<()> {
    let coin = &mut ctx.accounts.coin;
    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let coin_info = coin.to_account_info();
    let lamports = state
        .venue_fees
        .min(lamports_above_rent(&coin_info, &Rent::get()?));
    require!(lamports > 0, OcError::NothingToPay);
    state.sweep_venue_fees(lamports).map_err(OcError::from)?;
    store_coin_state(coin, &state);
    move_lamports(&coin_info, &ctx.accounts.treasury, lamports)?;
    check_coin_lamports_invariant(coin_info.lamports(), coin)?;

    emit_cpi!(VenueFeesSwept {
        mint: coin.mint,
        treasury: ctx.accounts.treasury.key(),
        lamports,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
