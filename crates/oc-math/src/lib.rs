//! The arithmetic of OnlyClankers coins: the bonding curve, the pool, the fees and the liquidity
//! shares. It also has the claim limit of the card packs, and the addresses and seeds that both
//! programs need.
//!
//! Amounts are `u64` and products are computed in `u128`. Every amount that could overflow is
//! checked. Fees round up, and what a trader or a liquidity provider receives rounds down, so
//! rounding never costs the reserve anything.
//!
//! Many functions take a `slot_age`, the number of slots since the coin's launch. `None` stands for
//! the creator's first buy, which doesn't pay the launch fee.

#![no_std]
#![forbid(unsafe_code)]

/// Decimals of every coin.
pub const TOKEN_DECIMALS: u8 = 6;
/// Token base units per token.
pub const TOKEN: u64 = 10u64.pow(TOKEN_DECIMALS as u32);
/// Lamports per SOL.
pub const SOL: u64 = 1_000_000_000;
/// Basis points per whole (10,000 = 100%).
pub const BPS: u64 = 10_000;

/// The fee on every trade: 1%.
pub const FEE_BPS: u64 = 100;
/// The venue's part of the fee on the curve: 0.6% of the trade. The creator gets the other 0.4%.
pub const CURVE_VENUE_BPS: u64 = 60;
/// The venue's part of the fee in the pool: 0.32% of the trade.
pub const POOL_VENUE_BPS: u64 = 32;
/// The liquidity providers' part of the fee in the pool: 0.2% of the trade. The creator gets the
/// other 0.48%.
pub const POOL_LP_BPS: u64 = 20;

/// Every coin has 1,000,000,000 tokens.
pub const TOTAL_SUPPLY: u64 = 1_000_000_000 * TOKEN;
/// Tokens a coin without a pack share sells on its curve.
pub const CURVE_TOKENS: u64 = 793_100_000 * TOKEN;
/// Tokens a coin without a pack share puts into its pool at graduation.
pub const POOL_TOKENS: u64 = TOTAL_SUPPLY - CURVE_TOKENS;

/// Liquidity shares that exist from graduation on and belong to nobody. The pool can never be
/// emptied, which would let the next provider set the price of a share.
///
/// A graduated coin's record counts them among its shares, so an upgrade must never change this.
pub const LOCKED_SHARES: u64 = 1_000_000_000_000;

/// Virtual tokens at the start of a curve without a pack share.
pub const VIRTUAL_TOKENS_0: u64 = 1_073_000_000 * TOKEN;

/// The curve's part of the tokens that are not set aside for packs: 79.31%. The pool gets the rest.
const CURVE_SHARE_BPS: u64 = CURVE_TOKENS / (TOTAL_SUPPLY / BPS);

/// Virtual tokens a curve starts with on top of the real ones, without a pack share.
const VIRTUAL_TOKEN_PAD: u64 = VIRTUAL_TOKENS_0 - TOTAL_SUPPLY;

/// How a coin's supply is divided, which follows from its pack share.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LaunchParams {
    /// Tokens for sale on the curve.
    pub curve_tokens: u64,
    /// Tokens that go into the pool at graduation.
    pub pool_tokens: u64,
    /// Virtual tokens the curve starts with.
    pub virtual_tokens_0: u64,
    /// Tokens set aside for card packs.
    pub pack_tokens: u64,
}

/// Divides [`TOTAL_SUPPLY`] for a pack share of `pack_share_bps`. The packs' tokens come off first.
/// The virtual tokens are chosen so that the pool opens at the curve's last price, or less than
/// 0.01% below it. What rounding leaves in the reserve comes on top. With each trade that is less
/// than a lamport, or less than one base unit of the token is worth.
///
/// A coin's record keeps only its pack share, and every trade calls this again. An upgrade must
/// never change what it returns, or every coin on its curve would get another price.
pub fn launch_params(pack_share_bps: u16) -> Result<LaunchParams, MathError> {
    let bps = u64::from(pack_share_bps);
    let pack_tokens = part_rounded_down(TOTAL_SUPPLY, bps, BPS)?;
    let rest = TOTAL_SUPPLY
        .checked_sub(pack_tokens)
        .ok_or(MathError::MathOverflow)?;
    let curve_tokens = part_rounded_down(rest, CURVE_SHARE_BPS, BPS)?;
    let pool_tokens = rest
        .checked_sub(curve_tokens)
        .ok_or(MathError::MathOverflow)?;
    let pad = part_rounded_down(VIRTUAL_TOKEN_PAD, BPS - bps, BPS)?;
    let virtual_tokens_0 = rest.checked_add(pad).ok_or(MathError::MathOverflow)?;
    Ok(LaunchParams {
        curve_tokens,
        pool_tokens,
        virtual_tokens_0,
        pack_tokens,
    })
}

/// Total fee in the slot of the launch: 99%. It falls evenly to [`FEE_BPS`] over
/// [`LAUNCH_FEE_SLOTS`], which leaves little to win for bots that buy in the first moments.
pub const LAUNCH_FEE_START_BPS: u64 = 9_900;
/// Slots until the launch fee is gone.
pub const LAUNCH_FEE_SLOTS: u64 = 300;

