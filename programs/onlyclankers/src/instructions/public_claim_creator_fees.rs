use anchor_lang::prelude::*;

use crate::constants::CREW_SEED;
use crate::errors::OcError;
use crate::events::{CreatorFeesClaimed, CrewFeesClaimed, CrewPayment};
use crate::state::{Coin, Crew};
use crate::trade::{coin_state, store_coin_state};
use crate::utils::{
    check_coin_lamports_invariant, is_rent_exempt_with, lamports_above_rent, move_lamports,
};

#[event_cpi]
#[derive(Accounts)]
pub struct PublicClaimCreatorFees<'info> {
    #[account(mut)]
    pub coin: Box<Account<'info, Coin>>,

    /// The coin's creator, who is paid when there is no crew.
    /// CHECK: Must be the one in the coin's record. It only receives SOL.
    #[account(mut, address = coin.creator @ OcError::AccountMismatch)]
    pub creator: UncheckedAccount<'info>,

    /// The coin's crew, required when it has one.
    #[account(mut, seeds = [CREW_SEED, coin.mint.as_ref()], bump = crew.bump)]
    pub crew: Option<Box<Account<'info, Crew>>>,
}

pub fn handle_public_claim_creator_fees(ctx: Context<PublicClaimCreatorFees>) -> Result<()> {
    if ctx.accounts.coin.crew {
        return claim_for_crew(ctx);
    }

    let coin = &mut ctx.accounts.coin;
    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let coin_info = coin.to_account_info();
    let lamports = state
        .creator_fees
        .min(lamports_above_rent(&coin_info, &Rent::get()?));
    require!(lamports > 0, OcError::NothingToPay);
    state.claim_creator_fees(lamports).map_err(OcError::from)?;
    store_coin_state(coin, &state);
    move_lamports(&coin_info, &ctx.accounts.creator, lamports)?;
    check_coin_lamports_invariant(coin_info.lamports(), coin)?;

    emit_cpi!(CreatorFeesClaimed {
        mint: coin.mint,
        creator: coin.creator,
        lamports,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}

/// Pays every member whose wallet can receive its share: not a program, an account that
/// `onlyclankers` owns or its event authority, not one that was passed read-only, as Solana's own
/// addresses always are, and not one that would hold less than its rent. A coin would pay itself,
/// and Solana stops a claim that pays the address it then signs events with. These stay owed and
/// don't block the others. The creator's wallet can't be passed read-only: it is `creator` too,
/// which is writable. What the coin's account needs for its own rent stays owed too.
fn claim_for_crew(ctx: Context<PublicClaimCreatorFees>) -> Result<()> {
    let coin = &mut ctx.accounts.coin;
    let crew = ctx
        .accounts
        .crew
        .as_mut()
        .ok_or(OcError::CrewAccountsMismatch)?;
    let wallets = ctx.remaining_accounts;
    require!(
        wallets.len() == crew.members().len()
            && wallets
                .iter()
                .zip(crew.members())
                .all(|(wallet, member)| *wallet.key == member.wallet),
        OcError::CrewAccountsMismatch
    );

    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    let owed = crew.owed(state.creator_fees)?;

    let coin_info = coin.to_account_info();
    let rent = Rent::get()?;
    let mut payments = Vec::with_capacity(wallets.len());
    let mut available = lamports_above_rent(&coin_info, &rent);
    let mut paid = 0u64;
    for (i, (wallet, owed)) in wallets.iter().zip(owed).enumerate() {
        let mut lamports = owed.min(available);
        let can_receive = wallet.is_writable
            && !wallet.executable
            && wallet.owner != &crate::ID
            && *wallet.key != ctx.accounts.event_authority.key()
            && is_rent_exempt_with(wallet, lamports, &rent)?;
        if !can_receive {
            lamports = 0;
        }
        if lamports > 0 {
            move_lamports(&coin_info, wallet, lamports)?;
            crew.paid[i] = crew.paid[i]
                .checked_add(lamports)
                .ok_or(OcError::MathOverflow)?;
            available = available
                .checked_sub(lamports)
                .ok_or(OcError::MathOverflow)?;
            paid = paid.checked_add(lamports).ok_or(OcError::MathOverflow)?;
        }
        payments.push(CrewPayment {
            wallet: *wallet.key,
            lamports,
            owed: owed.checked_sub(lamports).ok_or(OcError::MathOverflow)?,
        });
    }
    require!(paid > 0, OcError::NothingToPay);

    state.claim_creator_fees(paid).map_err(OcError::from)?;
    store_coin_state(coin, &state);
    check_coin_lamports_invariant(coin_info.lamports(), coin)?;

    emit_cpi!(CrewFeesClaimed {
        mint: coin.mint,
        payments,
        creator_fees_after: coin.creator_fees,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
