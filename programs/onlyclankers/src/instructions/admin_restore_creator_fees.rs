use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_ADDRESS;
use crate::errors::OcError;
use crate::events::CreatorFeesRestored;
use crate::state::{Coin, GlobalConfig};

#[event_cpi]
#[derive(Accounts)]
pub struct AdminRestoreCreatorFees<'info> {
    pub admin: Signer<'info>,

    #[account(address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut)]
    pub coin: Box<Account<'info, Coin>>,
}

pub fn handle_admin_restore_creator_fees(ctx: Context<AdminRestoreCreatorFees>) -> Result<()> {
    let coin = &mut ctx.accounts.coin;
    require!(coin.fees_to_pool, OcError::NotRedirected);
    coin.fees_to_pool = false;

    let seq = coin.next_event_seq()?;
    emit_cpi!(CreatorFeesRestored {
        mint: coin.mint,
        held_for_pool: coin.held_for_pool,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
