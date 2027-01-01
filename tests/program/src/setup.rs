//! Reads the program's accounts, and writes some of them (`inject_…`) without the instruction that would create
//! them, so that a test can start in any state. `fixture` sets up the program with the real instruction.

use litesvm::LiteSVM;
use oc_math::{CoinState, Phase};
use sha2::{Digest, Sha256};
use solana_account::Account;
use solana_address::Address;
use solana_keypair::{Keypair, Signer};

use crate::harness::{global_config_address, program_id, send, setup, TestEnv};
use crate::ix::{admin_init_global_config, valid_params, ParamsArgs};

pub const TOKEN_DECIMALS: u8 = 6;
/// The length of a Token-2022 account without extensions.
pub const TOKEN_ACCOUNT_LEN: usize = 165;
/// The size of a token account for a coin: 170 bytes, and 5 for the hook's extension.
pub const COIN_TOKEN_ACCOUNT_LEN: usize = 175;
/// The length of a Token-2022 mint without extensions.
pub const MINT_LEN: usize = 82;
// The sizes of the program's accounts, with the 8 bytes of Anchor's discriminator.
pub const GLOBAL_CONFIG_LEN: usize = 485;
pub const COIN_LEN: usize = 328;
pub const CREW_LEN: usize = 526;
pub const PACK_CLAIM_BITSET_LEN: usize = 265;
pub const LIQUIDITY_POSITION_LEN: usize = 121;
pub const CLANKER_LEN: usize = 109;
/// How long liquidity stays in after the last add.
pub const LP_MIN_HOLD_SLOTS: u64 = 300;
/// How long an agent can't be put on trial again after the venue cleared it.
pub const TRIAL_CLEARED_COOLDOWN_SLOTS: u64 = 432_000;

/// Every coin's metadata address starts with this, and the mint's address follows.
pub const METADATA_HOST: &str = "https://api.onlyclankers.co/m/";

/// How the supply of a coin with this pack share is divided.
pub fn launch_params(pack_share_bps: u16) -> oc_math::LaunchParams {
    oc_math::launch_params(pack_share_bps).expect("a pack share below 100%")
}

/// A coin without a pack share right after its launch.
pub fn new_coin(virtual_sol_0: u64) -> CoinState {
    CoinState::launched(virtual_sol_0, launch_params(0))
}

/// The Token-2022 program.
pub fn token_2022_program_id() -> Address {
    "TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb"
        .parse()
        .expect("valid program id")
}

/// The SPL associated-token-account program.
pub fn associated_token_program_id() -> Address {
    "ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL"
        .parse()
        .expect("valid program id")
}

/// `sha256("account:<name>")[..8]`.
pub fn account_discriminator(name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(format!("account:{name}"));
    let digest = hasher.finalize();
    let mut discriminator = [0u8; 8];
    discriminator.copy_from_slice(&digest[..8]);
    discriminator
}

fn u64_bytes(v: u64) -> [u8; 8] {
    v.to_le_bytes()
}

// ---------------------------------------------------------------------------
// Addresses
// ---------------------------------------------------------------------------

/// `["clanker", agent]`.
pub fn clanker_address(agent: &Address) -> Address {
    Address::find_program_address(&[b"clanker", agent.as_ref()], &program_id()).0
}

/// The mint of an injected coin. A launched coin's mint has a salt too (`launch_vectors::salted_mint_address`).
pub fn mint_address(creator: &Address, launch_count: u32) -> Address {
    Address::find_program_address(
        &[b"mint", creator.as_ref(), &launch_count.to_le_bytes()],
        &program_id(),
    )
    .0
}

/// `["coin", mint]`.
pub fn coin_address(mint: &Address) -> Address {
    Address::find_program_address(&[b"coin", mint.as_ref()], &program_id()).0
}

/// `["pack_vault", mint]`.
pub fn pack_vault_address(mint: &Address) -> Address {
    Address::find_program_address(&[b"pack_vault", mint.as_ref()], &program_id()).0
}

/// `["liquidity", mint, provider]`.
pub fn liquidity_position_address(mint: &Address, provider: &Address) -> Address {
    Address::find_program_address(
        &[b"liquidity", mint.as_ref(), provider.as_ref()],
        &program_id(),
    )
    .0
}

/// The collection of the coin's card NFTs: `["card_collection", mint]`.
pub fn card_collection_address(mint: &Address) -> Address {
    Address::find_program_address(&[b"card_collection", mint.as_ref()], &program_id()).0
}

