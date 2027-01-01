//! Reads the program's events. For each event the program calls itself, and that inner instruction's data are
//! Anchor's tag, 8 bytes that name the event, and the event's fields in order.

use crate::ix::ParamsArgs;
use litesvm::types::TransactionMetadata;
use oc_math::{BuyQuote, CoinState, Phase, SellQuote};
use sha2::{Digest, Sha256};
use solana_address::Address;

/// The tag at the start of every event of an Anchor program.
pub const EVENT_IX_TAG_LE: [u8; 8] = 0x1d9acb512ea545e4u64.to_le_bytes();

/// The 8 bytes that name an event, by Anchor's rule: the hash of `event:` and its name.
pub fn event_discriminator(name: &str) -> [u8; 8] {
    let mut hasher = Sha256::new();
    hasher.update(format!("event:{name}"));
    let digest = hasher.finalize();
    let mut discriminator = [0u8; 8];
    discriminator.copy_from_slice(&digest[..8]);
    discriminator
}

/// The data of every event in the transaction. No other program that the tests call uses the tag.
pub fn raw_events(meta: &TransactionMetadata) -> Vec<Vec<u8>> {
    let mut events = Vec::new();
    for batch in &meta.inner_instructions {
        for inner in batch {
            if inner.instruction.data.len() >= 16 && inner.instruction.data[..8] == EVENT_IX_TAG_LE
            {
                events.push(inner.instruction.data.clone());
            }
        }
    }
    events
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GlobalConfigSetEvent {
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
    pub slot: u64,
    pub seq: u64,
}

impl GlobalConfigSetEvent {
    /// The event of settings written as `params`.
    pub fn of(params: &ParamsArgs, slot: u64, seq: u64) -> Self {
        GlobalConfigSetEvent {
            admin: params.admin,
            treasury: params.treasury,
            virtual_sol_0: params.virtual_sol_0,
            pack_share_bps: params.pack_share_bps,
            pack_window_cap_bps: params.pack_window_cap_bps,
            admission_authority: params.admission_authority,
            ban_authority: params.ban_authority,
            launch_authority: params.launch_authority,
            trial_open_authority: params.trial_open_authority,
            trial_close_authority: params.trial_close_authority,
            card_lock_authority: params.card_lock_authority,
            card_claim_authority: params.card_claim_authority,
            card_pause_authority: params.card_pause_authority,
            fee_redirect_authority: params.fee_redirect_authority,
            slot,
            seq,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let slice = &self.data[self.pos..self.pos + n];
        self.pos += n;
        slice
    }

    fn pubkey(&mut self) -> Address {
        Address::new_from_array(self.take(32).try_into().unwrap())
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn u64(&mut self) -> u64 {
        u64::from_le_bytes(self.take(8).try_into().unwrap())
    }

    fn string(&mut self) -> String {
        let len = u32::from_le_bytes(self.take(4).try_into().unwrap()) as usize;
        String::from_utf8(self.take(len).to_vec()).unwrap()
    }

    fn vec<T>(&mut self, one: impl Fn(&mut Self) -> T) -> Vec<T> {
        let len = u32::from_le_bytes(self.take(4).try_into().unwrap());
        (0..len).map(|_| one(self)).collect()
    }
}

pub fn expect_global_config_set(meta: &TransactionMetadata) -> GlobalConfigSetEvent {
    expect_event(meta, "GlobalConfigSet", |reader| GlobalConfigSetEvent {
        admin: reader.pubkey(),
        treasury: reader.pubkey(),
        virtual_sol_0: reader.u64(),
        pack_share_bps: reader.u16(),
        pack_window_cap_bps: reader.u16(),
        admission_authority: reader.pubkey(),
        ban_authority: reader.pubkey(),
        launch_authority: reader.pubkey(),
        trial_open_authority: reader.pubkey(),
        trial_close_authority: reader.pubkey(),
        card_lock_authority: reader.pubkey(),
        card_claim_authority: reader.pubkey(),
        card_pause_authority: reader.pubkey(),
        fee_redirect_authority: reader.pubkey(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

/// The transaction's event of this name. There must be exactly one.
fn expect_event<T>(meta: &TransactionMetadata, name: &str, read: impl Fn(&mut Reader) -> T) -> T {
    let mut events = read_events(meta, name, read);
    assert_eq!(events.len(), 1, "how many {name} events");
    events.remove(0)
}

/// Every event of this name in the transaction. `read` takes the fields in their order, and nothing may follow them.
fn read_events<T>(
    meta: &TransactionMetadata,
    name: &str,
    read: impl Fn(&mut Reader) -> T,
) -> Vec<T> {
    let read_whole = |data: &Vec<u8>| {
        // The fields come after the tag and the event's name.
        let mut reader = Reader { data, pos: 16 };
        let event = read(&mut reader);
        assert_eq!(reader.pos, data.len(), "the length of a {name} event");
        event
    };
    collect(meta, name).iter().map(read_whole).collect()
}

pub(crate) fn collect(meta: &TransactionMetadata, name: &str) -> Vec<Vec<u8>> {
    let discriminator = event_discriminator(name);
    raw_events(meta)
        .into_iter()
        .filter(|data| data[8..16] == discriminator)
        .collect()
}

// ---------------------------------------------------------------------------
// Agents
// ---------------------------------------------------------------------------

/// `AgentAdmitted` and `AgentReinstated`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentEvent {
    pub agent: Address,
    pub slot: u64,
    pub seq: u64,
}

fn expect_agent_event(meta: &TransactionMetadata, name: &str) -> AgentEvent {
    expect_event(meta, name, |reader| AgentEvent {
        agent: reader.pubkey(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

pub fn expect_agent_admitted(meta: &TransactionMetadata) -> AgentEvent {
    expect_agent_event(meta, "AgentAdmitted")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentBannedEvent {
    pub agent: Address,
    pub ban_epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_agent_banned(meta: &TransactionMetadata) -> AgentBannedEvent {
    expect_event(meta, "AgentBanned", |reader| AgentBannedEvent {
        agent: reader.pubkey(),
        ban_epoch: reader.u32(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrialOpenedEvent {
    pub agent: Address,
    pub trial_seq: u64,
    pub trial_epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_trial_opened(meta: &TransactionMetadata) -> TrialOpenedEvent {
    expect_event(meta, "TrialOpened", |reader| TrialOpenedEvent {
        agent: reader.pubkey(),
        trial_seq: reader.u64(),
        trial_epoch: reader.u32(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrialClosedEvent {
    pub agent: Address,
    pub trial_seq: u64,
    pub verdict: u8,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_trial_closed(meta: &TransactionMetadata) -> TrialClosedEvent {
    expect_event(meta, "TrialClosed", |reader| TrialClosedEvent {
        agent: reader.pubkey(),
        trial_seq: reader.u64(),
        verdict: reader.u8(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

pub fn expect_agent_reinstated(meta: &TransactionMetadata) -> AgentEvent {
    expect_agent_event(meta, "AgentReinstated")
}

// ---------------------------------------------------------------------------
// Launches and trades
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TradeEvent {
    pub mint: Address,
    pub trader: Address,
    /// 0 for a buy, 1 for a sell.
    pub side: u8,
    pub sol_amount: u64,
    pub tokens: u64,
    pub curve_tokens: u64,
    pub pool_tokens: u64,
    pub curve_fee: u64,
    pub pool_fee: u64,
    pub venue_fee: u64,
    pub creator_fee: u64,
    /// The part of a buy's fee that stays in the pool for everybody who holds shares of it.
    pub lp_fee: u64,
    pub launch_fee: u64,
    /// The part of the creator fee that goes to the pool because of a redirect.
    pub redirected_fee: u64,
    /// On a sell the pool's part of the fee stays there as tokens.
    pub lp_token_fee: u64,
    /// The held creator fees that this buy moved into the pool.
    pub drip_lamports: u64,
    pub phase_after: u8,
    pub curve_sold_after: u64,
    pub sol_reserve_after: u64,
    pub pool_tokens_after: u64,
    pub held_for_pool_after: u64,
    pub slot: u64,
    pub seq: u64,
}

impl TradeEvent {
    /// The event of a buy that `oc_math` priced as `quote` and that left the coin as `after`.
    pub fn of_buy(
        mint: Address,
        trader: Address,
        sol_in: u64,
        quote: &BuyQuote,
        after: &CoinState,
        slot: u64,
        seq: u64,
    ) -> Self {
        TradeEvent {
            mint,
            trader,
            side: 0,
            sol_amount: sol_in,
            tokens: quote.tokens_out,
            curve_tokens: quote.curve_tokens,
            pool_tokens: quote.pool_tokens,
            curve_fee: quote.curve_fee,
            pool_fee: quote.pool_fee,
            venue_fee: quote.curve_venue_fee + quote.pool_venue_fee,
            creator_fee: quote.curve_creator_fee + quote.pool_creator_fee,
            launch_fee: quote.curve_launch_fee + quote.pool_launch_fee,
            redirected_fee: quote.curve_redirected_fee + quote.pool_redirected_fee,
            phase_after: u8::from(after.phase == Phase::Pool),
            curve_sold_after: after.curve_sold,
            sol_reserve_after: after.sol_reserve,
            pool_tokens_after: after.pool_tokens,
            slot,
            seq,
            lp_fee: quote.pool_lp_fee,
            drip_lamports: quote.drip_lamports,
            held_for_pool_after: after.held_for_pool,
            lp_token_fee: 0,
        }
    }

    /// The event of a sell that `oc_math` priced as `quote` and that left the coin as `after`.
    pub fn of_sell(
        mint: Address,
        trader: Address,
        tokens_in: u64,
        quote: &SellQuote,
        after: &CoinState,
        slot: u64,
        seq: u64,
    ) -> Self {
        let in_pool = after.phase == Phase::Pool;
        let part = |amount: u64, here: bool| if here { amount } else { 0 };
        TradeEvent {
            mint,
            trader,
            side: 1,
            sol_amount: quote.sol_out,
            tokens: tokens_in,
            curve_tokens: part(tokens_in, !in_pool),
            pool_tokens: part(tokens_in, in_pool),
            curve_fee: part(quote.fee, !in_pool),
            pool_fee: part(quote.fee, in_pool),
            venue_fee: quote.venue_fee,
            creator_fee: quote.creator_fee,
            launch_fee: quote.launch_fee,
            redirected_fee: quote.redirected_fee,
            phase_after: u8::from(in_pool),
            curve_sold_after: after.curve_sold,
            sol_reserve_after: after.sol_reserve,
            pool_tokens_after: after.pool_tokens,
            slot,
            seq,
            lp_fee: 0,
            drip_lamports: 0,
            held_for_pool_after: after.held_for_pool,
            lp_token_fee: quote.lp_token_fee,
        }
    }
}

pub fn expect_trade(meta: &TransactionMetadata) -> TradeEvent {
    expect_event(meta, "Trade", read_trade)
}

/// The trades of a transaction with several, in their order.
pub fn trades(meta: &TransactionMetadata) -> Vec<TradeEvent> {
    read_events(meta, "Trade", read_trade)
}

fn read_trade(reader: &mut Reader) -> TradeEvent {
    TradeEvent {
        mint: reader.pubkey(),
        trader: reader.pubkey(),
        side: reader.u8(),
        sol_amount: reader.u64(),
        tokens: reader.u64(),
        curve_tokens: reader.u64(),
        pool_tokens: reader.u64(),
        curve_fee: reader.u64(),
        pool_fee: reader.u64(),
        venue_fee: reader.u64(),
        creator_fee: reader.u64(),
        lp_fee: reader.u64(),
        launch_fee: reader.u64(),
        redirected_fee: reader.u64(),
        lp_token_fee: reader.u64(),
        drip_lamports: reader.u64(),
        phase_after: reader.u8(),
        curve_sold_after: reader.u64(),
        sol_reserve_after: reader.u64(),
        pool_tokens_after: reader.u64(),
        held_for_pool_after: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoinLaunchedEvent {
    pub mint: Address,
    pub creator: Address,
    pub name: String,
    pub ticker: String,
    pub uri: String,
    pub image_hash: [u8; 32],
    pub description_hash: [u8; 32],
    pub virtual_sol_0: u64,
    pub pack_share_bps: u16,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_coin_launched(meta: &TransactionMetadata) -> CoinLaunchedEvent {
    expect_event(meta, "CoinLaunched", |reader| CoinLaunchedEvent {
        mint: reader.pubkey(),
        creator: reader.pubkey(),
        name: reader.string(),
        ticker: reader.string(),
        uri: reader.string(),
        image_hash: reader.take(32).try_into().unwrap(),
        description_hash: reader.take(32).try_into().unwrap(),
        virtual_sol_0: reader.u64(),
        pack_share_bps: reader.u16(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoinGraduatedEvent {
    pub mint: Address,
    pub sol_reserve: u64,
    pub pool_tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_coin_graduated(meta: &TransactionMetadata) -> CoinGraduatedEvent {
    expect_event(meta, "CoinGraduated", |reader| CoinGraduatedEvent {
        mint: reader.pubkey(),
        sol_reserve: reader.u64(),
        pool_tokens: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

// ---------------------------------------------------------------------------
// Fees and liquidity
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatorFeesClaimedEvent {
    pub mint: Address,
    pub creator: Address,
    pub lamports: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_creator_fees_claimed(meta: &TransactionMetadata) -> CreatorFeesClaimedEvent {
    expect_event(meta, "CreatorFeesClaimed", |reader| {
        CreatorFeesClaimedEvent {
            mint: reader.pubkey(),
            creator: reader.pubkey(),
            lamports: reader.u64(),
            slot: reader.u64(),
            seq: reader.u64(),
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatorFeesRedirectedEvent {
    pub mint: Address,
    pub moved: u64,
    pub held_for_pool_after: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_creator_fees_redirected(meta: &TransactionMetadata) -> CreatorFeesRedirectedEvent {
    expect_event(meta, "CreatorFeesRedirected", |reader| {
        CreatorFeesRedirectedEvent {
            mint: reader.pubkey(),
            moved: reader.u64(),
            held_for_pool_after: reader.u64(),
            slot: reader.u64(),
            seq: reader.u64(),
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VenueFeesSweptEvent {
    pub mint: Address,
    pub treasury: Address,
    pub lamports: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_venue_fees_swept(meta: &TransactionMetadata) -> VenueFeesSweptEvent {
    expect_event(meta, "VenueFeesSwept", |reader| VenueFeesSweptEvent {
        mint: reader.pubkey(),
        treasury: reader.pubkey(),
        lamports: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiquidityAddedEvent {
    pub mint: Address,
    pub provider: Address,
    pub sol_in: u64,
    pub tokens_in: u64,
    pub shares: u64,
    pub position_shares_after: u64,
    pub lp_shares_total_after: u64,
    pub sol_reserve_after: u64,
    pub pool_tokens_after: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_liquidity_added(meta: &TransactionMetadata) -> LiquidityAddedEvent {
    expect_event(meta, "LiquidityAdded", |reader| LiquidityAddedEvent {
        mint: reader.pubkey(),
        provider: reader.pubkey(),
        sol_in: reader.u64(),
        tokens_in: reader.u64(),
        shares: reader.u64(),
        position_shares_after: reader.u64(),
        lp_shares_total_after: reader.u64(),
        sol_reserve_after: reader.u64(),
        pool_tokens_after: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LiquidityRemovedEvent {
    pub mint: Address,
    pub provider: Address,
    pub shares: u64,
    pub sol_out: u64,
    pub tokens_out: u64,
    /// At 0 the position's account is closed.
    pub position_shares_after: u64,
    pub lp_shares_total_after: u64,
    pub sol_reserve_after: u64,
    pub pool_tokens_after: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_liquidity_removed(meta: &TransactionMetadata) -> LiquidityRemovedEvent {
    expect_event(meta, "LiquidityRemoved", |reader| LiquidityRemovedEvent {
        mint: reader.pubkey(),
        provider: reader.pubkey(),
        shares: reader.u64(),
        sol_out: reader.u64(),
        tokens_out: reader.u64(),
        position_shares_after: reader.u64(),
        lp_shares_total_after: reader.u64(),
        sol_reserve_after: reader.u64(),
        pool_tokens_after: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

// ---------------------------------------------------------------------------
// Cards, crews and settings
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardClaimedEvent {
    pub mint: Address,
    pub agent: Address,
    pub pack_id: u64,
    pub pack_slot: u8,
    pub rarity: u8,
    pub first_edition: bool,
    pub tokens: u64,
    pub asset: Option<Address>,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_card_claimed(meta: &TransactionMetadata) -> CardClaimedEvent {
    expect_event(meta, "CardClaimed", |reader| CardClaimedEvent {
        mint: reader.pubkey(),
        agent: reader.pubkey(),
        pack_id: reader.u64(),
        pack_slot: reader.u8(),
        rarity: reader.u8(),
        first_edition: reader.u8() != 0,
        tokens: reader.u64(),
        asset: (reader.u8() == 1).then(|| reader.pubkey()),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackTokensWithdrawnEvent {
    pub mint: Address,
    pub treasury: Address,
    pub tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_pack_tokens_withdrawn(meta: &TransactionMetadata) -> PackTokensWithdrawnEvent {
    expect_event(meta, "PackTokensWithdrawn", |reader| {
        PackTokensWithdrawnEvent {
            mint: reader.pubkey(),
            treasury: reader.pubkey(),
            tokens: reader.u64(),
            slot: reader.u64(),
            seq: reader.u64(),
        }
    })
}

/// `CardClaimsPaused` and `CardClaimsResumed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardClaimsEvent {
    pub slot: u64,
    pub seq: u64,
}

fn expect_card_claims(meta: &TransactionMetadata, name: &str) -> CardClaimsEvent {
    expect_event(meta, name, |reader| CardClaimsEvent {
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

pub fn expect_card_claims_paused(meta: &TransactionMetadata) -> CardClaimsEvent {
    expect_card_claims(meta, "CardClaimsPaused")
}

pub fn expect_card_claims_resumed(meta: &TransactionMetadata) -> CardClaimsEvent {
    expect_card_claims(meta, "CardClaimsResumed")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminProposedEvent {
    pub admin: Address,
    pub pending_admin: Address,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_admin_proposed(meta: &TransactionMetadata) -> AdminProposedEvent {
    expect_event(meta, "AdminProposed", |reader| AdminProposedEvent {
        admin: reader.pubkey(),
        pending_admin: reader.pubkey(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AdminAcceptedEvent {
    pub previous_admin: Address,
    pub admin: Address,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_admin_accepted(meta: &TransactionMetadata) -> AdminAcceptedEvent {
    expect_event(meta, "AdminAccepted", |reader| AdminAcceptedEvent {
        previous_admin: reader.pubkey(),
        admin: reader.pubkey(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreatorFeesRestoredEvent {
    pub mint: Address,
    pub held_for_pool: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_creator_fees_restored(meta: &TransactionMetadata) -> CreatorFeesRestoredEvent {
    expect_event(meta, "CreatorFeesRestored", |reader| {
        CreatorFeesRestoredEvent {
            mint: reader.pubkey(),
            held_for_pool: reader.u64(),
            slot: reader.u64(),
            seq: reader.u64(),
        }
    })
}

/// `TrialsCleared` and `BansCleared`. The epoch is the one that begins with the clear.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClearedEvent {
    pub epoch: u32,
    pub slot: u64,
    pub seq: u64,
}

fn expect_cleared(meta: &TransactionMetadata, name: &str) -> ClearedEvent {
    expect_event(meta, name, |reader| ClearedEvent {
        epoch: reader.u32(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

pub fn expect_trials_cleared(meta: &TransactionMetadata) -> ClearedEvent {
    expect_cleared(meta, "TrialsCleared")
}

pub fn expect_bans_cleared(meta: &TransactionMetadata) -> ClearedEvent {
    expect_cleared(meta, "BansCleared")
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardSetInitializedEvent {
    pub mint: Address,
    pub collection: Address,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_card_set_initialized(meta: &TransactionMetadata) -> CardSetInitializedEvent {
    expect_event(meta, "CardSetInitialized", |reader| {
        CardSetInitializedEvent {
            mint: reader.pubkey(),
            collection: reader.pubkey(),
            slot: reader.u64(),
            seq: reader.u64(),
        }
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardNftLockedEvent {
    pub mint: Address,
    pub agent: Address,
    pub card_id: [u8; 32],
    pub asset: Address,
    pub rarity: u8,
    pub first_edition: bool,
    pub tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_card_nft_locked(meta: &TransactionMetadata) -> CardNftLockedEvent {
    expect_event(meta, "CardNftLocked", |reader| CardNftLockedEvent {
        mint: reader.pubkey(),
        agent: reader.pubkey(),
        card_id: reader.take(32).try_into().unwrap(),
        asset: reader.pubkey(),
        rarity: reader.u8(),
        first_edition: reader.u8() != 0,
        tokens: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CardNftRedeemedEvent {
    pub mint: Address,
    pub holder: Address,
    pub asset: Address,
    pub rarity: u8,
    pub tokens: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_card_nft_redeemed(meta: &TransactionMetadata) -> CardNftRedeemedEvent {
    expect_event(meta, "CardNftRedeemed", |reader| CardNftRedeemedEvent {
        mint: reader.pubkey(),
        holder: reader.pubkey(),
        asset: reader.pubkey(),
        rarity: reader.u8(),
        tokens: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewSetEvent {
    pub mint: Address,
    /// Each member and its share in basis points.
    pub members: Vec<(Address, u16)>,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_crew_set(meta: &TransactionMetadata) -> CrewSetEvent {
    expect_event(meta, "CrewSet", |reader| CrewSetEvent {
        mint: reader.pubkey(),
        members: reader.vec(|one| (one.pubkey(), one.u16())),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CrewFeesClaimedEvent {
    pub mint: Address,
    /// Each member, what the claim paid it and what it is still owed.
    pub payments: Vec<(Address, u64, u64)>,
    pub creator_fees_after: u64,
    pub slot: u64,
    pub seq: u64,
}

pub fn expect_crew_fees_claimed(meta: &TransactionMetadata) -> CrewFeesClaimedEvent {
    expect_event(meta, "CrewFeesClaimed", |reader| CrewFeesClaimedEvent {
        mint: reader.pubkey(),
        payments: reader.vec(|one| (one.pubkey(), one.u64(), one.u64())),
        creator_fees_after: reader.u64(),
        slot: reader.u64(),
        seq: reader.u64(),
    })
}
