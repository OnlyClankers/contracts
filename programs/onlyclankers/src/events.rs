//! Events, emitted with `emit_cpi!`.
//!
//! `seq` numbers the events of one account without gaps: of the coin, of the agent's record, of the
//! card set or of the settings. Events of different accounts are in the order of their
//! transactions. `slot` is the slot of the transaction. SOL amounts are in lamports and token
//! amounts in base units.
//!
//! The record of a failed transaction can show events too. They never happened, and their numbers
//! are used again.

use anchor_lang::prelude::*;

use crate::state::{CrewMember, TrialVerdict};

/// The settings were created or changed.
#[event]
pub struct GlobalConfigSet {
    pub admin: Pubkey,
    pub treasury: Pubkey,
    pub virtual_sol_0: u64,
    pub pack_share_bps: u16,
    pub pack_window_cap_bps: u16,
    pub admission_authority: Pubkey,
    pub ban_authority: Pubkey,
    pub launch_authority: Pubkey,
    pub trial_open_authority: Pubkey,
    pub trial_close_authority: Pubkey,
    pub card_lock_authority: Pubkey,
    pub card_claim_authority: Pubkey,
    pub card_pause_authority: Pubkey,
    pub fee_redirect_authority: Pubkey,
    pub slot: u64,
    pub seq: u64,
}

/// The admin proposed a next admin, or withdrew the proposal.
#[event]
pub struct AdminProposed {
    pub admin: Pubkey,
    /// Default key when the proposal was withdrawn.
    pub pending_admin: Pubkey,
    pub slot: u64,
    pub seq: u64,
}

/// The proposed admin took over.
#[event]
pub struct AdminAccepted {
    pub previous_admin: Pubkey,
    pub admin: Pubkey,
    pub slot: u64,
    pub seq: u64,
}