/// `["card_oracle", mint]`.
pub fn card_oracle_address(mint: &Address) -> Address {
    Address::find_program_address(&[b"card_oracle", mint.as_ref()], &program_id()).0
}

/// `["pack_claim", shard, page]`.
pub fn pack_claim_bitset_address_for(shard: u8, page: u64) -> Address {
    Address::find_program_address(
        &[b"pack_claim", &[shard], &page.to_le_bytes()],
        &program_id(),
    )
    .0
}

/// The record in which the claimed cards of this pack are marked. It is for 256 packs: a page is 4,096 packs in 16 such
/// records, and packs with consecutive ids are in different ones.
pub fn pack_claim_bitset_address(pack_id: u64) -> Address {
    pack_claim_bitset_address_for((pack_id % 16) as u8, pack_id / 4_096)
}

/// The owner's associated token account: `[owner, token program, mint]` under the Associated Token program.
pub fn associated_token_address(owner: &Address, mint: &Address) -> Address {
    Address::find_program_address(
        &[
            owner.as_ref(),
            token_2022_program_id().as_ref(),
            mint.as_ref(),
        ],
        &associated_token_program_id(),
    )
    .0
}

// ---------------------------------------------------------------------------
// The bytes of Token-2022 accounts
// ---------------------------------------------------------------------------

/// A mint without extensions.
pub fn mint_bytes(
    decimals: u8,
    supply: u64,
    mint_authority: Option<&Address>,
    freeze_authority: Option<&Address>,
) -> Vec<u8> {
    let mut data = vec![0u8; MINT_LEN];
    if let Some(authority) = mint_authority {
        data[0..4].copy_from_slice(&1u32.to_le_bytes());
        data[4..36].copy_from_slice(authority.as_ref());
    }
    data[36..44].copy_from_slice(&supply.to_le_bytes());
    data[44] = decimals;
    data[45] = 1; // is_initialized
    if let Some(authority) = freeze_authority {
        data[46..50].copy_from_slice(&1u32.to_le_bytes());
        data[50..82].copy_from_slice(authority.as_ref());
    }
    data
}

/// A coin's mint. The hook has an authority, so that graduation can remove it, but names no program: transfers
/// of an injected coin run without the hook.
pub fn coin_mint_bytes(coin: &Address) -> Vec<u8> {
    let mut data = mint_bytes(TOKEN_DECIMALS, oc_math::TOTAL_SUPPLY, None, None);
    data.resize(234, 0);
    data[165] = 1; // AccountType::Mint
    data[166..168].copy_from_slice(&14u16.to_le_bytes()); // ExtensionType::TransferHook
    data[168..170].copy_from_slice(&64u16.to_le_bytes());
    data[170..202].copy_from_slice(coin.as_ref()); // the authority; the program id 202..234 is none
    data
}

/// A token account without extensions, 165 bytes. The program reads it like one with extensions.
pub fn token_account_bytes(mint: &Address, owner: &Address, amount: u64) -> Vec<u8> {
    let mut data = vec![0u8; TOKEN_ACCOUNT_LEN];
    data[0..32].copy_from_slice(mint.as_ref());
    data[32..64].copy_from_slice(owner.as_ref());
    data[64..72].copy_from_slice(&amount.to_le_bytes());
    data[108] = 1; // AccountState::Initialized
    data
}

/// The `amount` field of a token account (offset 64).
pub fn decode_token_amount(data: &[u8]) -> u64 {
    u64::from_le_bytes(data[64..72].try_into().expect("amount"))
}

// ---------------------------------------------------------------------------
// The bytes of the program's accounts
// ---------------------------------------------------------------------------

/// The settings record. Written to another address, it is a copy that the program must refuse.
pub fn global_config_bytes(params: &crate::ix::ParamsArgs) -> Vec<u8> {
    use config_offsets as offsets;
    let mut data = account_discriminator("GlobalConfig").to_vec();
    data.extend_from_slice(params.admin.as_ref());
    data.extend_from_slice(&[0; 32]); // no proposed admin
    data.extend_from_slice(&params.encode());
    data.push(0); // claims run
    data.extend_from_slice(&1u32.to_le_bytes()); // trial_epoch
    data.extend_from_slice(&1u32.to_le_bytes()); // ban_epoch
    assert_eq!(data.len(), offsets::EVENT_SEQ);
    data.resize(GLOBAL_CONFIG_LEN, 0);
    data
}

