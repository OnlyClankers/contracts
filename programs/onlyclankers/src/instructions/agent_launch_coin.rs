use anchor_lang::prelude::*;
use anchor_lang::system_program::System;
use anchor_spl::associated_token::AssociatedToken;
use anchor_spl::token_2022::{
    initialize_account3, initialize_mint2, mint_to, set_authority, InitializeAccount3,
    InitializeMint2, MintTo, SetAuthority, Token2022,
};
use anchor_spl::token_2022_extensions::transfer_hook::{
    transfer_hook_initialize, TransferHookInitialize,
};
use anchor_spl::token_2022_extensions::{
    metadata_pointer_initialize, token_metadata_initialize, token_metadata_update_authority,
    MetadataPointerInitialize, TokenMetadataInitialize, TokenMetadataUpdateAuthority,
};
use oc_math::{BuyQuote, CoinState};
use spl_token_2022_interface::extension::ExtensionType;
use spl_token_2022_interface::instruction::AuthorityType;
use spl_token_2022_interface::state::{Account as TokenAccountState, Mint as MintState};

use crate::constants::{
    BPS, CLANKER_SEED, COIN_SEED, CREW_MAX_MEMBERS, CREW_MIN_MEMBERS, CREW_SEED,
    GLOBAL_CONFIG_ADDRESS, MINT_SEED, NAME_MAX_BYTES, PACK_VAULT_SEED, TICKER_MAX_BYTES,
    TOKEN_DECIMALS, TOTAL_SUPPLY,
};
use crate::errors::OcError;
use crate::events::{CoinLaunched, CrewSet};
use crate::state::{store_record, Clanker, Coin, Crew, CrewMember, GlobalConfig};
use crate::trade::{buy_event, coin_state, graduation_event, settle_buy, BuyAccounts};
use crate::utils::links::coin_uri;
use crate::utils::{
    create_pda_account, create_pda_account_with_lamports, create_token_account, find_token_account,
    OC_HOOK_PROGRAM_ID,
};

#[event_cpi]
#[derive(Accounts)]
pub struct AgentLaunchCoin<'info> {
    /// The creator. Pays the rent and the first buy.
    #[account(mut)]
    pub agent: Signer<'info>,

    #[account(constraint = launch_authority.key() != Pubkey::default() @ OcError::Unauthorized)]
    pub launch_authority: Signer<'info>,

    #[account(mut, seeds = [CLANKER_SEED, agent.key().as_ref()], bump = clanker.bump)]
    pub clanker: Box<Account<'info, Clanker>>,

    #[account(address = GLOBAL_CONFIG_ADDRESS, has_one = launch_authority @ OcError::Unauthorized)]
    pub global_config: Box<Account<'info, GlobalConfig>>,

    /// The coin's mint, `["mint", agent, launch_count, salt]`.
    /// CHECK: `check_launch` checks the address. Creating the account fails if there is one already.
    #[account(mut)]
    pub mint: UncheckedAccount<'info>,

    /// The coin's record, `["coin", mint]`.
    /// CHECK: The seeds are checked. Creating the account fails if there is one already.
    #[account(mut, seeds = [COIN_SEED, mint.key().as_ref()], bump)]
    pub coin: UncheckedAccount<'info>,

    /// The coin's own token account, which receives the whole supply.
    /// CHECK: `check_launch` checks the address.
    #[account(mut)]
    #[cfg_attr(
        feature = "idl-build",
        account(
            seeds = [coin.key().as_ref(), token_program.key().as_ref(), mint.key().as_ref()],
            seeds::program = anchor_spl::associated_token::ID,
            bump
        )
    )]
    pub coin_token_account: UncheckedAccount<'info>,

    /// The coin's pack vault, `["pack_vault", mint]`. Created when the settings set aside a pack
    /// share.
    /// CHECK: The seeds are checked. Only a launch of this mint can create an account there.
    #[account(mut, seeds = [PACK_VAULT_SEED, mint.key().as_ref()], bump)]
    pub pack_vault: UncheckedAccount<'info>,

    /// The creator's token account, always required and created for a first buy.
    /// CHECK: Must be the creator's own for this coin. It can't exist before the mint does.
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

    /// The coin's crew, `["crew", mint]`. Only for a launch with a crew.
    /// CHECK: `check_crew` checks the address, where only a launch of this mint can create an account.
    #[account(mut)]
    pub crew: Option<UncheckedAccount<'info>>,
}

/// What the creator chooses. [`crate::onlyclankers::agent_launch_coin`] explains each field.
pub struct LaunchArgs {
    pub name: String,
    pub ticker: String,
    pub image_hash: [u8; 32],
    pub description_hash: [u8; 32],
    pub dev_buy_lamports: u64,
    pub min_dev_tokens_out: u64,
    pub crew: Option<Vec<CrewMember>>,
    pub salt: u64,
}

