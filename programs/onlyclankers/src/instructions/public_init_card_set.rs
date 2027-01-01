use anchor_lang::prelude::*;
use anchor_lang::solana_program::program::invoke_signed;
use anchor_lang::system_program::{transfer, Transfer};
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::Token2022;
use anchor_spl::token_interface::spl_token_metadata_interface::state::TokenMetadata;
use anchor_spl::token_interface::Mint;
use spl_token_2022_interface::extension::{BaseStateWithExtensions, StateWithExtensions};
use spl_token_2022_interface::state::Mint as MintState;

use crate::constants::{
    CARD_AUTHORITY_SEED, CARD_COLLECTION_SEED, CARD_ORACLE_SEED, CARD_SET_SEED, COIN_SEED,
};
use crate::errors::OcError;
use crate::events::CardSetInitialized;
use crate::state::{store_record, CardSet, Coin, CARD_ORACLE_DATA};
use crate::utils::links::collection_uri;
use crate::utils::{
    add_collection_external_plugin_adapter_v1, create_collection_v1, create_pda_account,
    create_token_account, find_token_account, MPL_CORE_PROGRAM_ID,
};

#[event_cpi]
#[derive(Accounts)]
pub struct PublicInitCardSet<'info> {
    /// Pays the rent.
    #[account(mut)]
    pub payer: Signer<'info>,

    #[account(seeds = [COIN_SEED, mint.key().as_ref()], bump = coin.bump)]
    pub coin: Box<Account<'info, Coin>>,

    #[account(mint::token_program = token_program)]
    pub mint: Box<InterfaceAccount<'info, Mint>>,

    /// The coin's card set, created here.
    /// CHECK: It has to be empty, so there is nothing to load.
    #[account(
        mut,
        seeds = [CARD_SET_SEED, mint.key().as_ref()],
        bump,
        constraint = card_set.data_is_empty() @ OcError::CardSetExists
    )]
    pub card_set: UncheckedAccount<'info>,

    /// The card set's token account, created here. It holds the tokens behind the cards.
    /// CHECK: The handler checks the address.
    #[account(mut)]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [card_set.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub card_vault: UncheckedAccount<'info>,

    /// The coin's card collection, created here.
    /// CHECK: Metaplex Core creates it, and fails if there is one already.
    #[account(mut, seeds = [CARD_COLLECTION_SEED, mint.key().as_ref()], bump)]
    pub collection: UncheckedAccount<'info>,

    /// Update authority of every card collection. Only this program can sign for it.
    /// CHECK: It only signs.
    #[account(seeds = [CARD_AUTHORITY_SEED], bump)]
    pub card_authority: UncheckedAccount<'info>,

    /// The coin's oracle, created here. Metaplex Core asks it before it burns a card.
    /// CHECK: Creating the account fails if there is one already.
    #[account(mut, seeds = [CARD_ORACLE_SEED, mint.key().as_ref()], bump)]
    pub card_oracle: UncheckedAccount<'info>,

    /// Metaplex Core.
    /// CHECK: The address is fixed.
    #[account(address = MPL_CORE_PROGRAM_ID)]
    pub mpl_core: UncheckedAccount<'info>,

    pub token_program: Program<'info, Token2022>,
    pub associated_token_program: Program<'info, AssociatedToken>,
    pub system_program: Program<'info, System>,
}