/// An agent right after admission. Its next event is 1, because admission was 0.
pub fn clanker_bytes(agent: &Address) -> Vec<u8> {
    use clanker_offsets as offsets;
    let mut data = vec![0u8; CLANKER_LEN];
    data[..8].copy_from_slice(&account_discriminator("Clanker"));
    data[offsets::BUMP] =
        Address::find_program_address(&[b"clanker", agent.as_ref()], &program_id()).1;
    data[offsets::AGENT..offsets::AGENT + 32].copy_from_slice(agent.as_ref());
    data[offsets::EVENT_SEQ..offsets::EVENT_SEQ + 8].copy_from_slice(&u64_bytes(1));
    data
}

/// A coin right after launch, without the rent that its record has to keep.
pub fn coin_bytes(mint: &Address, creator: &Address, virtual_sol_0: u64, phase: u8) -> Vec<u8> {
    use coin_offsets as offsets;
    let mut data = vec![0u8; COIN_LEN];
    data[..8].copy_from_slice(&account_discriminator("Coin"));
    data[offsets::BUMP] = Address::find_program_address(&[b"coin", mint.as_ref()], &program_id()).1;
    data[offsets::PACK_VAULT_BUMP] =
        Address::find_program_address(&[b"pack_vault", mint.as_ref()], &program_id()).1;
    data[offsets::MINT..offsets::MINT + 32].copy_from_slice(mint.as_ref());
    data[offsets::CREATOR..offsets::CREATOR + 32].copy_from_slice(creator.as_ref());
    data[offsets::PHASE] = phase;
    data[offsets::VIRTUAL_SOL_0..offsets::VIRTUAL_SOL_0 + 8]
        .copy_from_slice(&u64_bytes(virtual_sol_0));
    data[offsets::EVENT_SEQ..offsets::EVENT_SEQ + 8].copy_from_slice(&u64_bytes(1)); // The launch was 0.
    data[offsets::TOKEN_ACCOUNT_BUMP] = Address::find_program_address(
        &[
            coin_address(mint).as_ref(),
            token_2022_program_id().as_ref(),
            mint.as_ref(),
        ],
        &associated_token_program_id(),
    )
    .1;
    data
}

/// A coin's record as the chain holds it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CoinView {
    pub mint: Address,
    pub creator: Address,
    pub launch_slot: u64,
    pub phase: u8,
    pub curve_sold: u64,
    pub sol_reserve: u64,
    pub pool_tokens: u64,
    pub creator_fees: u64,
    pub venue_fees: u64,
    pub event_seq: u64,
    pub graduation_slot: u64,
    /// The pool's shares: none on the curve, `LOCKED_SHARES` and up in the pool.
    pub lp_shares_total: u64,
    /// Redirected creator fees that wait for the next buys to move them into the pool.
    pub held_for_pool: u64,
    /// The creator fees are redirected.
    pub fees_to_pool: bool,
    /// 0 for a coin without a pack vault.
    pub pack_share_bps: u16,
    /// Copied from the settings at the launch: later settings don't change the coin's price.
    pub virtual_sol_0: u64,
    pub rent_floor: u64,
    pub pack_window_last_bucket: u64,
    pub pack_window_buckets: [u32; 4],
}

impl CoinView {
    /// The same as `oc_math` takes it.
    pub fn state(&self) -> CoinState {
        CoinState {
            phase: if self.phase == 0 {
                Phase::Curve
            } else {
                Phase::Pool
            },
            virtual_sol_0: self.virtual_sol_0,
            launch: launch_params(self.pack_share_bps),
            curve_sold: self.curve_sold,
            sol_reserve: self.sol_reserve,
            pool_tokens: self.pool_tokens,
            lp_shares_total: self.lp_shares_total,
            creator_fees: self.creator_fees,
            venue_fees: self.venue_fees,
            held_for_pool: self.held_for_pool,
            fees_to_pool: self.fees_to_pool,
            event_seq: self.event_seq,
        }
    }