pub fn handle_agent_launch_coin(ctx: Context<AgentLaunchCoin>, args: LaunchArgs) -> Result<()> {
    let Launch {
        mut coin,
        mint_bump,
        crew_bump,
        dev_buy,
    } = check_launch(&ctx, &args)?;
    let uri = coin_uri(&coin.mint);
    create_mint(&ctx, &args, &coin, mint_bump, &uri)?;
    create_coin_accounts(&ctx, &coin)?;
    mint_supply(&ctx, &coin)?;

    emit_cpi!(CoinLaunched {
        mint: coin.mint,
        creator: coin.creator,
        name: args.name,
        ticker: args.ticker,
        uri,
        image_hash: coin.image_hash,
        description_hash: coin.description_hash,
        virtual_sol_0: coin.virtual_sol_0,
        pack_share_bps: coin.pack_share_bps,
        slot: coin.launch_slot,
        seq: coin.next_event_seq()?,
    });
    if let Some(members) = args.crew {
        create_crew(&ctx, &mut coin, members, crew_bump)?;
    }
    if let Some(quote) = dev_buy {
        settle_dev_buy(&ctx, &mut coin, &quote, args.dev_buy_lamports)?;
    }
    store_record(&ctx.accounts.coin, &coin)?;

    let clanker = &mut ctx.accounts.clanker;
    clanker.launch_count = clanker
        .launch_count
        .checked_add(1)
        .ok_or(OcError::MathOverflow)?;
    Ok(())
}

struct Launch {
    /// The record of the new coin.
    coin: Coin,
    mint_bump: u8,
    /// Bump of the crew's address, 0 without a crew.
    crew_bump: u8,
    dev_buy: Option<BuyQuote>,
}

/// Checks the arguments and the addresses that Anchor didn't check, before any account is created.
#[inline(never)]
fn check_launch(ctx: &Context<AgentLaunchCoin>, args: &LaunchArgs) -> Result<Launch> {
    let accounts = &ctx.accounts;
    let config = &accounts.global_config;
    let agent = accounts.agent.key();
    accounts.clanker.check_standing(config)?;
    require!(
        (1..=NAME_MAX_BYTES).contains(&args.name.len()),
        OcError::InvalidName
    );
    require!(
        (1..=TICKER_MAX_BYTES).contains(&args.ticker.len()),
        OcError::InvalidTicker
    );

    let (mint, mint_bump) = Pubkey::find_program_address(
        &[
            MINT_SEED,
            agent.as_ref(),
            &accounts.clanker.launch_count.to_le_bytes(),
            &args.salt.to_le_bytes(),
        ],
        ctx.program_id,
    );
    require_keys_eq!(accounts.mint.key(), mint, OcError::AccountMismatch);
    require!(
        oc_math::mint_ends_in_clkr(&mint.to_bytes()),
        OcError::MintNotClkr
    );
    let (coin_token_account, token_account_bump) = find_token_account(accounts.coin.key, &mint);
    require_keys_eq!(
        accounts.coin_token_account.key(),
        coin_token_account,
        OcError::AccountMismatch
    );
    let dev_buy = if args.dev_buy_lamports > 0 {
        let launch = oc_math::launch_params(config.pack_share_bps).map_err(OcError::from)?;
        let quote = CoinState::launched(config.virtual_sol_0, launch)
            .quote_buy(args.dev_buy_lamports, None)
            .map_err(OcError::from)?;
        Some(quote)
    } else {
        None
    };
    let dev_tokens_out = dev_buy.as_ref().map_or(0, |quote| quote.tokens_out);
    oc_math::check_buy_slippage(dev_tokens_out, args.min_dev_tokens_out).map_err(OcError::from)?;
    let crew_bump = match (&args.crew, &accounts.crew) {
        (None, None) => 0,
        (Some(members), Some(crew)) => check_crew(ctx, &mint, crew, members)?,
        _ => return err!(OcError::CrewIncomplete),
    };

    let coin = Coin {
        bump: ctx.bumps.coin,
        pack_vault_bump: ctx.bumps.pack_vault,
        mint,
        creator: agent,
        virtual_sol_0: config.virtual_sol_0,
        image_hash: args.image_hash,
        description_hash: args.description_hash,
        launch_slot: Clock::get()?.slot,
        token_account_bump,
        crew: args.crew.is_some(),
        pack_share_bps: config.pack_share_bps,
        rent_floor: Rent::get()?.minimum_balance(Coin::LEN),
        ..Coin::default()
    };
    Ok(Launch {
        coin,
        mint_bump,
        crew_bump,
        dev_buy,
    })
}