pub fn handle_public_init_card_set(ctx: Context<PublicInitCardSet>) -> Result<()> {
    ctx.accounts.coin.check_graduated()?;
    let mint = ctx.accounts.mint.key();
    let mint_info = ctx.accounts.mint.to_account_info();
    let payer_info = ctx.accounts.payer.to_account_info();
    let card_set_info = &ctx.accounts.card_set;
    let (vault, vault_bump) = find_token_account(card_set_info.key, &mint);
    require_keys_eq!(
        *ctx.accounts.card_vault.key,
        vault,
        OcError::AccountMismatch
    );

    create_pda_account(
        &payer_info,
        &ctx.accounts.card_oracle,
        &[CARD_ORACLE_SEED, mint.as_ref()],
        ctx.bumps.card_oracle,
        CARD_ORACLE_DATA.len(),
        &crate::ID,
        &ctx.accounts.system_program,
    )?;
    ctx.accounts
        .card_oracle
        .try_borrow_mut_data()?
        .copy_from_slice(&CARD_ORACLE_DATA);

    create_pda_account(
        &payer_info,
        card_set_info,
        &[CARD_SET_SEED, mint.as_ref()],
        ctx.bumps.card_set,
        CardSet::LEN,
        &crate::ID,
        &ctx.accounts.system_program,
    )?;
    let mut card_set = CardSet {
        bump: ctx.bumps.card_set,
        authority_bump: ctx.bumps.card_authority,
        oracle_bump: ctx.bumps.card_oracle,
        vault_bump,
        mint,
        collection: ctx.accounts.collection.key(),
        ..CardSet::default()
    };
    let seq = card_set.next_event_seq()?;
    store_record(card_set_info, &card_set)?;

    create_token_account(
        &ctx.accounts.associated_token_program,
        &payer_info,
        &ctx.accounts.card_vault,
        card_set_info,
        &mint_info,
        &ctx.accounts.system_program,
        &ctx.accounts.token_program,
    )?;
    create_collection(&ctx, &payer_info, &mint)?;

    emit_cpi!(CardSetInitialized {
        mint,
        collection: card_set.collection,
        slot: Clock::get()?.slot,
        seq,
    });
    Ok(())
}

/// Creates the collection and makes Metaplex Core ask the oracle before a card is burned.
fn create_collection<'info>(
    ctx: &Context<PublicInitCardSet<'info>>,
    payer_info: &AccountInfo<'info>,
    mint: &Pubkey,
) -> Result<()> {
    let collection = &ctx.accounts.collection;
    let authority = &ctx.accounts.card_authority;
    let authority_seeds: &[&[u8]] = &[CARD_AUTHORITY_SEED, &[ctx.bumps.card_authority]];
    let collection_seeds: &[&[u8]] =
        &[CARD_COLLECTION_SEED, mint.as_ref(), &[ctx.bumps.collection]];

    // Metaplex Core can't create an account that already holds lamports, and anyone can send some
    // to this address. They go to the payer first.
    let lamports = collection.lamports();
    if lamports > 0 {
        transfer(
            CpiContext::new_with_signer(
                ctx.accounts.system_program.key(),
                Transfer {
                    from: collection.to_account_info(),
                    to: payer_info.clone(),
                },
                &[collection_seeds],
            ),
            lamports,
        )?;
    }

    let name = format!("{mint} ${} cards", ticker(&ctx.accounts.mint)?);
    let infos = [
        collection.to_account_info(),
        authority.to_account_info(),
        payer_info.clone(),
        ctx.accounts.system_program.to_account_info(),
        ctx.accounts.mpl_core.to_account_info(),
    ];
    invoke_signed(
        &create_collection_v1(
            collection.key,
            authority.key,
            payer_info.key,
            &name,
            &collection_uri(mint),
        ),
        &infos,
        &[authority_seeds, collection_seeds],
    )?;
    invoke_signed(
        &add_collection_external_plugin_adapter_v1(
            collection.key,
            authority.key,
            payer_info.key,
            ctx.accounts.card_oracle.key,
        ),
        &infos,
        &[authority_seeds],
    )?;
    Ok(())
}

fn ticker(mint: &InterfaceAccount<'_, Mint>) -> Result<String> {
    let info = mint.to_account_info();
    let data = info.try_borrow_data()?;
    let state = StateWithExtensions::<MintState>::unpack(&data)?;
    let metadata = state.get_variable_len_extension::<TokenMetadata>()?;
    Ok(metadata.symbol)
}