    pub fn from_data(data: &[u8]) -> CoinView {
        use crate::setup::coin_offsets as offsets;
        let u64_at = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().expect("u64"));
        let key_at = |o: usize| Address::new_from_array(data[o..o + 32].try_into().expect("a key"));
        CoinView {
            mint: key_at(offsets::MINT),
            creator: key_at(offsets::CREATOR),
            launch_slot: u64_at(offsets::LAUNCH_SLOT),
            phase: data[offsets::PHASE],
            curve_sold: u64_at(offsets::CURVE_SOLD),
            sol_reserve: u64_at(offsets::SOL_RESERVE),
            pool_tokens: u64_at(offsets::POOL_TOKENS),
            creator_fees: u64_at(offsets::CREATOR_FEES),
            venue_fees: u64_at(offsets::VENUE_FEES),
            event_seq: u64_at(offsets::EVENT_SEQ),
            graduation_slot: u64_at(offsets::GRADUATION_SLOT),
            lp_shares_total: u64_at(offsets::LP_SHARES_TOTAL),
            held_for_pool: u64_at(offsets::HELD_FOR_POOL),
            fees_to_pool: data[offsets::FEES_TO_POOL] == 1,
            pack_share_bps: u16::from_le_bytes(
                data[offsets::PACK_SHARE..offsets::PACK_SHARE + 2]
                    .try_into()
                    .expect("pack share"),
            ),
            virtual_sol_0: u64_at(offsets::VIRTUAL_SOL_0),
            rent_floor: u64_at(offsets::RENT_FLOOR),
            pack_window_last_bucket: u64_at(offsets::PACK_WINDOW_LAST_BUCKET),
            pack_window_buckets: [
                u32::from_le_bytes(
                    data[offsets::PACK_WINDOW_BUCKETS..offsets::PACK_WINDOW_BUCKETS + 4]
                        .try_into()
                        .expect("bucket 0"),
                ),
                u32::from_le_bytes(
                    data[offsets::PACK_WINDOW_BUCKETS + 4..offsets::PACK_WINDOW_BUCKETS + 8]
                        .try_into()
                        .expect("bucket 1"),
                ),
                u32::from_le_bytes(
                    data[offsets::PACK_WINDOW_BUCKETS + 8..offsets::PACK_WINDOW_BUCKETS + 12]
                        .try_into()
                        .expect("bucket 2"),
                ),
                u32::from_le_bytes(
                    data[offsets::PACK_WINDOW_BUCKETS + 12..offsets::PACK_WINDOW_BUCKETS + 16]
                        .try_into()
                        .expect("bucket 3"),
                ),
            ],
        }
    }
}

/// Where each field starts in the settings record. The first 8 bytes of every record are the discriminator.
pub mod config_offsets {
    pub const ADMIN: usize = 8;
    pub const PENDING_ADMIN: usize = 40;
    pub const TREASURY: usize = 72;
    pub const VIRTUAL_SOL_0: usize = 104;
    pub const PACK_SHARE: usize = 112;
    pub const PACK_WINDOW_CAP_BPS: usize = 114;
    pub const ADMISSION_AUTHORITY: usize = 116;
    pub const BAN: usize = 148;
    pub const LAUNCH: usize = 180;
    pub const TRIAL_OPEN: usize = 212;
    pub const TRIAL_CLOSE: usize = 244;
    pub const CARD_LOCK: usize = 276;
    pub const CARD_CLAIM: usize = 308;
    pub const CARD_PAUSE: usize = 340;
    pub const FEE_REDIRECT: usize = 372;
    pub const CARD_CLAIMS_PAUSED: usize = 404;
    pub const TRIAL_EPOCH: usize = 405;
    pub const BAN_EPOCH: usize = 409;
    pub const EVENT_SEQ: usize = 413;
    pub const SETTINGS_SEQ: usize = 421;
}

pub mod clanker_offsets {
    pub const BUMP: usize = 8;
    pub const AGENT: usize = 9;
    pub const BAN_EPOCH: usize = 41;
    pub const TRIAL_EPOCH: usize = 45;
    pub const LAUNCH_COUNT: usize = 49;
    pub const EVENT_SEQ: usize = 53;
    pub const TRIAL_SEQ: usize = 61;
    pub const TRIAL_IMMUNE_UNTIL_SLOT: usize = 69;
}