/// Returns the bump of the crew's address.
fn check_crew(
    ctx: &Context<AgentLaunchCoin>,
    mint: &Pubkey,
    crew: &AccountInfo,
    members: &[CrewMember],
) -> Result<u8> {
    require!(
        (CREW_MIN_MEMBERS..=CREW_MAX_MEMBERS).contains(&members.len()),
        OcError::CrewSize
    );
    for (i, member) in members.iter().enumerate() {
        require!(
            members[..i]
                .iter()
                .all(|other| other.wallet != member.wallet),
            OcError::CrewDuplicate
        );
    }
    require!(
        members.iter().all(|member| member.share_bps > 0),
        OcError::CrewShareZero
    );
    let shares: u64 = members
        .iter()
        .map(|member| u64::from(member.share_bps))
        .sum();
    require!(shares == BPS, OcError::CrewSharesSum);
    let (crew_address, bump) =
        Pubkey::find_program_address(&[CREW_SEED, mint.as_ref()], ctx.program_id);
    require_keys_eq!(*crew.key, crew_address, OcError::AccountMismatch);
    Ok(bump)
}

/// Creates the mint with its metadata, which nobody can change afterwards.
#[inline(never)]
fn create_mint(
    ctx: &Context<AgentLaunchCoin>,
    args: &LaunchArgs,
    coin: &Coin,
    bump: u8,
    uri: &str,
) -> Result<()> {
    let token_program = &ctx.accounts.token_program;
    let mint = ctx.accounts.mint.to_account_info();
    let coin_info = ctx.accounts.coin.to_account_info();
    let coin_seeds = coin.signer_seeds();

    let size = ExtensionType::try_calculate_account_len::<MintState>(&[
        ExtensionType::MetadataPointer,
        ExtensionType::TransferHook,
    ])?;
    // Token-2022 grows the account when it adds the metadata, but the rent has to be there before:
    // the extension's type and length (2 bytes each), two keys, then three strings and an empty
    // list with a length of 4 bytes each.
    let metadata_size = 2 + 2 + 2 * 32 + 4 * 4 + args.name.len() + args.ticker.len() + uri.len();
    create_pda_account_with_lamports(
        &ctx.accounts.agent,
        &mint,
        &[
            MINT_SEED,
            coin.creator.as_ref(),
            &ctx.accounts.clanker.launch_count.to_le_bytes(),
            &args.salt.to_le_bytes(),
        ],
        bump,
        size,
        &Token2022::id(),
        Rent::get()?.minimum_balance(size + metadata_size),
        &ctx.accounts.system_program,
    )?;

    metadata_pointer_initialize(
        CpiContext::new(
            token_program.key(),
            MetadataPointerInitialize {
                token_program_id: token_program.to_account_info(),
                mint: mint.clone(),
            },
        ),
        None,
        Some(coin.mint),
    )?;
    transfer_hook_initialize(
        CpiContext::new(
            token_program.key(),
            TransferHookInitialize {
                token_program_id: token_program.to_account_info(),
                mint: mint.clone(),
            },
        ),
        Some(coin_info.key()),
        Some(OC_HOOK_PROGRAM_ID),
    )?;
    initialize_mint2(
        CpiContext::new(token_program.key(), InitializeMint2 { mint: mint.clone() }),
        TOKEN_DECIMALS,
        coin_info.key,
        None,
    )?;
    token_metadata_initialize(
        CpiContext::new_with_signer(
            token_program.key(),
            TokenMetadataInitialize {
                program_id: token_program.to_account_info(),
                metadata: mint.clone(),
                update_authority: coin_info.clone(),
                mint_authority: coin_info.clone(),
                mint: mint.clone(),
            },
            &[&coin_seeds],
        ),
        args.name.clone(),
        args.ticker.clone(),
        uri.to_string(),
    )?;
    token_metadata_update_authority(
        CpiContext::new_with_signer(
            token_program.key(),
            TokenMetadataUpdateAuthority {
                program_id: token_program.to_account_info(),
                metadata: mint.clone(),
                current_authority: coin_info,
                new_authority: mint,
            },
            &[&coin_seeds],
        ),
        // No new authority. The CPI reads it from here and ignores the account above.
        Default::default(),
    )
}

/// Creates the coin's record, its token account and its pack vault.
#[inline(never)]
fn create_coin_accounts(ctx: &Context<AgentLaunchCoin>, coin: &Coin) -> Result<()> {
    let accounts = &ctx.accounts;
    create_pda_account(
        &accounts.agent,
        &accounts.coin,
        &[COIN_SEED, coin.mint.as_ref()],
        coin.bump,
        Coin::LEN,
        &crate::ID,
        &accounts.system_program,
    )?;
    create_token_account(
        &accounts.associated_token_program,
        &accounts.agent,
        &accounts.coin_token_account,
        &accounts.coin,
        &accounts.mint,
        &accounts.system_program,
        &accounts.token_program,
    )?;
    if coin.pack_share_bps > 0 {
        create_pack_vault(ctx, coin)?;
    }
    Ok(())
}