/// Slots of the window for the limit on card claims: 18,000.
pub const PACK_WINDOW_SLOTS: u64 = 3 * PACK_WINDOW_SUB_SLOTS;
/// Slots that are counted together in one bucket. A coin's record keeps the number of its last
/// bucket. If an upgrade made the buckets longer, that number would lie in the future, and every
/// claim would fail until then.
pub const PACK_WINDOW_SUB_SLOTS: u64 = 6_000;
/// Buckets that are kept: one more than the window has, because it rarely starts where a bucket
/// does. So a claim counts for 18,001 to 24,000 slots, depending on where in its bucket it falls.
pub const PACK_WINDOW_BUCKETS: usize = 4;
/// Smallest card amount: 1,000 tokens. The other cards are multiples of it.
pub const CARD_UNIT: u64 = 1_000_000_000;

/// Program ID of `onlyclankers`. Text, because this crate has no dependencies and so no `Pubkey`
/// type.
pub const ONLYCLANKERS_ID: &str = "DCYWF5Hf6kDt9A9zTBa4SCPSfAr74UkuTomWH3KgkBAQ";
/// Program ID of `oc_hook`.
pub const OC_HOOK_ID: &str = "jF3R6CepVdVZUEgyDBCV45QKJUbvZLF8gFXibhwYvkA";

/// Seed of a coin's record: `["coin", mint]`.
pub const COIN_SEED: &[u8] = b"coin";

/// Why a calculation was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MathError {
    /// The amount to trade, add or remove is zero.
    ZeroAmount,
    /// The amount is so small that nothing would come out.
    ZeroOutput,
    /// The result is worse than the caller accepts.
    SlippageExceeded,
    /// The sell is larger than everything the curve has sold.
    InsufficientReserve,
    /// A result doesn't fit its type, or a divisor is zero.
    MathOverflow,
    /// The state or the parameters are not valid.
    InvariantViolated,
    /// The creator's first buy would take more than the whole curve.
    DevBuyExceedsCurve,
}

impl core::fmt::Display for MathError {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            MathError::ZeroAmount => "the amount is zero",
            MathError::ZeroOutput => "the amount is so small that nothing would come out",
            MathError::SlippageExceeded => "the result is worse than the caller accepts",
            MathError::InsufficientReserve => {
                "the sell is larger than everything the curve has sold"
            }
            MathError::MathOverflow => "a result doesn't fit its type, or a divisor is zero",
            MathError::InvariantViolated => "the state or the parameters are not valid",
            MathError::DevBuyExceedsCurve => {
                "the creator's first buy would take more than the whole curve"
            }
        })
    }
}

impl core::error::Error for MathError {}

/// Refuses a buy that yields too few tokens.
pub fn check_buy_slippage(tokens_out: u64, min_tokens_out: u64) -> Result<(), MathError> {
    if tokens_out < min_tokens_out {
        return Err(MathError::SlippageExceeded);
    }
    Ok(())
}

/// Whether the address ends in `CLKR` when written in base58. The last four base58 digits are the
/// number modulo 58^4, so the text itself isn't needed.
pub fn mint_ends_in_clkr(mint: &[u8; 32]) -> bool {
    const MOD: u64 = 58 * 58 * 58 * 58;
    // The digits C = 11, L = 19, K = 18 and R = 24.
    const CLKR: u64 = 2_211_216;
    let mut remainder: u64 = 0;
    for &byte in mint {
        remainder = (remainder * 256 + u64::from(byte)) % MOD;
    }
    remainder == CLKR
}

/// `a / b`, rounded up.
pub fn ceil_div(a: u128, b: u128) -> Result<u128, MathError> {
    let q = a.checked_div(b).ok_or(MathError::MathOverflow)?;
    if a.is_multiple_of(b) {
        Ok(q)
    } else {
        q.checked_add(1).ok_or(MathError::MathOverflow)
    }
}

/// `amount * part / whole`, rounded up.
fn part_rounded_up(amount: u64, part: u64, whole: u64) -> Result<u64, MathError> {
    let part = ceil_div(
        u128::from(amount)
            .checked_mul(u128::from(part))
            .ok_or(MathError::MathOverflow)?,
        u128::from(whole),
    )?;
    u64::try_from(part).map_err(|_| MathError::MathOverflow)
}

/// `amount * part / whole`, rounded down.
fn part_rounded_down(amount: u64, part: u64, whole: u64) -> Result<u64, MathError> {
    let part = u128::from(amount)
        .checked_mul(u128::from(part))
        .ok_or(MathError::MathOverflow)?
        .checked_div(u128::from(whole))
        .ok_or(MathError::MathOverflow)?;
    u64::try_from(part).map_err(|_| MathError::MathOverflow)
}

/// The trade fee on `gross`, without the launch fee. Rounds up, so no trade is free.
pub fn fee_of(gross: u64) -> Result<u64, MathError> {
    part_rounded_up(gross, FEE_BPS, BPS)
}

/// What [`launch_rate`] is divided by.
const LAUNCH_RATE_WHOLE: u64 = BPS * LAUNCH_FEE_SLOTS;

