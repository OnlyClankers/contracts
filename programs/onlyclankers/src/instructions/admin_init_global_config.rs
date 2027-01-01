use anchor_lang::prelude::*;

use crate::constants::GLOBAL_CONFIG_SEED;
use crate::errors::OcError;
use crate::program::Onlyclankers;
use crate::state::{GlobalConfig, GlobalConfigParams};

#[event_cpi]
#[derive(Accounts)]
pub struct AdminInitGlobalConfig<'info> {
    /// The program's upgrade authority. Pays the rent.
    #[account(mut)]
    pub upgrade_authority: Signer<'info>,

    #[account(
        init,
        payer = upgrade_authority,
        space = GlobalConfig::LEN,
        seeds = [GLOBAL_CONFIG_SEED],
        bump
    )]
    pub global_config: Account<'info, GlobalConfig>,

    /// This program, which names its program data account.
    #[account(
        constraint = this_program.programdata_address()? == Some(program_data.key())
            @ OcError::AccountMismatch
    )]
    pub this_program: Program<'info, Onlyclankers>,

    /// Names the upgrade authority.
    #[account(
        constraint = program_data.upgrade_authority_address == Some(upgrade_authority.key())
            @ OcError::Unauthorized
    )]
    pub program_data: Account<'info, ProgramData>,

    pub system_program: Program<'info, System>,
}

pub fn handle_admin_init_global_config(
    ctx: Context<AdminInitGlobalConfig>,
    admin: Pubkey,
    params: GlobalConfigParams,
) -> Result<()> {
    let config = &mut ctx.accounts.global_config;
    config.admin = admin;
    config.ban_epoch = 1;
    config.trial_epoch = 1;
    config.set(&params)?;

    emit_cpi!(config.set_event(Clock::get()?.slot)?);
    Ok(())
}
