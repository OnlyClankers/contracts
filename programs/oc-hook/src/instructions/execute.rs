use anchor_lang::prelude::*;
use spl_token_2022_interface::extension::{
    transfer_hook::TransferHookAccount, BaseStateWithExtensions, StateWithExtensions,
};
use spl_token_2022_interface::state::Account;

use crate::constants::{coin_address, ASSOCIATED_TOKEN_PROGRAM_ID};
use crate::errors::OcHookError;

#[derive(Accounts)]
pub struct Execute<'info> {
    /// Token account the tokens leave.
    /// CHECK: The handler checks the owner, the mint and that a transfer is running.
    pub source: UncheckedAccount<'info>,

    /// The coin's mint.
    /// CHECK: The handler checks that it is the source account's mint.
    pub mint: UncheckedAccount<'info>,

    /// Token account the tokens go to.
    /// CHECK: Only the address is read.
    pub destination: UncheckedAccount<'info>,

    /// Owner or delegate of the source account.
    /// CHECK: Part of the interface's fixed account order, and not used.
    pub owner: UncheckedAccount<'info>,
}

pub fn handle_execute(ctx: Context<Execute>, _amount: u64) -> Result<()> {
    require!(
        is_transferring(&ctx.accounts.source, ctx.accounts.mint.key)?,
        OcHookError::NotTransferring
    );

    let mint_key = ctx.accounts.mint.key();
    let coin = coin_address(&mint_key);
    let (coin_token_account, _bump) = Pubkey::derive_program_address(
        &[
            coin.as_ref(),
            spl_token_2022_interface::ID.as_ref(),
            mint_key.as_ref(),
        ],
        &ASSOCIATED_TOKEN_PROGRAM_ID,
    )
    .expect("every coin has a token account address");

    require!(
        ctx.accounts.source.key() == coin_token_account
            || ctx.accounts.destination.key() == coin_token_account,
        OcHookError::CurveClosed
    );
    Ok(())
}

/// Whether Token-2022 is moving tokens of this mint out of the account. It sets `transferring` only
/// while a transfer runs, so nobody else can call the hook.
fn is_transferring(source: &AccountInfo, mint: &Pubkey) -> Result<bool> {
    if *source.owner != spl_token_2022_interface::ID {
        return Ok(false);
    }
    let data = source.try_borrow_data()?;
    let Ok(account) = StateWithExtensions::<Account>::unpack(&data) else {
        return Ok(false);
    };
    Ok(account.base.mint == *mint
        && account
            .get_extension::<TransferHookAccount>()
            .is_ok_and(|hook| hook.transferring.into()))
}