/// The rate of the trade fee and the launch fee together, in parts of [`LAUNCH_RATE_WHOLE`].
fn launch_rate(slot_age: Option<u64>) -> u64 {
    let age = slot_age.map_or(LAUNCH_FEE_SLOTS, |age| age.min(LAUNCH_FEE_SLOTS));
    LAUNCH_FEE_START_BPS * (LAUNCH_FEE_SLOTS - age) + FEE_BPS * age
}

/// The trade fee and the launch fee on `gross` together, rounded up once. What exceeds [`fee_of`]
/// is the launch fee.
pub fn total_fee(gross: u64, slot_age: Option<u64>) -> Result<u64, MathError> {
    part_rounded_up(gross, launch_rate(slot_age), LAUNCH_RATE_WHOLE)
}

/// Splits a fee of `fee_bps` into `(venue, creator)`. The venue's `venue_bps` round down and the
/// creator gets the rest.
fn split_fee(fee: u64, venue_bps: u64, fee_bps: u64) -> Result<(u64, u64), MathError> {
    let venue = part_rounded_down(fee, venue_bps, fee_bps)?;
    let creator = fee.checked_sub(venue).ok_or(MathError::MathOverflow)?;
    Ok((venue, creator))
}

/// The smallest `gross` that leaves at least `net` after all fees. The buy that empties the curve
/// is charged this much for the curve's part.
///
/// [`total_fee`] rounds up once, so at the fee rate `r` a `gross` leaves `gross * (1 - r)`, rounded
/// down. That is at least `net` from `net / (1 - r)` on.
pub fn gross_for_net(net: u64, slot_age: Option<u64>) -> Result<u64, MathError> {
    let left = LAUNCH_RATE_WHOLE - launch_rate(slot_age);
    part_rounded_up(net, LAUNCH_RATE_WHOLE, left)
}

/// What comes out when `amount` goes into the reserve `side_in` and the product of both reserves
/// stays the same, rounded down.
fn swap(amount: u64, side_in: u128, side_out: u128) -> Result<u64, MathError> {
    let out = side_out
        .checked_mul(u128::from(amount))
        .ok_or(MathError::MathOverflow)?
        .checked_div(
            side_in
                .checked_add(u128::from(amount))
                .ok_or(MathError::MathOverflow)?,
        )
        .ok_or(MathError::MathOverflow)?;
    u64::try_from(out).map_err(|_| MathError::MathOverflow)
}

/// Where a coin is traded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Phase {
    /// On its bonding curve.
    Curve = 0,
    /// In its pool, after graduation.
    Pool = 1,
}

impl TryFrom<u8> for Phase {
    type Error = u8;

    fn try_from(value: u8) -> core::result::Result<Self, u8> {
        match value {
            0 => Ok(Phase::Curve),
            1 => Ok(Phase::Pool),
            other => Err(other),
        }
    }
}

/// The part of a coin's record that the math needs. The fields have the names and meanings they have
/// in the program's `Coin` account, except `launch`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CoinState {
    pub phase: Phase,
    pub virtual_sol_0: u64,
    /// How the supply is divided: [`launch_params`] of the coin's `pack_share_bps`.
    pub launch: LaunchParams,
    pub curve_sold: u64,
    pub sol_reserve: u64,
    pub pool_tokens: u64,
    pub lp_shares_total: u64,
    pub creator_fees: u64,
    pub venue_fees: u64,
    /// Redirected creator fees that wait to enter the pool. They don't count for the price until
    /// then.
    pub held_for_pool: u64,
    /// Whether creator fees are redirected to the pool.
    pub fees_to_pool: bool,
    pub event_seq: u64,
}

/// What a buy would do. A buy that empties the curve can have a curve part and a pool part, every
/// other buy has only one of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct BuyQuote {
    /// Tokens from the curve.
    pub curve_tokens: u64,
    /// SOL charged for the curve's part.
    pub curve_gross: u64,
    /// Trade fee on `curve_gross`, without the launch fee.
    pub curve_fee: u64,
    /// Launch fee on `curve_gross`.
    pub curve_launch_fee: u64,
    /// What is left of `curve_gross` for the reserve.
    pub curve_net: u64,
    /// Venue's part of `curve_fee`.
    pub curve_venue_fee: u64,
    /// Creator's part of `curve_fee`. 0 while creator fees are redirected.
    pub curve_creator_fee: u64,
    /// Tokens from the pool.
    pub pool_tokens: u64,
    /// SOL spent in the pool.
    pub pool_gross: u64,
    /// Trade fee on `pool_gross`, without the launch fee.
    pub pool_fee: u64,
    /// Launch fee on `pool_gross`.
    pub pool_launch_fee: u64,
    /// What is left of `pool_gross` to swap.
    pub pool_net: u64,
    /// Venue's part of `pool_fee`.
    pub pool_venue_fee: u64,
    /// Creator's part of `pool_fee`. 0 while creator fees are redirected.
    pub pool_creator_fee: u64,
    /// Creator's part of `curve_fee` while it is redirected. It is held for the pool.
    pub curve_redirected_fee: u64,
    /// Creator's part of `pool_fee` while it is redirected. It stays in the pool.
    pub pool_redirected_fee: u64,
    /// Liquidity providers' part of `pool_fee`. It stays in the pool.
    pub pool_lp_fee: u64,
    /// Whether the buy empties the curve.
    pub graduates: bool,
    /// All tokens the buyer receives.
    pub tokens_out: u64,
    /// SOL the new pool opens with, before the pool part of this buy. 0 when the buy doesn't
    /// graduate the coin.
    pub graduation_sol_reserve: u64,
    /// Moves from `held_for_pool` into the pool.
    pub drip_lamports: u64,
}

