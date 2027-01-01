use anchor_lang::prelude::*;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::{Mint, TokenAccount};

use crate::constants::{COIN_SEED, GLOBAL_CONFIG_ADDRESS, PACK_VAULT_SEED};
use crate::errors::OcError;
use crate::events::PackTokensWithdrawn;
use crate::state::{Coin, GlobalConfig};
use crate::utils::{find_token_account, TokenTransfer};

#[event_cpi]
#[derive(Accounts)]
pub struct AdminWithdrawPackTokens<'info> {
    pub admin: Signer<'info>,

    #[account(address = GLOBAL_CONFIG_ADDRESS, has_one = admin @ OcError::Unauthorized)]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    #[account(mut, seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Box<Account<'info, Coin>>,

    #[account(mint::token_program = token_program)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,

    /// The coin's pack vault. It is its own authority.
    /// CHECK: `Coin::check_pack_vault_holds` checks that it holds the tokens.
    #[account(mut, seeds = [PACK_VAULT_SEED, mint.key().as_ref()], bump = coin.pack_vault_bump)]
    pub pack_vault: UncheckedAccount<'info>,

    /// The treasury's token account, which has to exist.
    #[account(
        mut,
        address = find_token_account(&global_config.treasury, &mint.key()).0
            @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [global_config.treasury.as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub treasury_token_account: Box<InterfaceAccount<'info, TokenAccount>>,

    pub token_program: Program<'info, Token2022>,
}

pub fn handle_admin_withdraw_pack_tokens(
    ctx: Context<AdminWithdrawPackTokens>,
    amount: u64,
) -> Result<()> {
    require!(amount > 0, OcError::ZeroAmount);
    ctx.accounts
        .coin
        .check_pack_vault_holds(&ctx.accounts.pack_vault, amount)?;

    TokenTransfer {
        token_program: &ctx.accounts.token_program,
        mint: &ctx.accounts.mint.to_account_info(),
        from: &ctx.accounts.pack_vault,
        to: &ctx.accounts.treasury_token_account.to_account_info(),
        authority: &ctx.accounts.pack_vault,
    }
    .run(amount, &[&ctx.accounts.coin.pack_vault_seeds()])?;

    let coin = &mut ctx.accounts.coin;
    let seq = coin.next_event_seq()?;
    emit_cpi!(PackTokensWithdrawn {
        mint: coin.mint,
        treasury: ctx.accounts.global_config.treasury,
        tokens: amount,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