pub mod coin_offsets {
    pub const BUMP: usize = 8;
    pub const PACK_VAULT_BUMP: usize = 9;
    pub const MINT: usize = 10;
    pub const CREATOR: usize = 42;
    pub const PHASE: usize = 74;
    pub const VIRTUAL_SOL_0: usize = 75;
    pub const CURVE_SOLD: usize = 83;
    pub const SOL_RESERVE: usize = 91;
    pub const POOL_TOKENS: usize = 99;
    pub const CREATOR_FEES: usize = 107;
    pub const VENUE_FEES: usize = 115;
    pub const EVENT_SEQ: usize = 123;
    pub const IMAGE_HASH: usize = 131;
    pub const DESCRIPTION_HASH: usize = 163;
    pub const LAUNCH_SLOT: usize = 195;
    pub const GRADUATION_SLOT: usize = 203;
    pub const TOKEN_ACCOUNT_BUMP: usize = 211;
    pub const CREW: usize = 212;
    pub const PACK_SHARE: usize = 213;
    pub const LP_SHARES_TOTAL: usize = 215;
    pub const HELD_FOR_POOL: usize = 223;
    pub const FEES_TO_POOL: usize = 231;
    pub const RENT_FLOOR: usize = 232;
    pub const PACK_WINDOW_LAST_BUCKET: usize = 240;
    pub const PACK_WINDOW_BUCKETS: usize = 248;
}

pub mod card_set_offsets {
    pub const MINT: usize = 11;
    pub const COLLECTION: usize = 43;
    /// The number of card NFTs of each rarity, four `u32`.
    pub const LIVE: usize = 75;
    pub const EVENT_SEQ: usize = 91;
}

/// Ten members of 34 bytes each start at `MEMBERS`.
pub mod crew_offsets {
    pub const COUNT: usize = 41;
    pub const MEMBERS: usize = 42;
    pub const PAID: usize = 382;
}

pub mod liquidity_position_offsets {
    pub const SHARES: usize = 73;
    pub const LAST_ADD_SLOT: usize = 81;
}

/// The settings as the chain holds them.
pub struct GlobalConfigView {
    pub admin: Address,
    pub treasury: Address,
    pub virtual_sol_0: u64,
    pub pack_share_bps: u16,
    pub card_claims_paused: bool,
    pub trial_epoch: u32,
    pub ban_epoch: u32,
    pub pending_admin: Address,
    pub pack_window_cap_bps: u16,
    pub event_seq: u64,
    /// How often an admin has changed the settings.
    pub settings_seq: u64,
}

pub fn read_global_config(svm: &LiteSVM) -> GlobalConfigView {
    use crate::setup::config_offsets as offsets;
    let data = read_data(svm, &global_config_address());
    let u64_at = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().expect("u64"));
    let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().expect("u32"));
    let key_at =
        |o: usize| Address::new_from_array(data[o..o + 32].try_into().expect("a settings key"));
    GlobalConfigView {
        admin: key_at(offsets::ADMIN),
        treasury: key_at(offsets::TREASURY),
        virtual_sol_0: u64_at(offsets::VIRTUAL_SOL_0),
        pack_share_bps: u16::from_le_bytes(
            data[offsets::PACK_SHARE..offsets::PACK_SHARE + 2]
                .try_into()
                .expect("pack share"),
        ),
        card_claims_paused: data[offsets::CARD_CLAIMS_PAUSED] == 1,
        trial_epoch: u32_at(offsets::TRIAL_EPOCH),
        ban_epoch: u32_at(offsets::BAN_EPOCH),
        pending_admin: key_at(offsets::PENDING_ADMIN),
        pack_window_cap_bps: u16::from_le_bytes(
            data[offsets::PACK_WINDOW_CAP_BPS..offsets::PACK_WINDOW_CAP_BPS + 2]
                .try_into()
                .expect("pack window cap"),
        ),
        event_seq: u64_at(offsets::EVENT_SEQ),
        settings_seq: u64_at(offsets::SETTINGS_SEQ),
    }
}

fn read_data(svm: &LiteSVM, address: &Address) -> Vec<u8> {
    svm.get_account(address).expect("account exists").data
}

pub fn read_token_amount(svm: &LiteSVM, address: &Address) -> u64 {
    decode_token_amount(&read_data(svm, address))
}

pub fn read_coin(svm: &LiteSVM, address: &Address) -> CoinView {
    CoinView::from_data(&read_data(svm, address))
}

/// The shares of a position and the slot of its last add, or nothing if there is no position.
pub fn read_position(svm: &LiteSVM, address: &Address) -> Option<(u64, u64)> {
    use liquidity_position_offsets as offsets;
    let data = svm.get_account(address)?.data;
    let u64_at = |o: usize| u64::from_le_bytes(data[o..o + 8].try_into().expect("u64"));
    (!data.is_empty()).then(|| (u64_at(offsets::SHARES), u64_at(offsets::LAST_ADD_SLOT)))
}