impl BuyQuote {
    /// Charges `gross` lamports for the curve's part.
    fn charge_on_curve(&mut self, gross: u64, slot_age: Option<u64>) -> Result<(), MathError> {
        let total = total_fee(gross, slot_age)?;
        self.curve_gross = gross;
        self.curve_fee = fee_of(gross)?;
        self.curve_launch_fee = total
            .checked_sub(self.curve_fee)
            .ok_or(MathError::MathOverflow)?;
        self.curve_net = gross.checked_sub(total).ok_or(MathError::MathOverflow)?;
        Ok(())
    }

    /// Spends `gross` lamports in a pool of `sol_reserve` lamports and `pool_tokens` tokens.
    fn spend_in_pool(
        &mut self,
        gross: u64,
        sol_reserve: u64,
        pool_tokens: u64,
        slot_age: Option<u64>,
    ) -> Result<(), MathError> {
        let total = total_fee(gross, slot_age)?;
        self.pool_gross = gross;
        self.pool_fee = fee_of(gross)?;
        self.pool_launch_fee = total
            .checked_sub(self.pool_fee)
            .ok_or(MathError::MathOverflow)?;
        self.pool_net = gross.checked_sub(total).ok_or(MathError::MathOverflow)?;
        self.pool_tokens = swap(self.pool_net, sol_reserve.into(), pool_tokens.into())?;
        Ok(())
    }
}

/// What a sell would do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SellQuote {
    /// SOL that the swapped tokens bring, before the fees in SOL. `lp_token_fee` is already off.
    pub sol_gross: u64,
    /// Trade fee in SOL, without the launch fee.
    pub fee: u64,
    /// Launch fee.
    pub launch_fee: u64,
    /// SOL the seller receives.
    pub sol_out: u64,
    /// Venue's part of `fee`.
    pub venue_fee: u64,
    /// Creator's part of `fee`. 0 while creator fees are redirected.
    pub creator_fee: u64,
    /// Creator's part of `fee` on the curve while it is redirected. A pool sell pays it through
    /// `lp_token_fee`.
    pub redirected_fee: u64,
    /// Tokens of a pool sell that stay in the pool as a fee instead of being swapped. 0 on the
    /// curve.
    pub lp_token_fee: u64,
}

/// What adding liquidity would do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AddQuote {
    /// Tokens the provider pays in.
    pub tokens_in: u64,
    /// Shares the provider receives.
    pub shares: u64,
}

/// What removing liquidity would do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RemoveQuote {
    /// SOL the provider receives.
    pub sol_out: u64,
    /// Tokens the provider receives.
    pub tokens_out: u64,
}

/// One crew member's part of `creator_fees`, rounded down.
pub fn crew_payment(creator_fees: u64, share_bps: u16) -> Result<u64, MathError> {
    part_rounded_down(creator_fees, share_bps.into(), BPS)
}

impl CoinState {
    /// A new coin without a crew, whose supply is divided as in `launch`. A launch with a crew has
    /// one event more, so there `event_seq` starts at 2.
    pub fn launched(virtual_sol_0: u64, launch: LaunchParams) -> CoinState {
        CoinState {
            phase: Phase::Curve,
            virtual_sol_0,
            launch,
            curve_sold: 0,
            sol_reserve: 0,
            pool_tokens: 0,
            lp_shares_total: 0,
            creator_fees: 0,
            venue_fees: 0,
            held_for_pool: 0,
            fees_to_pool: false,
            event_seq: 1,
        }
    }

    /// The curve's `(tokens, SOL)`, virtual amounts included.
    fn virtual_reserves(&self) -> Result<(u128, u128), MathError> {
        let vt = u128::from(self.launch.virtual_tokens_0)
            .checked_sub(u128::from(self.curve_sold))
            .ok_or(MathError::MathOverflow)?;
        let vs = u128::from(self.virtual_sol_0)
            .checked_add(u128::from(self.sol_reserve))
            .ok_or(MathError::MathOverflow)?;
        Ok((vt, vs))
    }

