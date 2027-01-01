use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};
use anchor_lang::solana_program::program::invoke;
use anchor_lang::system_program::{
    allocate, assign, create_account, transfer, Allocate, Assign, CreateAccount, Transfer,
};
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::Token2022;

/// Creates a program-derived account with the rent of its size. The System program refuses an
/// address where an account exists.
pub(crate) fn create_pda_account<'info>(
    payer: &AccountInfo<'info>,
    new_account: &AccountInfo<'info>,
    seeds: &[&[u8]],
    bump: u8,
    space: usize,
    owner: &Pubkey,
    system_program: &Program<'info, System>,
) -> Result<()> {
    let lamports = Rent::get()?.minimum_balance(space);
    create_pda_account_with_lamports(
        payer,
        new_account,
        seeds,
        bump,
        space,
        owner,
        lamports,
        system_program,
    )
}

/// Same as [`create_pda_account`] with a balance other than the rent of `space`, for an account
/// that grows later.
///
/// It also works when the address holds lamports. Anyone can send some there, and the System
/// program's `create_account` alone would then fail.
#[allow(clippy::too_many_arguments)]
pub(crate) fn create_pda_account_with_lamports<'info>(
    payer: &AccountInfo<'info>,
    new_account: &AccountInfo<'info>,
    seeds: &[&[u8]],
    bump: u8,
    space: usize,
    owner: &Pubkey,
    lamports: u64,
    system_program: &Program<'info, System>,
) -> Result<()> {
    let bump = [bump];
    let mut signer_seeds = seeds.to_vec();
    signer_seeds.push(&bump);
    let signer_seeds = [signer_seeds.as_slice()];
    let system = system_program.key();

    let held = new_account.lamports();
    if held == 0 {
        let accounts = CreateAccount {
            from: payer.clone(),
            to: new_account.clone(),
        };
        return create_account(
            CpiContext::new_with_signer(system, accounts, &signer_seeds),
            lamports,
            space as u64,
            owner,
        );
    }

    top_up(payer, new_account, lamports, system_program)?;
    let accounts = Allocate {
        account_to_allocate: new_account.clone(),
    };
    allocate(
        CpiContext::new_with_signer(system, accounts, &signer_seeds),
        space as u64,
    )?;
    let accounts = Assign {
        account_to_assign: new_account.clone(),
    };
    assign(
        CpiContext::new_with_signer(system, accounts, &signer_seeds),
        owner,
    )
}

/// Sends what `account` lacks to hold `lamports`.
pub(crate) fn top_up<'info>(
    payer: &AccountInfo<'info>,
    account: &AccountInfo<'info>,
    lamports: u64,
    system_program: &Program<'info, System>,
) -> Result<()> {
    let missing = lamports.saturating_sub(account.lamports());
    if missing == 0 {
        return Ok(());
    }
    let accounts = Transfer {
        from: payer.clone(),
        to: account.clone(),
    };
    transfer(CpiContext::new(system_program.key(), accounts), missing)
}

/// Creates the token account of `wallet` for `mint` unless it exists. The caller has already
/// checked the address, and the helper in `anchor_spl` would spend compute units to derive it once
/// more.
pub(crate) fn create_token_account<'info>(
    associated_token_program: &Program<'info, AssociatedToken>,
    payer: &AccountInfo<'info>,
    token_account: &AccountInfo<'info>,
    wallet: &AccountInfo<'info>,
    mint: &AccountInfo<'info>,
    system_program: &Program<'info, System>,
    token_program: &Program<'info, Token2022>,
) -> Result<()> {
    if *token_account.owner == token_program.key() {
        return Ok(());
    }
    let instruction = Instruction {
        program_id: associated_token_program.key(),
        accounts: vec![
            AccountMeta::new(*payer.key, true),
            AccountMeta::new(*token_account.key, false),
            AccountMeta::new_readonly(*wallet.key, false),
            AccountMeta::new_readonly(*mint.key, false),
            AccountMeta::new_readonly(system_program.key(), false),
            AccountMeta::new_readonly(token_program.key(), false),
        ],
        data: vec![1], // CreateIdempotent
    };
    let infos = [
        payer.clone(),
        token_account.clone(),
        wallet.clone(),
        mint.clone(),
        system_program.to_account_info(),
        token_program.to_account_info(),
    ];
    invoke(&instruction, &infos).map_err(Into::into)
}
