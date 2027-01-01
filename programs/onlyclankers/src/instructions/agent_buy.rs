use anchor_lang::prelude::*;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{COIN_SEED, GLOBAL_CONFIG_ADDRESS};
use crate::errors::OcError;
use crate::state::{Clanker, Coin, GlobalConfig, Phase};
use crate::trade::{buy_event, coin_state, graduation_event, settle_buy, BuyAccounts};
use crate::utils::{
    find_token_account, pack_vault_address, token_account_address, OC_HOOK_PROGRAM_ID,
};

#[event_cpi]
#[derive(Accounts)]
pub struct AgentBuy<'info> {
    /// The buyer.
    #[account(mut)]
    pub agent: Signer<'info>,

    /// The buyer's record, `["clanker", agent]`. A wallet that was never admitted passes the same
    /// address, where no account exists. It can only buy in the pool.
    /// CHECK: `Clanker::load` checks the address.
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CLANKER_SEED, agent.key().as_ref()], bump)
    )]
    pub clanker: UncheckedAccount<'info>,

    #[account(address = GLOBAL_CONFIG_ADDRESS)]
    pub global_config: Account<'info, GlobalConfig>,

    #[account(mut, seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Account<'info, Coin>,

    /// The coin's mint. The buy that graduates the coin removes its transfer hook and fails if this
    /// account is read-only. Any buy on the curve can turn out to be that one. In the pool the
    /// account can be read-only, and then wallets can move the coin while a buy runs.
    #[account(mint::token_program = token_program)]
    #[cfg_attr(feature = "idl-build", account(mut))]
    pub mint: InterfaceAccount<'info, Mint>,

    /// The coin's own token account.
    /// CHECK: Derived with the bump in the coin's record. `settle_buy` reads its balance.
    #[account(
        mut,
        address = token_account_address(&coin.key(), &mint.key(), coin.token_account_bump)
            @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [coin.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub coin_token_account: UncheckedAccount<'info>,

    /// The coin's pack vault, `["pack_vault", mint]`. The buy that graduates the coin fills it and
    /// needs it writable, like the mint. A coin without a pack share has none, and the same address
    /// is passed.
    /// CHECK: Derived with the bump in the coin's record. It can be missing, so it isn't loaded.
    #[account(
        address = pack_vault_address(&mint.key(), coin.pack_vault_bump) @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(mut, seeds = [crate::constants::PACK_VAULT_SEED, mint.key().as_ref()], bump)
    )]
    pub pack_vault: UncheckedAccount<'info>,

    /// The buyer's token account. Created when it doesn't exist.
    /// CHECK: Must be the buyer's own for this coin. It can be missing, so it isn't loaded.
    #[account(
        mut,
        address = find_token_account(&agent.key(), &mint.key()).0 @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [agent.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub agent_token_account: UncheckedAccount<'info>,

    /// The transfer hook program.
    /// CHECK: The address is fixed. Only Token-2022 calls it.
    #[account(address = OC_HOOK_PROGRAM_ID)]
    pub hook_program: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token2022>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn handle_agent_buy(ctx: Context<AgentBuy>, sol_in: u64, min_tokens_out: u64) -> Result<()> {
    let agent = ctx.accounts.agent.key();
    let coin = &mut ctx.accounts.coin;
    match Clanker::load(&ctx.accounts.clanker, &agent)? {
        Some(clanker) => clanker.check_standing(&ctx.accounts.global_config)?,
        None => require!(coin.phase()? == Phase::Pool, OcError::NotClanker),
    }

    let slot = Clock::get()?.slot;
    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let quote = state
        .buy(sol_in, min_tokens_out, Some(coin.age(slot)?))
        .map_err(OcError::from)?;

    let accounts = BuyAccounts {
        buyer: &ctx.accounts.agent.to_account_info(),
        buyer_token_account: &ctx.accounts.agent_token_account,
        coin: &coin.to_account_info(),
        coin_token_account: &ctx.accounts.coin_token_account,
        pack_vault: &ctx.accounts.pack_vault,
        mint: &ctx.accounts.mint.to_account_info(),
        hook_program: &ctx.accounts.hook_program,
        token_program: &ctx.accounts.token_program,
        associated_token_program: &ctx.accounts.associated_token_program,
        system_program: &ctx.accounts.system_program,
    };
    settle_buy(&accounts, coin, &state, &quote, sol_in, slot)?;

    emit_cpi!(buy_event(coin, agent, &quote, sol_in, slot, seq)?);
    if quote.graduates {
        emit_cpi!(graduation_event(coin, &state, &quote, seq)?);
    }
    Ok(())
}