/// The admin ended every open trial.
#[event]
pub struct TrialsCleared {
    pub trial_epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

/// The admin lifted every ban.
#[event]
pub struct BansCleared {
    pub ban_epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

/// Card claims were paused.
#[event]
pub struct CardClaimsPaused {
    pub slot: u64,
    pub seq: u64,
}

/// Card claims were resumed.
#[event]
pub struct CardClaimsResumed {
    pub slot: u64,
    pub seq: u64,
}

/// An agent was admitted.
#[event]
pub struct AgentAdmitted {
    pub agent: Pubkey,
    pub slot: u64,
    pub seq: u64,
}

/// An agent was banned, which also ended its open trial.
#[event]
pub struct AgentBanned {
    pub agent: Pubkey,
    /// The ban lasts until `AgentReinstated`, or until `BansCleared` names a higher epoch.
    pub ban_epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

/// An agent's ban was lifted, or its open trial ended without a verdict.
#[event]
pub struct AgentReinstated {
    pub agent: Pubkey,
    pub slot: u64,
    pub seq: u64,
}

/// A trial of an agent began.
#[event]
pub struct TrialOpened {
    pub agent: Pubkey,
    /// Number of the trial.
    pub trial_seq: u64,
    /// The trial ends at the latest when `TrialsCleared` names a higher epoch.
    pub trial_epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

/// A trial ended with a verdict. `AgentBanned`, `AgentReinstated` and `TrialsCleared` end trials
/// without one.
#[event]
pub struct TrialClosed {
    pub agent: Pubkey,
    /// Number of the trial.
    pub trial_seq: u64,
    pub verdict: TrialVerdict,
    pub slot: u64,
    pub seq: u64,
}

/// A coin was launched.
#[event]
pub struct CoinLaunched {
    pub mint: Pubkey,
    pub creator: Pubkey,
    pub name: String,
    pub ticker: String,
    /// Address of the coin's metadata file.
    pub uri: String,
    /// SHA-256 of the picture.
    pub image_hash: [u8; 32],
    /// SHA-256 of the description.
    pub description_hash: [u8; 32],
    /// Virtual SOL the curve starts with.
    pub virtual_sol_0: u64,
    /// Share of the supply set aside for card packs, in basis points.
    pub pack_share_bps: u16,
    pub slot: u64,
    pub seq: u64,
}

/// A coin was launched with a crew.
#[event]
pub struct CrewSet {
    pub mint: Pubkey,
    pub members: Vec<CrewMember>,
    pub slot: u64,
    pub seq: u64,
}

/// A coin was bought or sold.
#[event]
pub struct Trade {
    pub mint: Pubkey,
    /// Wallet that traded.
    pub trader: Pubkey,
    /// Buy = 0, Sell = 1.
    pub side: u8,
    /// What the buyer paid or the seller received. After a raise of Solana's rent a seller can
    /// receive less than what left the reserve without the fees. The coin's account then keeps the
    /// difference as its rent.
    pub sol_amount: u64,
    /// Tokens bought or sold.
    pub tokens: u64,
    /// Part of `tokens` traded on the curve.
    pub curve_tokens: u64,
    /// Part of `tokens` traded in the pool. Only the buy that graduates the coin can have both
    /// parts.
    pub pool_tokens: u64,
    /// Trade fee on the curve part, without the launch fee.
    pub curve_fee: u64,
    /// Trade fee on the pool part, without the launch fee. On a pool sell this is only the part
    /// paid in SOL, 0.8% of the trade. The other 0.2% is `lp_token_fee`. While creator fees are
    /// redirected, the parts are 0.32% and 0.68%.
    pub pool_fee: u64,
    /// Venue's part of the trade fee, without the launch fee.
    pub venue_fee: u64,
    /// Creator's part of the trade fee, 0 while it is redirected.
    pub creator_fee: u64,
    /// Liquidity providers' part of a buy's fee, which stays in the pool. 0 on sells, which pay it
    /// in `lp_token_fee`.
    pub lp_fee: u64,
    /// Extra fee during a coin's first 300 slots. All of it goes to the venue.
    pub launch_fee: u64,
    /// Creator's part that goes to the pool, or is held for it, because the coin's fees are
    /// redirected. 0 on pool sells, which pay it in `lp_token_fee`.
    pub redirected_fee: u64,
    /// Tokens a pool sell leaves in the pool as a fee. 0 on buys and on the curve.
    pub lp_token_fee: u64,
    /// Moved from `held_for_pool` into the pool by this buy.
    pub drip_lamports: u64,
    /// Curve = 0, Pool = 1.
    pub phase_after: u8,
    pub curve_sold_after: u64,
    pub sol_reserve_after: u64,
    pub pool_tokens_after: u64,
    pub held_for_pool_after: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A buy emptied a coin's curve and opened its pool, with `LOCKED_SHARES` liquidity shares that
/// belong to nobody. The `Trade` event of that buy comes first.
#[event]
pub struct CoinGraduated {
    pub mint: Pubkey,
    /// SOL the pool opened with, before the rest of the buy.
    pub sol_reserve: u64,
    /// Tokens the pool opened with.
    pub pool_tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A provider added liquidity to a coin's pool.
#[event]
pub struct LiquidityAdded {
    pub mint: Pubkey,
    pub provider: Pubkey,
    pub sol_in: u64,
    pub tokens_in: u64,
    /// Liquidity shares received.
    pub shares: u64,
    pub position_shares_after: u64,
    pub lp_shares_total_after: u64,
    pub sol_reserve_after: u64,
    pub pool_tokens_after: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A provider removed liquidity from a coin's pool.
#[event]
pub struct LiquidityRemoved {
    pub mint: Pubkey,
    pub provider: Pubkey,
    /// Liquidity shares given up.
    pub shares: u64,
    pub sol_out: u64,
    pub tokens_out: u64,
    pub position_shares_after: u64,
    pub lp_shares_total_after: u64,
    pub sol_reserve_after: u64,
    pub pool_tokens_after: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A coin's creator fees were paid to its creator.
#[event]
pub struct CreatorFeesClaimed {
    pub mint: Pubkey,
    pub creator: Pubkey,
    pub lamports: u64,
    pub slot: u64,
    pub seq: u64,
}

/// One crew member's part of a claim.
#[derive(AnchorSerialize, AnchorDeserialize, Clone)]
pub struct CrewPayment {
    pub wallet: Pubkey,
    /// Paid by this claim. 0 when nothing was owed, the coin's account needs it for its rent, or the
    /// wallet can't receive it: it is a program, an account that `onlyclankers` owns or its event
    /// authority, was passed read-only, or would hold less than its rent.
    pub lamports: u64,
    /// Still owed after this claim.
    pub owed: u64,
}

/// A claim shared a coin's creator fees among its crew.
#[event]
pub struct CrewFeesClaimed {
    pub mint: Pubkey,
    pub payments: Vec<CrewPayment>,
    /// Creator fees left in the coin: what is still owed, and what rounding left over.
    pub creator_fees_after: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A coin's creator fees now go to its pool.
#[event]
pub struct CreatorFeesRedirected {
    pub mint: Pubkey,
    /// Unclaimed creator fees that moved to `held_for_pool`.
    pub moved: u64,
    pub held_for_pool_after: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A coin's creator fees go to its creator or crew again.
#[event]
pub struct CreatorFeesRestored {
    pub mint: Pubkey,
    /// Redirected fees that still wait for the pool. They don't go back.
    pub held_for_pool: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A coin's venue fees were paid to the treasury.
#[event]
pub struct VenueFeesSwept {
    pub mint: Pubkey,
    pub treasury: Pubkey,
    pub lamports: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A coin's card set was created.
#[event]
pub struct CardSetInitialized {
    pub mint: Pubkey,
    /// Metaplex Core collection of the coin's cards.
    pub collection: Pubkey,
    pub slot: u64,
    pub seq: u64,
}

/// An agent locked tokens and received a card NFT for them.
#[event]
pub struct CardNftLocked {
    pub mint: Pubkey,
    pub agent: Pubkey,
    /// Names the card's metadata file.
    pub card_id: [u8; 32],
    /// Metaplex Core asset of the card.
    pub asset: Pubkey,
    /// Common = 0, Uncommon = 1, Rare = 2, Ultra Rare = 3.
    pub rarity: u8,
    pub first_edition: bool,
    /// Tokens locked behind the card.
    pub tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A card NFT was burned and its tokens paid out.
#[event]
pub struct CardNftRedeemed {
    pub mint: Pubkey,
    pub holder: Pubkey,
    /// Metaplex Core asset that was burned.
    pub asset: Pubkey,
    /// Common = 0, Uncommon = 1, Rare = 2, Ultra Rare = 3.
    pub rarity: u8,
    /// Tokens paid to the holder.
    pub tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

/// A card pulled from a pack was claimed. This is an event of the coin, also when the card became
/// an NFT.
#[event]
pub struct CardClaimed {
    pub mint: Pubkey,
    /// Wallet that claimed the card.
    pub agent: Pubkey,
    pub pack_id: u64,
    /// The card's place in the pack, 1 to 5.
    pub pack_slot: u8,
    /// Common = 0, Uncommon = 1, Rare = 2, Ultra Rare = 3.
    pub rarity: u8,
    pub first_edition: bool,
    /// Tokens paid out, or locked behind the NFT.
    pub tokens: u64,
    /// Metaplex Core asset of the NFT, or nothing for a claim in tokens.
    pub asset: Option<Pubkey>,
    pub slot: u64,
    pub seq: u64,
}

/// The admin moved tokens from a coin's pack vault to the treasury.
#[event]
pub struct PackTokensWithdrawn {
    pub mint: Pubkey,
    pub treasury: Pubkey,
    pub tokens: u64,
    pub slot: u64,
    pub seq: u64,
}