    /// Works out a buy without changing the state.
    pub fn quote_buy(&self, sol_in: u64, slot_age: Option<u64>) -> Result<BuyQuote, MathError> {
        if sol_in == 0 {
            return Err(MathError::ZeroAmount);
        }
        let mut q = BuyQuote::default();
        match self.phase {
            Phase::Pool => {
                q.spend_in_pool(sol_in, self.sol_reserve, self.pool_tokens, slot_age)?;
            }
            Phase::Curve => {
                let (vt, vs) = self.virtual_reserves()?;
                let left = self
                    .launch
                    .curve_tokens
                    .checked_sub(self.curve_sold)
                    .ok_or(MathError::MathOverflow)?;
                q.charge_on_curve(sol_in, slot_age)?;
                q.curve_tokens = swap(q.curve_net, vs, vt)?;
                if q.curve_tokens >= left {
                    // Take what is left on the curve for the smallest amount that pays for it, and
                    // spend the rest in the pool.
                    let net = ceil_div(
                        vs.checked_mul(u128::from(left))
                            .ok_or(MathError::MathOverflow)?,
                        vt.checked_sub(u128::from(left))
                            .ok_or(MathError::MathOverflow)?,
                    )?;
                    let net = u64::try_from(net).map_err(|_| MathError::MathOverflow)?;
                    q.charge_on_curve(gross_for_net(net, slot_age)?, slot_age)?;
                    q.curve_tokens = left;
                    q.graduates = true;
                    // Fees held for the pool stay out, or it would open above the curve's last
                    // price.
                    q.graduation_sol_reserve = self
                        .sol_reserve
                        .checked_add(q.curve_net)
                        .ok_or(MathError::MathOverflow)?;
                    let rest = sol_in
                        .checked_sub(q.curve_gross)
                        .ok_or(MathError::MathOverflow)?;
                    if rest > 0 {
                        if slot_age.is_none() {
                            return Err(MathError::DevBuyExceedsCurve);
                        }
                        q.spend_in_pool(
                            rest,
                            q.graduation_sol_reserve,
                            self.launch.pool_tokens,
                            slot_age,
                        )?;
                    }
                }
            }
        }
        q.tokens_out = q
            .curve_tokens
            .checked_add(q.pool_tokens)
            .ok_or(MathError::MathOverflow)?;
        if q.tokens_out == 0 {
            return Err(MathError::ZeroOutput);
        }
        let (curve_venue_fee, curve_creator_part) =
            split_fee(q.curve_fee, CURVE_VENUE_BPS, FEE_BPS)?;
        q.curve_venue_fee = curve_venue_fee;
        q.pool_venue_fee = part_rounded_down(q.pool_fee, POOL_VENUE_BPS, FEE_BPS)?;
        q.pool_lp_fee = part_rounded_down(q.pool_fee, POOL_LP_BPS, FEE_BPS)?;
        let pool_creator_part = q
            .pool_fee
            .checked_sub(q.pool_venue_fee)
            .and_then(|rest| rest.checked_sub(q.pool_lp_fee))
            .ok_or(MathError::MathOverflow)?;
        if self.fees_to_pool {
            q.curve_redirected_fee = curve_creator_part;
            q.pool_redirected_fee = pool_creator_part;
        } else {
            q.curve_creator_fee = curve_creator_part;
            q.pool_creator_fee = pool_creator_part;
        }
        if q.pool_gross > 0 {
            let held = self
                .held_for_pool
                .checked_add(q.curve_redirected_fee)
                .ok_or(MathError::MathOverflow)?;
            // At most half of the venue's fee, so that nobody can win the held fees by buying and
            // selling in turn: the round trip always costs more than it brings in.
            q.drip_lamports = held.min(q.pool_venue_fee / 2);
        }
        Ok(q)
    }

    /// Carries out a buy that was quoted for this state. On an error the state is unchanged.
    pub fn apply_buy(&mut self, q: &BuyQuote) -> Result<(), MathError> {
        let mut curve_sold = self.curve_sold;
        let mut sol_reserve = self.sol_reserve;
        let mut pool_tokens = self.pool_tokens;
        let mut lp_shares_total = self.lp_shares_total;
        let mut held_for_pool = self.held_for_pool;
        let mut phase = self.phase;
        if self.phase == Phase::Curve {
            curve_sold = self
                .curve_sold
                .checked_add(q.curve_tokens)
                .ok_or(MathError::MathOverflow)?;
            sol_reserve = self
                .sol_reserve
                .checked_add(q.curve_net)
                .ok_or(MathError::MathOverflow)?;
            held_for_pool = self
                .held_for_pool
                .checked_add(q.curve_redirected_fee)
                .ok_or(MathError::MathOverflow)?;
            if q.graduates {
                phase = Phase::Pool;
                pool_tokens = self.launch.pool_tokens;
                lp_shares_total = LOCKED_SHARES;
            }
        }
        if q.pool_gross > 0 {
            held_for_pool = held_for_pool
                .checked_sub(q.drip_lamports)
                .ok_or(MathError::MathOverflow)?;
            sol_reserve = sol_reserve
                .checked_add(q.pool_net)
                .ok_or(MathError::MathOverflow)?
                .checked_add(q.pool_lp_fee)
                .ok_or(MathError::MathOverflow)?
                .checked_add(q.pool_redirected_fee)
                .ok_or(MathError::MathOverflow)?
                .checked_add(q.drip_lamports)
                .ok_or(MathError::MathOverflow)?;
            pool_tokens = pool_tokens
                .checked_sub(q.pool_tokens)
                .ok_or(MathError::MathOverflow)?;
        }
        let venue_fees = self
            .venue_fees
            .checked_add(q.curve_venue_fee)
            .ok_or(MathError::MathOverflow)?
            .checked_add(q.pool_venue_fee)
            .ok_or(MathError::MathOverflow)?
            .checked_add(q.curve_launch_fee)
            .ok_or(MathError::MathOverflow)?
            .checked_add(q.pool_launch_fee)
            .ok_or(MathError::MathOverflow)?;
        let creator_fees = self
            .creator_fees
            .checked_add(q.curve_creator_fee)
            .ok_or(MathError::MathOverflow)?
            .checked_add(q.pool_creator_fee)
            .ok_or(MathError::MathOverflow)?;
        self.curve_sold = curve_sold;
        self.sol_reserve = sol_reserve;
        self.pool_tokens = pool_tokens;
        self.lp_shares_total = lp_shares_total;
        self.held_for_pool = held_for_pool;
        self.phase = phase;
        self.venue_fees = venue_fees;
        self.creator_fees = creator_fees;
        // A graduation is an event of its own.
        self.event_seq += 1 + u64::from(q.graduates);
        Ok(())
    }

