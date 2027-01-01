use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::invoke;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::Mint;

use crate::constants::{CARD_NAME_PREFIXES, CARD_ORACLE_SEED, CARD_SET_SEED};
use crate::errors::OcError;
use crate::events::CardNftRedeemed;
use crate::state::{CardSet, CARD_ORACLE_BURN_INDEX, ORACLE_PASS, ORACLE_REJECTED};
use crate::utils::{
    burn_v1, create_token_account, find_token_account, parse_asset, token_account_address, top_up,
    TokenTransfer, MPL_CORE_PROGRAM_ID,
};

#[event_cpi]
#[derive(Accounts)]
pub struct PublicRedeemCardNft<'info> {
    /// The card's holder.
    #[account(mut)]
    pub holder: Signer<'info>,

    #[account(mint::token_program = token_program)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,

    #[account(mut, seeds = [CARD_SET_SEED, mint.key().as_ref()], bump = card_set.bump)]
    pub card_set: Box<Account<'info, CardSet>>,

    /// The card set's token account, which holds the tokens behind the cards.
    /// CHECK: Derived with the bump in the card set's record. Only Token-2022 reads it.
    #[account(
        mut,
        address = token_account_address(&card_set.key(), &mint.key(), card_set.vault_bump)
            @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [card_set.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub card_vault: UncheckedAccount<'info>,

    /// The holder's token account. Created when it doesn't exist.
    /// CHECK: Must be the holder's own for this coin. It can be missing, so it isn't loaded.
    #[account(
        mut,
        address = find_token_account(&holder.key(), &mint.key()).0 @ OcError::AccountMismatch
    )]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [holder.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub holder_token_account: UncheckedAccount<'info>,

    /// The card's Metaplex Core asset.
    /// CHECK: The owner is checked here, the holder and the collection in the handler.
    #[account(mut, owner = MPL_CORE_PROGRAM_ID @ OcError::AccountMismatch)]
    pub asset: UncheckedAccount<'info>,

    /// The coin's card collection.
    /// CHECK: Must be the one in the card set's record. Only Metaplex Core reads it.
    #[account(mut, address = card_set.collection @ OcError::AccountMismatch)]
    #[cfg_attr(
        feature = "idl-build",
        account(seeds = [crate::constants::CARD_COLLECTION_SEED, mint.key().as_ref()], bump)
    )]
    pub collection: UncheckedAccount<'info>,

    /// The coin's oracle, which allows burning only during this instruction.
    /// CHECK: It holds `CARD_ORACLE_DATA` in Metaplex Core's format, which Anchor can't load.
    #[account(mut, seeds = [CARD_ORACLE_SEED, mint.key().as_ref()], bump = card_set.oracle_bump)]
    pub card_oracle: UncheckedAccount<'info>,

    /// Metaplex Core.
    /// CHECK: The address is fixed.
    #[account(address = MPL_CORE_PROGRAM_ID)]
    pub mpl_core: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token2022>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn handle_public_redeem_card_nft(ctx: Context<PublicRedeemCardNft>) -> Result<()> {
    let holder = ctx.accounts.holder.key();
    let card_set = &mut ctx.accounts.card_set;
    let rarity = {
        let data = ctx.accounts.asset.try_borrow_data()?;
        let asset = parse_asset(&data).ok_or(OcError::AccountMismatch)?;
        require_keys_eq!(asset.owner, holder, OcError::NotCardHolder);
        require_keys_eq!(
            asset.collection,
            card_set.collection,
            OcError::AccountMismatch
        );
        CARD_NAME_PREFIXES
            .iter()
            .position(|prefix| asset.name.starts_with(prefix))
            .ok_or(OcError::AccountMismatch)? as u8
    };
    let tokens = CardSet::card_amount(rarity)?;

    // Metaplex Core pays out the rent of today. A card that was minted when rent was lower doesn't
    // hold that much, and its burn would fail.
    let holder_info = ctx.accounts.holder.to_account_info();
    let rent = Rent::get()?.minimum_balance(ctx.accounts.asset.data_len());
    top_up(
        &holder_info,
        &ctx.accounts.asset,
        rent,
        &ctx.accounts.system_program,
    )?;

    // The oracle allows burning only for the call below. Metaplex Core still applies its own rules,
    // so a frozen card can't be burned.
    let oracle = &ctx.accounts.card_oracle;
    oracle.try_borrow_mut_data()?[CARD_ORACLE_BURN_INDEX] = ORACLE_PASS;
    invoke(
        &burn_v1(
            ctx.accounts.asset.key,
            ctx.accounts.collection.key,
            &holder,
            &holder,
            oracle.key,
        ),
        &[
            ctx.accounts.asset.to_account_info(),
            ctx.accounts.collection.to_account_info(),
            holder_info.clone(),
            ctx.accounts.system_program.to_account_info(),
            ctx.accounts.mpl_core.to_account_info(),
            oracle.to_account_info(),
        ],
    )?;
    oracle.try_borrow_mut_data()?[CARD_ORACLE_BURN_INDEX] = ORACLE_REJECTED;

    let mint_info = ctx.accounts.mint.to_account_info();
    create_token_account(
        &ctx.accounts.associated_token_program,
        &holder_info,
        &ctx.accounts.holder_token_account,
        &holder_info,
        &mint_info,
        &ctx.accounts.system_program,
        &ctx.accounts.token_program,
    )?;
    TokenTransfer {
        token_program: &ctx.accounts.token_program,
        mint: &mint_info,
        from: &ctx.accounts.card_vault,
        to: &ctx.accounts.holder_token_account,
        authority: &card_set.to_account_info(),
    }
    .run(
        tokens,
        &[&[CARD_SET_SEED, mint_info.key.as_ref(), &[card_set.bump]]],
    )?;
    card_set.remove_card(rarity)?;

    let seq = card_set.next_event_seq()?;
    emit_cpi!(CardNftRedeemed {
        mint: card_set.mint,
        holder,
        asset: ctx.accounts.asset.key(),
        rarity,
        tokens,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}