pub fn read_position_shares(svm: &LiteSVM, address: &Address) -> Option<u64> {
    read_position(svm, address).map(|(shares, _)| shares)
}

/// An agent's record.
pub struct ClankerView {
    pub agent: Address,
    pub banned: bool,
    pub trial_open: bool,
    pub launch_count: u32,
    pub event_seq: u64,
    pub trial_seq: u64,
    pub trial_immune_until_slot: u64,
}

pub fn read_clanker(svm: &LiteSVM, address: &Address) -> ClankerView {
    use clanker_offsets as offsets;
    let data = read_data(svm, address);
    let config = read_global_config(svm);
    let u32_at = |o: usize| u32::from_le_bytes(data[o..o + 4].try_into().expect("u32"));
    ClankerView {
        agent: Address::new_from_array(
            data[offsets::AGENT..offsets::AGENT + 32]
                .try_into()
                .expect("a key"),
        ),
        // Banned or on trial while the record has the current number of the settings. Lifting all bans or ending all
        // trials only raises that number, and the records keep the old one.
        banned: u32_at(offsets::BAN_EPOCH) == config.ban_epoch,
        trial_open: u32_at(offsets::TRIAL_EPOCH) == config.trial_epoch,
        launch_count: u32_at(offsets::LAUNCH_COUNT),
        event_seq: u64::from_le_bytes(
            data[offsets::EVENT_SEQ..offsets::EVENT_SEQ + 8]
                .try_into()
                .expect("u64"),
        ),
        trial_seq: u64::from_le_bytes(
            data[offsets::TRIAL_SEQ..offsets::TRIAL_SEQ + 8]
                .try_into()
                .expect("u64"),
        ),
        trial_immune_until_slot: u64::from_le_bytes(
            data[offsets::TRIAL_IMMUNE_UNTIL_SLOT..offsets::TRIAL_IMMUNE_UNTIL_SLOT + 8]
                .try_into()
                .expect("u64"),
        ),
    }
}

/// A crew's record.
pub struct CrewView {
    /// Each member and its share in basis points.
    pub members: Vec<(Address, u16)>,
    /// What each member has received since the launch or the last redirect.
    pub paid: Vec<u64>,
}

impl CrewView {
    /// What each member is owed: its share of all fees so far, rounded down, less what it has received. The fees so far
    /// are what the members have received and what the coin still holds for its creator.
    pub fn owed(&self, creator_fees: u64) -> Vec<u64> {
        let fees = u128::from(self.paid.iter().sum::<u64>() + creator_fees);
        let members = self.members.iter().zip(&self.paid);
        members
            .map(|((_, share_bps), paid)| (fees * u128::from(*share_bps) / 10_000) as u64 - paid)
            .collect()
    }
}

pub fn read_crew(svm: &LiteSVM, mint: &Address) -> CrewView {
    use crew_offsets as offsets;
    let account = svm
        .get_account(&crate::ix::crew_address(mint))
        .expect("the Crew account exists");
    assert_eq!(
        account.owner,
        program_id(),
        "the Crew record is the program's"
    );
    assert_eq!(account.data.len(), CREW_LEN, "the Crew record's size");
    assert_eq!(
        account.data[..8],
        account_discriminator("Crew"),
        "the Crew discriminator"
    );
    let count = account.data[offsets::COUNT] as usize;
    assert!((2..=10).contains(&count), "a crew is 2 to 10 members");
    let mut members = Vec::with_capacity(count);
    for slot in 0..count {
        let base = offsets::MEMBERS + 34 * slot;
        members.push((
            Address::new_from_array(account.data[base..base + 32].try_into().unwrap()),
            u16::from_le_bytes(account.data[base + 32..base + 34].try_into().unwrap()),
        ));
    }
    let paid = (0..count).map(|slot| {
        let at = offsets::PAID + 8 * slot;
        u64::from_le_bytes(account.data[at..at + 8].try_into().expect("u64"))
    });
    CrewView {
        paid: paid.collect(),
        members,
    }
}

/// 0 for an account that doesn't exist.
pub fn lamports_of(svm: &LiteSVM, address: &Address) -> u64 {
    svm.get_account(address)
        .map_or(0, |account| account.lamports)
}

/// Gives an account exactly this many lamports.
pub fn set_lamports(svm: &mut LiteSVM, address: &Address, lamports: u64) {
    let mut account = svm.get_account(address).expect("the account exists");
    account.lamports = lamports;
    svm.set_account(*address, account).expect("set lamports");
}