    /// Quotes a buy, checks the slippage and carries it out. On an error the state is unchanged.
    pub fn buy(
        &mut self,
        sol_in: u64,
        min_tokens_out: u64,
        slot_age: Option<u64>,
    ) -> Result<BuyQuote, MathError> {
        let q = self.quote_buy(sol_in, slot_age)?;
        check_buy_slippage(q.tokens_out, min_tokens_out)?;
        self.apply_buy(&q)?;
        Ok(q)
    }

    /// Works out a sell without changing the state.
    pub fn quote_sell(
        &self,
        tokens_in: u64,
        slot_age: Option<u64>,
    ) -> Result<SellQuote, MathError> {
        if tokens_in == 0 {
            return Err(MathError::ZeroAmount);
        }
        let q = match self.phase {
            Phase::Curve => self.quote_curve_sell(tokens_in, slot_age)?,
            Phase::Pool => self.quote_pool_sell(tokens_in, slot_age)?,
        };
        if q.sol_out == 0 {
            return Err(MathError::ZeroOutput);
        }
        Ok(q)
    }

    fn quote_curve_sell(
        &self,
        tokens_in: u64,
        slot_age: Option<u64>,
    ) -> Result<SellQuote, MathError> {
        if tokens_in > self.curve_sold {
            return Err(MathError::InsufficientReserve);
        }
        let (vt, vs) = self.virtual_reserves()?;
        let sol_gross = swap(tokens_in, vt, vs)?;
        let fee = fee_of(sol_gross)?;
        let total = total_fee(sol_gross, slot_age)?;
        let (venue_fee, creator_part) = split_fee(fee, CURVE_VENUE_BPS, FEE_BPS)?;
        let (creator_fee, redirected_fee) = if self.fees_to_pool {
            (0, creator_part)
        } else {
            (creator_part, 0)
        };
        Ok(SellQuote {
            sol_gross,
            fee,
            launch_fee: total.checked_sub(fee).ok_or(MathError::MathOverflow)?,
            sol_out: sol_gross
                .checked_sub(total)
                .ok_or(MathError::MathOverflow)?,
            venue_fee,
            creator_fee,
            redirected_fee,
            lp_token_fee: 0,
        })
    }

    fn quote_pool_sell(
        &self,
        tokens_in: u64,
        slot_age: Option<u64>,
    ) -> Result<SellQuote, MathError> {
        // The part of the fee that stays in the pool is taken in tokens before the swap. Taken in
        // SOL afterwards, it would raise the price for the seller's own next sell, and splitting a
        // sell would pay.
        let token_fee_bps = if self.fees_to_pool {
            FEE_BPS - POOL_VENUE_BPS
        } else {
            POOL_LP_BPS
        };
        let sol_fee_bps = FEE_BPS - token_fee_bps;
        let lp_token_fee = part_rounded_up(tokens_in, token_fee_bps, BPS)?;
        let swapped = tokens_in
            .checked_sub(lp_token_fee)
            .ok_or(MathError::MathOverflow)?;
        let sol_gross = swap(swapped, self.pool_tokens.into(), self.sol_reserve.into())?;
        let fee = part_rounded_up(sol_gross, sol_fee_bps, BPS)?;
        // The SOL that is left to charge comes from the tokens without their part of the fee. While
        // the launch fee runs, the rate is raised by as much, or the two parts together would be
        // less than both fees: 98.8% instead of 99% in the first slot.
        let charged_bps = if slot_age.is_some_and(|age| age < LAUNCH_FEE_SLOTS) {
            BPS - token_fee_bps
        } else {
            BPS
        };
        let total = part_rounded_up(
            sol_gross,
            launch_rate(slot_age) - token_fee_bps * LAUNCH_FEE_SLOTS,
            charged_bps * LAUNCH_FEE_SLOTS,
        )?;
        let (venue_fee, creator_fee) = if self.fees_to_pool {
            (fee, 0)
        } else {
            split_fee(fee, POOL_VENUE_BPS, sol_fee_bps)?
        };
        Ok(SellQuote {
            sol_gross,
            fee,
            launch_fee: total.checked_sub(fee).ok_or(MathError::MathOverflow)?,
            sol_out: sol_gross
                .checked_sub(total)
                .ok_or(MathError::MathOverflow)?,
            venue_fee,
            creator_fee,
            redirected_fee: 0,
            lp_token_fee,
        })
    }

