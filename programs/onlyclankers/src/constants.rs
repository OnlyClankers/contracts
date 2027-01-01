//! Seeds, amounts, limits and waiting times. The ones marked `#[constant]` are in the IDL too.

use anchor_lang::prelude::*;

pub use oc_math::BPS;
use oc_math::TOKEN;

#[constant]
pub const GLOBAL_CONFIG_SEED: &[u8] = b"global_config";
#[constant]
pub const CLANKER_SEED: &[u8] = b"clanker";
#[constant]
pub const MINT_SEED: &[u8] = b"mint";
#[constant]
pub const COIN_SEED: &[u8] = oc_math::COIN_SEED;
#[constant]
pub const PACK_VAULT_SEED: &[u8] = b"pack_vault";
#[constant]
pub const CREW_SEED: &[u8] = b"crew";
#[constant]
pub const LIQUIDITY_SEED: &[u8] = b"liquidity";
#[constant]
pub const CARD_SET_SEED: &[u8] = b"card_set";
#[constant]
pub const CARD_AUTHORITY_SEED: &[u8] = b"card_authority";
#[constant]
pub const CARD_ORACLE_SEED: &[u8] = b"card_oracle";
#[constant]
pub const CARD_COLLECTION_SEED: &[u8] = b"card_collection";
/// The other two seeds of a claim record are its shard and its page: `shard = pack_id % 16` as one
/// byte and `page = pack_id / 4096` as eight bytes, little-endian.
#[constant]
pub const PACK_CLAIM_SEED: &[u8] = b"pack_claim";

/// Address of the settings, `["global_config"]`. Comparing with a constant costs less than deriving it.
/// A unit test derives this address and the one below.
pub const GLOBAL_CONFIG_ADDRESS: Pubkey =
    Pubkey::from_str_const("655ypXiqNodgpVB6ZHhBPQawzFny7e8Z4QBD1Vo9S3gG");
/// Update authority of every card collection, `["card_authority"]`.
pub const CARD_AUTHORITY_ADDRESS: Pubkey =
    Pubkey::from_str_const("HCXfL7uPpcxYfejrkpTphJ3eXEifQdAie3ZHzo9G51a3");

/// Decimals of every coin.
#[constant]
pub const TOKEN_DECIMALS: u8 = oc_math::TOKEN_DECIMALS;
/// Supply of every coin, in base units: 1,000,000,000 tokens.
#[constant]
pub const TOTAL_SUPPLY: u64 = oc_math::TOTAL_SUPPLY;

/// Fee of every trade, in basis points.
#[constant]
pub const FEE_BPS: u16 = oc_math::FEE_BPS as u16;
/// The venue's part of the fee on the curve. The creator gets the rest.
#[constant]
pub const CURVE_VENUE_BPS: u16 = oc_math::CURVE_VENUE_BPS as u16;
/// The venue's part of the fee in the pool.
#[constant]
pub const POOL_VENUE_BPS: u16 = oc_math::POOL_VENUE_BPS as u16;
/// The part of the fee in the pool that stays in the pool. The creator gets the rest.
#[constant]
pub const POOL_LP_BPS: u16 = oc_math::POOL_LP_BPS as u16;
/// Total fee in the slot of a launch. It falls evenly to `FEE_BPS` over `LAUNCH_FEE_SLOTS`.
#[constant]
pub const LAUNCH_FEE_START_BPS: u16 = oc_math::LAUNCH_FEE_START_BPS as u16;
/// Slots over which the launch fee falls.
#[constant]
pub const LAUNCH_FEE_SLOTS: u64 = oc_math::LAUNCH_FEE_SLOTS;
/// Liquidity shares that a pool starts with and that belong to nobody.
#[constant]
pub const LOCKED_SHARES: u64 = oc_math::LOCKED_SHARES;
/// Slots of the window for the limit on card claims.
#[constant]
pub const PACK_WINDOW_SLOTS: u64 = oc_math::PACK_WINDOW_SLOTS;

/// Longest coin name, in bytes.
pub const NAME_MAX_BYTES: usize = 32;
/// Longest ticker, in bytes.
pub const TICKER_MAX_BYTES: usize = 13;

/// Fewest and most members of a crew.
pub const CREW_MIN_MEMBERS: usize = 2;
pub const CREW_MAX_MEMBERS: usize = 10;

/// Smallest and largest `virtual_sol_0` the settings accept: 0.1 and 10,000,000 SOL.
pub const MIN_VIRTUAL_SOL_0: u64 = 100_000_000;
pub const MAX_VIRTUAL_SOL_0: u64 = 10_000_000_000_000_000;
/// Smallest share of a new coin's tokens that a pack vault can get, in basis points: one Ultra Rare
/// card. A smaller vault could never pay one.
#[constant]
pub const MIN_PACK_SHARE_BPS: u16 = 100;
/// Largest share of a new coin's tokens that can go to its pack vault, in basis points. The admin can
/// withdraw them after graduation.
#[constant]
pub const MAX_PACK_SHARE_BPS: u16 = 1_000;

/// Slots a cleared agent can't be put on trial again.
#[constant]
pub const TRIAL_CLEARED_COOLDOWN_SLOTS: u64 = 432_000;
/// Slots a provider waits after its last add before it can remove liquidity. This stops adding right
/// before a large trade and leaving right after it, only for its fees.
#[constant]
pub const LP_MIN_HOLD_SLOTS: u64 = 300;

/// Tokens behind a card, by rarity, in base units. An upgrade must never change them: a redeem pays
/// out what this table says, also for cards that exist already.
#[constant]
pub const CARD_AMOUNTS: [u64; 4] = [
    1_000 * TOKEN,
    10_000 * TOKEN,
    1_000_000 * TOKEN,
    10_000_000 * TOKEN,
];
/// Tokens behind the largest card, an Ultra Rare.
pub const ULTRA_RARE_TOKENS: u64 = CARD_AMOUNTS[3];
/// A card's name starts with its rarity, and a redeem reads the rarity from there: only this program
/// can change a card's name, and unlike the attributes the name has a fixed place in the account.
/// That is why an upgrade must never change these either.
pub const CARD_NAME_PREFIXES: [&str; 4] = ["Common", "Uncommon", "Rare", "Ultra Rare"];
pub const CARD_FIRST_EDITION_SUFFIX: &str = " · 1st Ed";