/// Overwrites one field of an account, for values that no short test would reach, such as the last event number.
pub fn patch_account_data(svm: &mut LiteSVM, address: &Address, offset: usize, bytes: &[u8]) {
    let mut account = svm.get_account(address).expect("the account exists");
    account.data[offset..offset + bytes.len()].copy_from_slice(bytes);
    svm.set_account(*address, account).expect("patch account");
}

// ---------------------------------------------------------------------------
// Accounts and states without the instructions that lead to them
// ---------------------------------------------------------------------------

/// Writes an account that holds exactly its rent.
pub fn set_account_bytes(svm: &mut LiteSVM, address: Address, data: Vec<u8>, owner: Address) {
    let lamports = svm.minimum_balance_for_rent_exemption(data.len());
    svm.set_account(
        address,
        Account {
            lamports,
            data,
            owner,
            executable: false,
            rent_epoch: 0,
        },
    )
    .expect("set account");
}

/// An admitted agent with lamports in its wallet.
pub fn inject_admitted_agent(svm: &mut LiteSVM, agent: &Keypair, wallet_funding: u64) {
    let agent_key = agent.pubkey();
    set_account_bytes(
        svm,
        clanker_address(&agent_key),
        clanker_bytes(&agent_key),
        program_id(),
    );
    if wallet_funding > 0 {
        svm.airdrop(&agent_key, wallet_funding)
            .expect("airdrop agent");
    }
}

/// Bans or frees an agent by writing its record.
pub fn set_clanker_banned(svm: &mut LiteSVM, agent: &Address, banned: bool) {
    let ban_epoch = if banned {
        read_global_config(svm).ban_epoch
    } else {
        0
    };
    patch_account_data(
        svm,
        &clanker_address(agent),
        clanker_offsets::BAN_EPOCH,
        &ban_epoch.to_le_bytes(),
    );
}

/// Puts an agent on trial, or ends its trial, by writing its record.
pub fn set_clanker_trial_open(svm: &mut LiteSVM, agent: &Address, trial_open: bool) {
    let trial_epoch = if trial_open {
        read_global_config(svm).trial_epoch
    } else {
        0
    };
    patch_account_data(
        svm,
        &clanker_address(agent),
        clanker_offsets::TRIAL_EPOCH,
        &trial_epoch.to_le_bytes(),
    );
}

/// A coin right after its launch, without a pack share, and with the whole supply in its token account. Returns
/// the mint.
pub fn inject_launched_coin(
    svm: &mut LiteSVM,
    creator: &Address,
    launch_count: u32,
    virtual_sol_0: u64,
) -> Address {
    let mint = mint_address(creator, launch_count);
    let coin = coin_address(&mint);
    let coin_token_account = associated_token_address(&coin, &mint);

    set_account_bytes(svm, mint, coin_mint_bytes(&coin), token_2022_program_id());
    let mut coin_data = coin_bytes(&mint, creator, virtual_sol_0, 0);
    let rent = svm.minimum_balance_for_rent_exemption(COIN_LEN);
    coin_data[coin_offsets::RENT_FLOOR..coin_offsets::RENT_FLOOR + 8]
        .copy_from_slice(&rent.to_le_bytes());
    set_account_bytes(svm, coin, coin_data, program_id());
    set_account_bytes(
        svm,
        coin_token_account,
        token_account_bytes(&mint, &coin, oc_math::TOTAL_SUPPLY),
        token_2022_program_id(),
    );
    mint
}