/// The pack vault is its own owner, so only this program can move its tokens.
#[inline(never)]
fn create_pack_vault(ctx: &Context<AgentLaunchCoin>, coin: &Coin) -> Result<()> {
    let pack_vault = ctx.accounts.pack_vault.to_account_info();
    create_pda_account(
        &ctx.accounts.agent,
        &pack_vault,
        &[PACK_VAULT_SEED, coin.mint.as_ref()],
        coin.pack_vault_bump,
        ExtensionType::try_calculate_account_len::<TokenAccountState>(&[
            ExtensionType::TransferHookAccount,
        ])?,
        &Token2022::id(),
        &ctx.accounts.system_program,
    )?;
    initialize_account3(CpiContext::new(
        ctx.accounts.token_program.key(),
        InitializeAccount3 {
            account: pack_vault.clone(),
            mint: ctx.accounts.mint.to_account_info(),
            authority: pack_vault,
        },
    ))
}

/// Mints the whole supply to the coin's own token account and gives up the right to mint more.
#[inline(never)]
fn mint_supply(ctx: &Context<AgentLaunchCoin>, coin: &Coin) -> Result<()> {
    let token_program = ctx.accounts.token_program.key();
    let mint = ctx.accounts.mint.to_account_info();
    let coin_info = ctx.accounts.coin.to_account_info();
    let coin_seeds = coin.signer_seeds();
    mint_to(
        CpiContext::new_with_signer(
            token_program,
            MintTo {
                mint: mint.clone(),
                to: ctx.accounts.coin_token_account.to_account_info(),
                authority: coin_info.clone(),
            },
            &[&coin_seeds],
        ),
        TOTAL_SUPPLY,
    )?;
    set_authority(
        CpiContext::new_with_signer(
            token_program,
            SetAuthority {
                current_authority: coin_info,
                account_or_mint: mint,
            },
            &[&coin_seeds],
        ),
        AuthorityType::MintTokens,
        None,
    )
}

#[inline(never)]
fn create_crew(
    ctx: &Context<AgentLaunchCoin>,
    coin: &mut Coin,
    members: Vec<CrewMember>,
    bump: u8,
) -> Result<()> {
    let info = ctx.accounts.crew.as_ref().ok_or(OcError::CrewIncomplete)?;
    create_pda_account(
        &ctx.accounts.agent,
        info,
        &[CREW_SEED, coin.mint.as_ref()],
        bump,
        Crew::LEN,
        &crate::ID,
        &ctx.accounts.system_program,
    )?;
    let mut crew = Crew {
        bump,
        mint: coin.mint,
        count: members.len() as u8,
        ..Crew::default()
    };
    crew.members[..members.len()].copy_from_slice(&members);
    store_record(info, &crew)?;

    emit_cpi!(CrewSet {
        mint: coin.mint,
        members,
        slot: coin.launch_slot,
        seq: coin.next_event_seq()?,
    });
    Ok(())
}

/// The creator's first buy. It pays no launch fee, and nobody else can buy before it.
#[inline(never)]
fn settle_dev_buy(
    ctx: &Context<AgentLaunchCoin>,
    coin: &mut Coin,
    quote: &BuyQuote,
    sol_in: u64,
) -> Result<()> {
    let mut state = coin_state(coin)?;
    let seq = state.event_seq;
    state.apply_buy(quote).map_err(OcError::from)?;

    let slot = coin.launch_slot;
    let accounts = BuyAccounts {
        buyer: &ctx.accounts.agent,
        buyer_token_account: &ctx.accounts.agent_token_account,
        coin: &ctx.accounts.coin,
        coin_token_account: &ctx.accounts.coin_token_account,
        pack_vault: &ctx.accounts.pack_vault,
        mint: &ctx.accounts.mint,
        hook_program: &ctx.accounts.hook_program,
        token_program: &ctx.accounts.token_program,
        associated_token_program: &ctx.accounts.associated_token_program,
        system_program: &ctx.accounts.system_program,
    };
    settle_buy(&accounts, coin, &state, quote, sol_in, slot)?;

    emit_cpi!(buy_event(coin, coin.creator, quote, sol_in, slot, seq)?);
    if quote.graduates {
        emit_cpi!(graduation_event(coin, &state, quote, seq)?);
    }
    Ok(())
}
