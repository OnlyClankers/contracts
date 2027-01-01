use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::AccountMeta;
use anchor_lang::solana_program::program::invoke_signed;
use anchor_spl::token_2022::Token2022;
use spl_token_2022_interface::extension::StateWithExtensions;
use spl_token_2022_interface::state::Account as TokenAccountState;

use crate::constants::TOKEN_DECIMALS;
use crate::errors::OcError;
use crate::state::Phase;

/// Reads a token account's balance from its data. After a transfer the copy that Anchor loaded is
/// out of date.
pub(crate) fn token_balance(token_account: &AccountInfo) -> Result<u64> {
    require_keys_eq!(
        *token_account.owner,
        anchor_spl::token_2022::ID,
        OcError::AccountMismatch
    );
    let data = token_account.try_borrow_data()?;
    let state = StateWithExtensions::<TokenAccountState>::unpack(&data)
        .map_err(|_| OcError::AccountMismatch)?;
    Ok(state.base.amount)
}

/// Refuses when a wallet's token account holds fewer than `tokens`. A missing account holds none.
pub(crate) fn check_holds_tokens(token_account: &AccountInfo, tokens: u64) -> Result<()> {
    let balance = if token_account.data_is_empty() {
        0
    } else {
        token_balance(token_account)?
    };
    require!(balance >= tokens, OcError::InsufficientTokens);
    Ok(())
}

/// Moves lamports out of an account of this program.
pub(crate) fn move_lamports(from: &AccountInfo, to: &AccountInfo, amount: u64) -> Result<()> {
    from.sub_lamports(amount)?;
    to.add_lamports(amount)?;
    Ok(())
}

/// The most that the coin's record can pay now. Solana refuses a payout that leaves an account below
/// the rent-exempt minimum, which can be higher today than at the coin's launch.
pub(crate) fn lamports_above_rent(coin: &AccountInfo, rent: &Rent) -> u64 {
    let minimum = rent.minimum_balance(coin.data_len());
    coin.lamports().saturating_sub(minimum)
}

/// Whether the wallet is rent-exempt once it has received `amount`.
pub(crate) fn is_rent_exempt_with(wallet: &AccountInfo, amount: u64, rent: &Rent) -> Result<bool> {
    let balance = wallet
        .lamports()
        .checked_add(amount)
        .ok_or(OcError::MathOverflow)?;
    Ok(balance >= rent.minimum_balance(wallet.data_len()))
}

/// The accounts of a transfer of a coin's tokens.
pub(crate) struct TokenTransfer<'a, 'info> {
    pub token_program: &'a Program<'info, Token2022>,
    pub mint: &'a AccountInfo<'info>,
    pub from: &'a AccountInfo<'info>,
    pub to: &'a AccountInfo<'info>,
    pub authority: &'a AccountInfo<'info>,
}

impl<'info> TokenTransfer<'_, 'info> {
    /// Transfers tokens of a graduated coin, which has no transfer hook.
    pub fn run(&self, amount: u64, signer_seeds: &[&[&[u8]]]) -> Result<()> {
        self.invoke(None, amount, signer_seeds)
    }

    /// Transfers the tokens of a trade. Until the coin graduates, its mint has the transfer hook,
    /// and Token-2022 needs the hook program to call it.
    pub fn run_in_trade(
        &self,
        phase: Phase,
        hook_program: &AccountInfo<'info>,
        amount: u64,
        signer_seeds: &[&[&[u8]]],
    ) -> Result<()> {
        let hook_program = (phase == Phase::Curve).then_some(hook_program);
        self.invoke(hook_program, amount, signer_seeds)
    }

    fn invoke(
        &self,
        hook_program: Option<&AccountInfo<'info>>,
        amount: u64,
        signer_seeds: &[&[&[u8]]],
    ) -> Result<()> {
        let mut instruction = spl_token_2022_interface::instruction::transfer_checked(
            &self.token_program.key(),
            self.from.key,
            self.mint.key,
            self.to.key,
            self.authority.key,
            &[],
            amount,
            TOKEN_DECIMALS,
        )?;
        let mut infos = vec![
            self.from.clone(),
            self.mint.clone(),
            self.to.clone(),
            self.authority.clone(),
        ];
        if let Some(hook_program) = hook_program {
            instruction
                .accounts
                .push(AccountMeta::new_readonly(*hook_program.key, false));
            infos.push(hook_program.clone());
        }
        invoke_signed(&instruction, &infos, signer_seeds).map_err(Into::into)
    }
}