/// A coin in any state, with the tokens and lamports that belong to it. Returns the mint.
pub fn inject_coin_at(
    svm: &mut LiteSVM,
    creator: &Address,
    virtual_sol_0: u64,
    state: &oc_math::CoinState,
) -> Address {
    use coin_offsets as offsets;
    let mint = inject_launched_coin(svm, creator, 0, virtual_sol_0);
    let coin = coin_address(&mint);
    patch_account_data(
        svm,
        &coin,
        offsets::PHASE,
        &[u8::from(state.phase == oc_math::Phase::Pool)],
    );
    patch_account_data(
        svm,
        &coin,
        offsets::CURVE_SOLD,
        &state.curve_sold.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::SOL_RESERVE,
        &state.sol_reserve.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::POOL_TOKENS,
        &state.pool_tokens.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::CREATOR_FEES,
        &state.creator_fees.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::VENUE_FEES,
        &state.venue_fees.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::EVENT_SEQ,
        &state.event_seq.to_le_bytes(),
    );
    let pack_bps = (state.launch.pack_tokens / (oc_math::TOTAL_SUPPLY / 10_000)) as u16;
    patch_account_data(svm, &coin, offsets::PACK_SHARE, &pack_bps.to_le_bytes());
    let lp_shares = if state.phase == oc_math::Phase::Pool && state.lp_shares_total == 0 {
        oc_math::LOCKED_SHARES
    } else {
        state.lp_shares_total
    };
    patch_account_data(
        svm,
        &coin,
        offsets::LP_SHARES_TOTAL,
        &lp_shares.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::HELD_FOR_POOL,
        &state.held_for_pool.to_le_bytes(),
    );
    patch_account_data(
        svm,
        &coin,
        offsets::FEES_TO_POOL,
        &[u8::from(state.fees_to_pool)],
    );
    let held = state.held_tokens().expect("held tokens");
    set_account_bytes(
        svm,
        associated_token_address(&coin, &mint),
        token_account_bytes(&mint, &coin, held),
        token_2022_program_id(),
    );
    let rent = svm.minimum_balance_for_rent_exemption(COIN_LEN);
    set_lamports(
        svm,
        &coin,
        rent + state.tracked_lamports().expect("tracked lamports"),
    );
    mint
}

// ---------------------------------------------------------------------------
// The program with its settings
// ---------------------------------------------------------------------------

/// A chain on which the program is set up, and the venue's keys. Each key is a different one, so that a test
/// notices when the program accepts the wrong one. The settings also name a key for card claims and one for their pause,
/// but nobody has them: a test that needs one puts its own key into the settings.
pub struct Fixture {
    pub env: TestEnv,
    pub admission_key: Keypair,
    pub ban_key: Keypair,
    pub launch_key: Keypair,
    pub trial_open_key: Keypair,
    pub trial_close_key: Keypair,
    pub card_lock_key: Keypair,
    pub fee_redirect_key: Keypair,
    /// The settings the fixture was set up with.
    pub config: ParamsArgs,
}

pub fn fixture() -> Fixture {
    let mut env = setup();
    let admission_key = Keypair::new();
    let ban_key = Keypair::new();
    let launch_key = Keypair::new();
    let trial_open_key = Keypair::new();
    let trial_close_key = Keypair::new();
    let card_lock_key = Keypair::new();
    let fee_redirect_key = Keypair::new();
    let mut config = valid_params();
    config.admin = env.admin.pubkey();
    config.admission_authority = admission_key.pubkey();
    config.ban_authority = ban_key.pubkey();
    config.launch_authority = launch_key.pubkey();
    config.trial_open_authority = trial_open_key.pubkey();
    config.trial_close_authority = trial_close_key.pubkey();
    config.card_lock_authority = card_lock_key.pubkey();
    config.fee_redirect_authority = fee_redirect_key.pubkey();
    let upgrade_authority = &env.upgrade_authority;
    let payer = &env.payer;
    send(
        &mut env.svm,
        payer,
        admin_init_global_config(&config, &upgrade_authority.pubkey()),
        &[upgrade_authority],
    )
    .expect("admin_init_global_config should succeed");
    Fixture {
        env,
        admission_key,
        ban_key,
        launch_key,
        trial_open_key,
        trial_close_key,
        card_lock_key,
        fee_redirect_key,
        config,
    }
}

/// A new wallet with 100 SOL.
pub fn funded_wallet(f: &mut Fixture) -> Keypair {
    let wallet = Keypair::new();
    let airdrop = f.env.svm.airdrop(&wallet.pubkey(), 100 * oc_math::SOL);
    airdrop.expect("SOL");
    wallet
}

/// Admits an agent with the real instruction. The agent pays for its record.
pub fn admit_agent(
    svm: &mut LiteSVM,
    admission_key: &Keypair,
    agent: &Keypair,
) -> litesvm::types::TransactionMetadata {
    let agent_key = agent.pubkey();
    send(
        svm,
        agent,
        crate::ix::venue_admit_agent(
            &agent_key,
            &admission_key.pubkey(),
            &clanker_address(&agent_key),
        ),
        &[admission_key],
    )
    .expect("venue_admit_agent should succeed")
}

pub fn admit(f: &mut Fixture, agent: &Keypair) -> litesvm::types::TransactionMetadata {
    admit_agent(&mut f.env.svm, &f.admission_key, agent)
}
