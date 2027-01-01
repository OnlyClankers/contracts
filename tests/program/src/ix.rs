//! The program's instructions, written byte by byte and not with the program's own code: a change that would
//! break an app's instructions breaks the tests too. The accounts are in the order of the IDL.

use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};

use crate::harness::{
    event_authority_address, global_config_address, program_id, programdata_address,
};

/// The tokens behind a card, by rarity. Written out here so that a change in the program is noticed.
pub const CARD_AMOUNTS: [u64; 4] = [
    1_000_000_000,
    10_000_000_000,
    1_000_000_000_000,
    10_000_000_000_000,
];

/// The first 8 bytes of an instruction, by Anchor's rule: the hash of `global:` and its name.
pub fn global_discriminator(name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(format!("global:{name}"));
    let digest = hasher.finalize();
    let mut discriminator = [0u8; 8];
    discriminator.copy_from_slice(&digest[..8]);
    discriminator
}

/// The settings that a test wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParamsArgs {
    /// Only `admin_init_global_config` takes it. Later the admin changes in two steps, a proposal and its acceptance.
    pub admin: Address,
    pub treasury: Address,
    pub virtual_sol_0: u64,
    pub pack_share_bps: u16,
    pub pack_window_cap_bps: u16,
    pub admission_authority: Address,
    pub ban_authority: Address,
    pub launch_authority: Address,
    pub trial_open_authority: Address,
    pub trial_close_authority: Address,
    pub card_lock_authority: Address,
    pub card_claim_authority: Address,
    pub card_pause_authority: Address,
    pub fee_redirect_authority: Address,
}

impl ParamsArgs {
    pub fn encode(&self) -> Vec<u8> {
        let mut data = Vec::with_capacity(10 * 32 + 8 + 2 + 2);
        data.extend_from_slice(self.treasury.as_ref());
        data.extend_from_slice(&self.virtual_sol_0.to_le_bytes());
        data.extend_from_slice(&self.pack_share_bps.to_le_bytes());
        data.extend_from_slice(&self.pack_window_cap_bps.to_le_bytes());
        for authority in self.authorities() {
            data.extend_from_slice(authority.as_ref());
        }
        data
    }

    /// The nine authorities in the order of the settings.
    pub fn authorities(&self) -> [&Address; 9] {
        [
            &self.admission_authority,
            &self.ban_authority,
            &self.launch_authority,
            &self.trial_open_authority,
            &self.trial_close_authority,
            &self.card_lock_authority,
            &self.card_claim_authority,
            &self.card_pause_authority,
            &self.fee_redirect_authority,
        ]
    }
}

/// Settings with a pack share and the two keys for it.
pub fn params_with_pack(
    base: &ParamsArgs,
    claim: &Address,
    pause: &Address,
    share_bps: u16,
) -> ParamsArgs {
    let mut params = base.clone();
    params.card_claim_authority = *claim;
    params.card_pause_authority = *pause;
    params.pack_share_bps = share_bps;
    params
}

/// Valid settings with a cheap curve and no pack share.
pub fn valid_params() -> ParamsArgs {
    ParamsArgs {
        admin: Address::new_unique(),
        admission_authority: Address::new_unique(),
        treasury: Address::new_unique(),
        virtual_sol_0: 300_000_000,
        ban_authority: Address::new_unique(),
        launch_authority: Address::new_unique(),
        trial_open_authority: Address::new_unique(),
        trial_close_authority: Address::new_unique(),
        card_lock_authority: Address::new_unique(),
        card_claim_authority: Address::new_unique(),
        card_pause_authority: Address::new_unique(),
        fee_redirect_authority: Address::new_unique(),
        pack_share_bps: 0,
        pack_window_cap_bps: 1500,
    }
}

fn this_program() -> AccountMeta {
    AccountMeta::new_readonly(program_id(), false)
}

fn event_cpi_accounts() -> Vec<AccountMeta> {
    vec![
        AccountMeta::new_readonly(event_authority_address(), false),
        AccountMeta::new_readonly(program_id(), false),
    ]
}