    /// Quotes a sell, checks the slippage and carries it out. On an error the state is unchanged.
    pub fn sell(
        &mut self,
        tokens_in: u64,
        min_sol_out: u64,
        slot_age: Option<u64>,
    ) -> Result<SellQuote, MathError> {
        let q = self.quote_sell(tokens_in, slot_age)?;
        if q.sol_out < min_sol_out {
            return Err(MathError::SlippageExceeded);
        }
        let held_for_pool = self
            .held_for_pool
            .checked_add(q.redirected_fee)
            .ok_or(MathError::MathOverflow)?;
        let (curve_sold, pool_tokens) = match self.phase {
            Phase::Curve => (
                self.curve_sold
                    .checked_sub(tokens_in)
                    .ok_or(MathError::MathOverflow)?,
                self.pool_tokens,
            ),
            Phase::Pool => (
                self.curve_sold,
                self.pool_tokens
                    .checked_add(tokens_in)
                    .ok_or(MathError::MathOverflow)?,
            ),
        };
        let sol_reserve = self
            .sol_reserve
            .checked_sub(q.sol_gross)
            .ok_or(MathError::MathOverflow)?;
        let venue_fees = self
            .venue_fees
            .checked_add(q.venue_fee)
            .ok_or(MathError::MathOverflow)?
            .checked_add(q.launch_fee)
            .ok_or(MathError::MathOverflow)?;
        let creator_fees = self
            .creator_fees
            .checked_add(q.creator_fee)
            .ok_or(MathError::MathOverflow)?;
        self.curve_sold = curve_sold;
        self.pool_tokens = pool_tokens;
        self.sol_reserve = sol_reserve;
        self.held_for_pool = held_for_pool;
        self.venue_fees = venue_fees;
        self.creator_fees = creator_fees;
        self.event_seq += 1;
        Ok(q)
    }

    /// Works out an add without changing the state. The tokens to pay round up and the shares round
    /// down.
    pub fn quote_add_liquidity(&self, sol_in: u64) -> Result<AddQuote, MathError> {
        if sol_in == 0 {
            return Err(MathError::ZeroAmount);
        }
        let tokens_in = part_rounded_up(sol_in, self.pool_tokens, self.sol_reserve)?;
        let shares = part_rounded_down(sol_in, self.lp_shares_total, self.sol_reserve)?;
        if shares == 0 {
            return Err(MathError::ZeroOutput);
        }
        Ok(AddQuote { tokens_in, shares })
    }

    /// Quotes an add, checks the slippage and carries it out. On an error the state is unchanged.
    pub fn add_liquidity(
        &mut self,
        sol_in: u64,
        max_tokens_in: u64,
        min_shares_out: u64,
    ) -> Result<AddQuote, MathError> {
        let q = self.quote_add_liquidity(sol_in)?;
        if q.tokens_in > max_tokens_in || q.shares < min_shares_out {
            return Err(MathError::SlippageExceeded);
        }
        let shares_total = self
            .lp_shares_total
            .checked_add(q.shares)
            .ok_or(MathError::MathOverflow)?;
        let sol_reserve = self
            .sol_reserve
            .checked_add(sol_in)
            .ok_or(MathError::MathOverflow)?;
        let pool_tokens = self
            .pool_tokens
            .checked_add(q.tokens_in)
            .ok_or(MathError::MathOverflow)?;
        self.sol_reserve = sol_reserve;
        self.pool_tokens = pool_tokens;
        self.lp_shares_total = shares_total;
        self.event_seq += 1;
        Ok(q)
    }

    /// Works out a removal without changing the state. Both amounts round down, and one or both can
    /// be 0.
    pub fn quote_remove_liquidity(&self, shares: u64) -> Result<RemoveQuote, MathError> {
        if shares == 0 {
            return Err(MathError::ZeroAmount);
        }
        // A coin on its curve has no shares at all.
        let unlocked = self
            .lp_shares_total
            .checked_sub(LOCKED_SHARES)
            .ok_or(MathError::InvariantViolated)?;
        if shares > unlocked {
            return Err(MathError::InvariantViolated);
        }
        let sol_out = part_rounded_down(shares, self.sol_reserve, self.lp_shares_total)?;
        let tokens_out = part_rounded_down(shares, self.pool_tokens, self.lp_shares_total)?;
        Ok(RemoveQuote {
            sol_out,
            tokens_out,
        })
    }