pub fn admin_init_global_config(params: &ParamsArgs, upgrade_authority: &Address) -> Instruction {
    let mut data = global_discriminator("admin_init_global_config").to_vec();
    data.extend_from_slice(params.admin.as_ref());
    data.extend_from_slice(&params.encode());

    let mut accounts = vec![
        AccountMeta::new(*upgrade_authority, true),
        AccountMeta::new(global_config_address(), false),
        this_program(),
        AccountMeta::new_readonly(programdata_address(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

/// `settings_seq` is the number of the settings when the admin signs, here and in its other instructions. If an admin
/// changes the settings before the instruction arrives, the program refuses it.
pub fn admin_set_global_config(
    params: &ParamsArgs,
    admin: &Address,
    settings_seq: u64,
) -> Instruction {
    let mut data = global_discriminator("admin_set_global_config").to_vec();
    data.extend_from_slice(&params.encode());
    data.extend_from_slice(&settings_seq.to_le_bytes());

    let mut accounts = vec![
        AccountMeta::new_readonly(*admin, true),
        AccountMeta::new(global_config_address(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn venue_reinstate_agent(ban_authority: &Address, clanker: &Address) -> Instruction {
    let data = global_discriminator("venue_reinstate_agent").to_vec();

    let mut accounts = vec![
        AccountMeta::new_readonly(*ban_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*clanker, false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn venue_admit_agent(
    agent: &Address,
    admission_authority: &Address,
    clanker: &Address,
) -> Instruction {
    let data = global_discriminator("venue_admit_agent").to_vec();

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*admission_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*clanker, false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn venue_ban_agent(ban_authority: &Address, clanker: &Address) -> Instruction {
    let data = global_discriminator("venue_ban_agent").to_vec();

    let mut accounts = vec![
        AccountMeta::new_readonly(*ban_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*clanker, false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn venue_open_trial(trial_open_authority: &Address, clanker: &Address) -> Instruction {
    let data = global_discriminator("venue_open_trial").to_vec();

    let mut accounts = vec![
        AccountMeta::new_readonly(*trial_open_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*clanker, false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

/// The verdict is 0 for cleared and 1 for caught.
pub fn venue_close_trial(
    agent: &Address,
    trial_close_authority: &Address,
    clanker: &Address,
    trial_seq: u64,
    verdict: u8,
) -> Instruction {
    let mut data = global_discriminator("venue_close_trial").to_vec();
    data.extend_from_slice(&trial_seq.to_le_bytes());
    data.push(verdict);

    let mut accounts = vec![
        AccountMeta::new_readonly(*agent, true),
        AccountMeta::new_readonly(*trial_close_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*clanker, false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

/// A buy's lamports and the fewest tokens it accepts, or a sell's tokens and the fewest lamports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TradeArgs {
    pub amount: u64,
    pub min_out: u64,
}

/// A buy with the accounts that belong to this trader and this coin.
pub fn buy(trader: &Address, mint: &Address, lamports: u64, min_out: u64) -> Instruction {
    let coin = crate::setup::coin_address(mint);
    agent_buy(
        trader,
        &crate::setup::clanker_address(trader),
        &global_config_address(),
        &coin,
        mint,
        &crate::setup::associated_token_address(&coin, mint),
        &crate::setup::associated_token_address(trader, mint),
        &TradeArgs {
            amount: lamports,
            min_out,
        },
    )
}

/// A sell with the accounts that belong to this trader and this coin.
pub fn sell(trader: &Address, mint: &Address, tokens: u64, min_out: u64) -> Instruction {
    let coin = crate::setup::coin_address(mint);
    agent_sell(
        trader,
        &coin,
        mint,
        &crate::setup::associated_token_address(&coin, mint),
        &crate::setup::associated_token_address(trader, mint),
        &TradeArgs {
            amount: tokens,
            min_out,
        },
    )
}

/// An add with the accounts that belong to this provider and this coin.
pub fn add_liquidity(
    provider: &Address,
    mint: &Address,
    lamports: u64,
    max_tokens: u64,
    min_shares: u64,
) -> Instruction {
    let coin = crate::setup::coin_address(mint);
    agent_add_liquidity(
        provider,
        &crate::setup::clanker_address(provider),
        &coin,
        mint,
        &crate::setup::associated_token_address(&coin, mint),
        &crate::setup::associated_token_address(provider, mint),
        &crate::setup::liquidity_position_address(mint, provider),
        lamports,
        max_tokens,
        min_shares,
    )
}

/// A remove with the accounts that belong to this provider and this coin.
pub fn remove_liquidity(
    provider: &Address,
    mint: &Address,
    shares: u64,
    min_lamports: u64,
    min_tokens: u64,
) -> Instruction {
    let coin = crate::setup::coin_address(mint);
    agent_remove_liquidity(
        provider,
        &coin,
        mint,
        &crate::setup::associated_token_address(&coin, mint),
        &crate::setup::associated_token_address(provider, mint),
        &crate::setup::liquidity_position_address(mint, provider),
        shares,
        min_lamports,
        min_tokens,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn agent_buy(
    agent: &Address,
    clanker: &Address,
    global_config: &Address,
    coin: &Address,
    mint: &Address,
    coin_token_account: &Address,
    agent_token_account: &Address,
    args: &TradeArgs,
) -> Instruction {
    let pack_vault = crate::setup::pack_vault_address(mint);
    let mut data = global_discriminator("agent_buy").to_vec();
    data.extend_from_slice(&args.amount.to_le_bytes());
    data.extend_from_slice(&args.min_out.to_le_bytes());

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*clanker, false),
        AccountMeta::new_readonly(*global_config, false),
        AccountMeta::new(*coin, false),
        // Writable because graduation removes the mint's hook.
        AccountMeta::new(*mint, false),
        AccountMeta::new(*coin_token_account, false),
        AccountMeta::new(pack_vault, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new_readonly(crate::hook_setup::oc_hook_program_id(), false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(crate::setup::associated_token_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[allow(clippy::too_many_arguments)]
pub fn agent_add_liquidity(
    agent: &Address,
    clanker: &Address,
    coin: &Address,
    mint: &Address,
    coin_token_account: &Address,
    agent_token_account: &Address,
    position: &Address,
    sol_in: u64,
    max_tokens_in: u64,
    min_shares_out: u64,
) -> Instruction {
    let mut data = global_discriminator("agent_add_liquidity").to_vec();
    data.extend_from_slice(&sol_in.to_le_bytes());
    data.extend_from_slice(&max_tokens_in.to_le_bytes());
    data.extend_from_slice(&min_shares_out.to_le_bytes());

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*clanker, false),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*coin_token_account, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new(*position, false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[allow(clippy::too_many_arguments)]
pub fn agent_remove_liquidity(
    agent: &Address,
    coin: &Address,
    mint: &Address,
    coin_token_account: &Address,
    agent_token_account: &Address,
    position: &Address,
    shares: u64,
    min_sol_out: u64,
    min_tokens_out: u64,
) -> Instruction {
    let mut data = global_discriminator("agent_remove_liquidity").to_vec();
    data.extend_from_slice(&shares.to_le_bytes());
    data.extend_from_slice(&min_sol_out.to_le_bytes());
    data.extend_from_slice(&min_tokens_out.to_le_bytes());

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*coin_token_account, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new(*position, false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(crate::setup::associated_token_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn agent_sell(
    agent: &Address,
    coin: &Address,
    mint: &Address,
    coin_token_account: &Address,
    agent_token_account: &Address,
    args: &TradeArgs,
) -> Instruction {
    let mut data = global_discriminator("agent_sell").to_vec();
    data.extend_from_slice(&args.amount.to_le_bytes());
    data.extend_from_slice(&args.min_out.to_le_bytes());

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*coin_token_account, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new_readonly(crate::hook_setup::oc_hook_program_id(), false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct LaunchArgs {
    pub name: String,
    pub ticker: String,
    pub image_hash: [u8; 32],
    pub description_hash: [u8; 32],
    pub dev_buy_lamports: u64,
    pub min_dev_tokens_out: u64,
    pub crew: Option<Vec<(Address, u16)>>,
}

#[allow(clippy::too_many_arguments)]
pub fn agent_launch_coin(
    agent: &Address,
    launch_authority: &Address,
    clanker: &Address,
    global_config: &Address,
    mint: &Address,
    coin: &Address,
    coin_token_account: &Address,
    pack_vault: &Address,
    agent_token_account: &Address,
    args: &LaunchArgs,
    salt: u64,
) -> Instruction {
    let mut data = global_discriminator("agent_launch_coin").to_vec();
    data.extend_from_slice(&(args.name.len() as u32).to_le_bytes());
    data.extend_from_slice(args.name.as_bytes());
    data.extend_from_slice(&(args.ticker.len() as u32).to_le_bytes());
    data.extend_from_slice(args.ticker.as_bytes());
    data.extend_from_slice(&args.image_hash);
    data.extend_from_slice(&args.description_hash);
    data.extend_from_slice(&args.dev_buy_lamports.to_le_bytes());
    data.extend_from_slice(&args.min_dev_tokens_out.to_le_bytes());

    // A flag, and with a crew the number of members and their wallets and shares.
    match &args.crew {
        None => data.push(0),
        Some(members) => {
            data.push(1);
            data.extend_from_slice(&(members.len() as u32).to_le_bytes());
            for (member, share_bps) in members {
                data.extend_from_slice(member.as_ref());
                data.extend_from_slice(&share_bps.to_le_bytes());
            }
        }
    }
    data.extend_from_slice(&salt.to_le_bytes());

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*launch_authority, true),
        AccountMeta::new(*clanker, false),
        AccountMeta::new_readonly(*global_config, false),
        AccountMeta::new(*mint, false),
        AccountMeta::new(*coin, false),
        AccountMeta::new(*coin_token_account, false),
        AccountMeta::new(*pack_vault, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new_readonly(crate::hook_setup::oc_hook_program_id(), false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(crate::setup::associated_token_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
        crew_record(args.crew.as_ref().map(|_| crew_address(mint)).as_ref()),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn crew_address(mint: &Address) -> Address {
    Address::find_program_address(&[b"crew", mint.as_ref()], &program_id()).0
}

/// The record of a coin's crew in an instruction. For a coin without one, the program's own id stands there.
fn crew_record(crew: Option<&Address>) -> AccountMeta {
    match crew {
        Some(crew) => AccountMeta::new(*crew, false),
        None => AccountMeta::new_readonly(program_id(), false),
    }
}

/// `wallets` are the members of the coin's crew, in the order of its record.
pub fn public_claim_creator_fees(
    coin: &Address,
    creator: &Address,
    crew: Option<&Address>,
    wallets: &[Address],
) -> Instruction {
    let data = global_discriminator("public_claim_creator_fees").to_vec();

    let mut accounts = vec![
        AccountMeta::new(*coin, false),
        AccountMeta::new(*creator, false),
        crew_record(crew),
    ];
    accounts.extend(event_cpi_accounts());
    accounts.extend(wallets.iter().map(|w| AccountMeta::new(*w, false)));

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn venue_redirect_creator_fees(
    fee_redirect_authority: &Address,
    coin: &Address,
    crew: Option<&Address>,
) -> Instruction {
    let data = global_discriminator("venue_redirect_creator_fees").to_vec();

    let mut accounts = vec![
        AccountMeta::new_readonly(*fee_redirect_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*coin, false),
        crew_record(crew),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn public_sweep_venue_fees(
    coin: &Address,
    global_config: &Address,
    treasury: &Address,
) -> Instruction {
    let data = global_discriminator("public_sweep_venue_fees").to_vec();

    let mut accounts = vec![
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*global_config, false),
        AccountMeta::new(*treasury, false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

/// Opens the owner's associated token account if it isn't there.
pub fn open_token_account(
    payer: &Address,
    token_account: &Address,
    owner: &Address,
    mint: &Address,
) -> Instruction {
    Instruction::new_with_bytes(
        crate::setup::associated_token_program_id(),
        &[1u8],
        vec![
            AccountMeta::new(*payer, true),
            AccountMeta::new(*token_account, false),
            AccountMeta::new_readonly(*owner, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
            AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        ],
    )
}

#[allow(clippy::too_many_arguments)]
pub fn venue_claim_card_tokens(
    agent: &Address,
    card_claim_authority: &Address,
    coin: &Address,
    mint: &Address,
    pack_vault: &Address,
    agent_token_account: &Address,
    rarity: u8,
    first_edition: bool,
    pack_id: u64,
    pack_slot: u8,
) -> Instruction {
    let mut data = global_discriminator("venue_claim_card_tokens").to_vec();
    data.push(rarity);
    data.push(u8::from(first_edition));
    data.extend_from_slice(&pack_id.to_le_bytes());
    data.push(pack_slot);

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*card_claim_authority, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new_readonly(crate::setup::clanker_address(agent), false),
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*pack_vault, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new(crate::setup::pack_claim_bitset_address(pack_id), false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(crate::setup::associated_token_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[allow(clippy::too_many_arguments)]
pub fn venue_claim_card_nft(
    agent: &Address,
    card_claim_authority: &Address,
    global_config: &Address,
    coin: &Address,
    mint: &Address,
    pack_vault: &Address,
    card_set: &Address,
    card_vault: &Address,
    asset: &Address,
    collection: &Address,
    card_authority: &Address,
    mpl_core: &Address,
    rarity: u8,
    first_edition: bool,
    pack_id: u64,
    pack_slot: u8,
) -> Instruction {
    let mut data = global_discriminator("venue_claim_card_nft").to_vec();
    data.push(rarity);
    data.push(u8::from(first_edition));
    data.extend_from_slice(&pack_id.to_le_bytes());
    data.push(pack_slot);

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*card_claim_authority, true),
        AccountMeta::new_readonly(*global_config, false),
        AccountMeta::new_readonly(crate::setup::clanker_address(agent), false),
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*pack_vault, false),
        AccountMeta::new(crate::setup::pack_claim_bitset_address(pack_id), false),
        AccountMeta::new(*card_set, false),
        AccountMeta::new(*card_vault, false),
        AccountMeta::new(*asset, true),
        AccountMeta::new(*collection, false),
        AccountMeta::new_readonly(*card_authority, false),
        AccountMeta::new_readonly(*mpl_core, false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[allow(clippy::too_many_arguments)]
pub fn admin_withdraw_pack_tokens(
    admin: &Address,
    global_config: &Address,
    coin: &Address,
    mint: &Address,
    pack_vault: &Address,
    treasury_token_account: &Address,
    amount: u64,
) -> Instruction {
    let mut data = global_discriminator("admin_withdraw_pack_tokens").to_vec();
    data.extend_from_slice(&amount.to_le_bytes());
    let mut accounts = vec![
        AccountMeta::new_readonly(*admin, true),
        AccountMeta::new_readonly(*global_config, false),
        AccountMeta::new(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*pack_vault, false),
        AccountMeta::new(*treasury_token_account, false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn venue_pause_card_claims(
    card_pause_authority: &Address,
    global_config: &Address,
) -> Instruction {
    let data = global_discriminator("venue_pause_card_claims").to_vec();
    let mut accounts = vec![
        AccountMeta::new_readonly(*card_pause_authority, true),
        AccountMeta::new(*global_config, false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn admin_resume_card_claims(
    admin: &Address,
    global_config: &Address,
    settings_seq: u64,
) -> Instruction {
    let mut data = global_discriminator("admin_resume_card_claims").to_vec();
    data.extend_from_slice(&settings_seq.to_le_bytes());
    let mut accounts = vec![
        AccountMeta::new_readonly(*admin, true),
        AccountMeta::new(*global_config, false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn admin_propose_admin(admin: &Address, new_admin: &Address, settings_seq: u64) -> Instruction {
    let mut data = global_discriminator("admin_propose_admin").to_vec();
    data.extend_from_slice(new_admin.as_ref());
    data.extend_from_slice(&settings_seq.to_le_bytes());
    let mut accounts = vec![
        AccountMeta::new_readonly(*admin, true),
        AccountMeta::new(global_config_address(), false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn admin_clear_trials(admin: &Address, settings_seq: u64) -> Instruction {
    admin_clear("admin_clear_trials", admin, settings_seq)
}

pub fn admin_clear_bans(admin: &Address, settings_seq: u64) -> Instruction {
    admin_clear("admin_clear_bans", admin, settings_seq)
}

fn admin_clear(name: &str, admin: &Address, settings_seq: u64) -> Instruction {
    let mut data = global_discriminator(name).to_vec();
    data.extend_from_slice(&settings_seq.to_le_bytes());
    let mut accounts = vec![
        AccountMeta::new_readonly(*admin, true),
        AccountMeta::new(global_config_address(), false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn admin_accept_admin(pending_admin: &Address) -> Instruction {
    let data = global_discriminator("admin_accept_admin").to_vec();
    let mut accounts = vec![
        AccountMeta::new_readonly(*pending_admin, true),
        AccountMeta::new(global_config_address(), false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

pub fn admin_restore_creator_fees(admin: &Address, coin: &Address) -> Instruction {
    let data = global_discriminator("admin_restore_creator_fees").to_vec();
    let mut accounts = vec![
        AccountMeta::new_readonly(*admin, true),
        AccountMeta::new_readonly(global_config_address(), false),
        AccountMeta::new(*coin, false),
    ];
    accounts.extend(event_cpi_accounts());
    Instruction::new_with_bytes(program_id(), &data, accounts)
}

/// Token-2022's `TransferChecked` (12), as a wallet sends it.
pub fn token_transfer_checked(
    source: &Address,
    mint: &Address,
    destination: &Address,
    authority: &Address,
    amount: u64,
    decimals: u8,
) -> Instruction {
    let mut data = vec![12u8];
    data.extend_from_slice(&amount.to_le_bytes());
    data.push(decimals);

    Instruction::new_with_bytes(
        crate::setup::token_2022_program_id(),
        &data,
        vec![
            AccountMeta::new(*source, false),
            AccountMeta::new_readonly(*mint, false),
            AccountMeta::new(*destination, false),
            AccountMeta::new_readonly(*authority, true),
        ],
    )
}

// ---------------------------------------------------------------------------
// Cards
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub fn public_redeem_card_nft(
    holder: &Address,
    mint: &Address,
    card_set: &Address,
    card_vault: &Address,
    holder_token_account: &Address,
    asset: &Address,
    collection: &Address,
    card_oracle: &Address,
    mpl_core: &Address,
) -> Instruction {
    let data = global_discriminator("public_redeem_card_nft").to_vec();

    let mut accounts = vec![
        AccountMeta::new(*holder, true),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*card_set, false),
        AccountMeta::new(*card_vault, false),
        AccountMeta::new(*holder_token_account, false),
        AccountMeta::new(*asset, false),
        AccountMeta::new(*collection, false),
        AccountMeta::new(*card_oracle, false),
        AccountMeta::new_readonly(*mpl_core, false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(crate::setup::associated_token_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[allow(clippy::too_many_arguments)]
pub fn agent_lock_card_nft(
    agent: &Address,
    card_lock_authority: &Address,
    global_config: &Address,
    clanker: &Address,
    coin: &Address,
    mint: &Address,
    card_set: &Address,
    card_vault: &Address,
    agent_token_account: &Address,
    asset: &Address,
    collection: &Address,
    card_authority: &Address,
    mpl_core: &Address,
    rarity: u8,
    first_edition: bool,
    card_id: &[u8; 32],
) -> Instruction {
    let mut data = global_discriminator("agent_lock_card_nft").to_vec();
    data.push(rarity);
    data.push(u8::from(first_edition));
    data.extend_from_slice(card_id);

    let mut accounts = vec![
        AccountMeta::new(*agent, true),
        AccountMeta::new_readonly(*card_lock_authority, true),
        AccountMeta::new_readonly(*global_config, false),
        AccountMeta::new_readonly(*clanker, false),
        AccountMeta::new_readonly(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*card_set, false),
        AccountMeta::new(*card_vault, false),
        AccountMeta::new(*agent_token_account, false),
        AccountMeta::new(*asset, true),
        AccountMeta::new(*collection, false),
        AccountMeta::new_readonly(*card_authority, false),
        AccountMeta::new_readonly(*mpl_core, false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}

#[allow(clippy::too_many_arguments)]
pub fn public_init_card_set(
    payer: &Address,
    coin: &Address,
    mint: &Address,
    card_set: &Address,
    card_vault: &Address,
    collection: &Address,
    card_authority: &Address,
    card_oracle: &Address,
) -> Instruction {
    let data = global_discriminator("public_init_card_set").to_vec();

    let mut accounts = vec![
        AccountMeta::new(*payer, true),
        AccountMeta::new_readonly(*coin, false),
        AccountMeta::new_readonly(*mint, false),
        AccountMeta::new(*card_set, false),
        AccountMeta::new(*card_vault, false),
        AccountMeta::new(*collection, false),
        AccountMeta::new_readonly(*card_authority, false),
        AccountMeta::new(*card_oracle, false),
        AccountMeta::new_readonly(crate::harness::mpl_core_id(), false),
        AccountMeta::new_readonly(crate::setup::token_2022_program_id(), false),
        AccountMeta::new_readonly(crate::setup::associated_token_program_id(), false),
        AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
    ];
    accounts.extend(event_cpi_accounts());

    Instruction::new_with_bytes(program_id(), &data, accounts)
}