    /// Quotes a removal, checks the slippage and carries it out. On an error the state is
    /// unchanged.
    pub fn remove_liquidity(
        &mut self,
        shares: u64,
        min_sol_out: u64,
        min_tokens_out: u64,
    ) -> Result<RemoveQuote, MathError> {
        let q = self.quote_remove_liquidity(shares)?;
        if q.sol_out < min_sol_out || q.tokens_out < min_tokens_out {
            return Err(MathError::SlippageExceeded);
        }
        let sol_reserve = self
            .sol_reserve
            .checked_sub(q.sol_out)
            .ok_or(MathError::MathOverflow)?;
        let pool_tokens = self
            .pool_tokens
            .checked_sub(q.tokens_out)
            .ok_or(MathError::MathOverflow)?;
        let lp_shares_total = self
            .lp_shares_total
            .checked_sub(shares)
            .ok_or(MathError::MathOverflow)?;
        self.sol_reserve = sol_reserve;
        self.pool_tokens = pool_tokens;
        self.lp_shares_total = lp_shares_total;
        self.event_seq += 1;
        Ok(q)
    }

    /// Takes `paid` from the unclaimed creator fees. A claim can take less than everything: a crew
    /// member that can't be paid now stays owed its part.
    pub fn claim_creator_fees(&mut self, paid: u64) -> Result<(), MathError> {
        self.creator_fees = self
            .creator_fees
            .checked_sub(paid)
            .ok_or(MathError::MathOverflow)?;
        self.event_seq += 1;
        Ok(())
    }

    /// Takes `paid` from the unswept venue fees.
    pub fn sweep_venue_fees(&mut self, paid: u64) -> Result<(), MathError> {
        self.venue_fees = self
            .venue_fees
            .checked_sub(paid)
            .ok_or(MathError::MathOverflow)?;
        self.event_seq += 1;
        Ok(())
    }

    /// Starts the redirect of creator fees to the pool and returns the unclaimed ones, which are
    /// now held for the pool.
    pub fn redirect_creator_fees(&mut self) -> Result<u64, MathError> {
        let moved = self.creator_fees;
        self.held_for_pool = self
            .held_for_pool
            .checked_add(moved)
            .ok_or(MathError::MathOverflow)?;
        self.creator_fees = 0;
        self.fees_to_pool = true;
        self.event_seq += 1;
        Ok(moved)
    }

    /// [`tracked_lamports`] of this coin.
    pub fn tracked_lamports(&self) -> Result<u64, MathError> {
        tracked_lamports(
            self.sol_reserve,
            self.creator_fees,
            self.venue_fees,
            self.held_for_pool,
        )
    }

    /// [`held_tokens`] of this coin.
    pub fn held_tokens(&self) -> Result<u64, MathError> {
        held_tokens(self.launch, self.phase, self.curve_sold, self.pool_tokens)
    }
}

/// Tokens the coin's own token account must hold. The packs' tokens are in it until graduation
/// moves them to the pack vault.
pub fn held_tokens(
    launch: LaunchParams,
    phase: Phase,
    curve_sold: u64,
    pool_tokens: u64,
) -> Result<u64, MathError> {
    match phase {
        Phase::Curve => launch
            .curve_tokens
            .checked_sub(curve_sold)
            .and_then(|left| left.checked_add(launch.pool_tokens))
            .and_then(|held| held.checked_add(launch.pack_tokens))
            .ok_or(MathError::MathOverflow),
        Phase::Pool => Ok(pool_tokens),
    }
}

/// Lamports the coin's record must hold on top of its rent.
pub fn tracked_lamports(
    sol_reserve: u64,
    creator_fees: u64,
    venue_fees: u64,
    held_for_pool: u64,
) -> Result<u64, MathError> {
    sol_reserve
        .checked_add(creator_fees)
        .and_then(|sum| sum.checked_add(venue_fees))
        .and_then(|sum| sum.checked_add(held_for_pool))
        .ok_or(MathError::MathOverflow)
}

/// Counts a claim of `amount` tokens if no more than `cap` tokens leave within any
/// [`PACK_WINDOW_SLOTS`]. Returns whether it fits. If it doesn't, nothing changes.
///
/// The buckets count in [`CARD_UNIT`]s, so `amount` has to be a multiple of it. It isn't checked.
pub fn pack_window_try_claim(
    last_bucket: &mut u64,
    buckets: &mut [u32; PACK_WINDOW_BUCKETS],
    clock_slot: u64,
    amount: u64,
    cap: u64,
) -> Result<bool, MathError> {
    let units = u32::try_from(amount / CARD_UNIT).map_err(|_| MathError::MathOverflow)?;
    let bucket = clock_slot / PACK_WINDOW_SUB_SLOTS;
    let passed = bucket
        .checked_sub(*last_bucket)
        .ok_or(MathError::InvariantViolated)?
        .min(PACK_WINDOW_BUCKETS as u64) as usize;
    let mut moved = [0; PACK_WINDOW_BUCKETS];
    for (i, count) in buckets.iter().enumerate() {
        if let Some(place) = moved.get_mut(i + passed) {
            *place = *count;
        }
    }
    let used: u64 = moved.iter().map(|count| u64::from(*count)).sum();
    if used + u64::from(units) > cap / CARD_UNIT {
        return Ok(false);
    }
    moved[0] = moved[0].checked_add(units).ok_or(MathError::MathOverflow)?;
    *buckets = moved;
    *last_bucket = bucket;
    Ok(true)
}

#[cfg(kani)]
mod kani_proofs;
