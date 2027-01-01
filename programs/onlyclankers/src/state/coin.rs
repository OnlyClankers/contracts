use anchor_lang::prelude::*;

use crate::constants::{BPS, COIN_SEED, PACK_VAULT_SEED, ULTRA_RARE_TOKENS};
use crate::errors::OcError;
use crate::utils::token_balance;

pub use oc_math::Phase;

/// A coin's record, at `["coin", mint]`. The account also holds the coin's SOL: the reserve, the
/// unclaimed fees and the fees held for the pool.
#[account]
#[derive(Default, InitSpace)]
pub struct Coin {
    /// Bump of this account's address.
    pub bump: u8,
    /// Bump of the pack vault's address, `["pack_vault", mint]`.
    pub pack_vault_bump: u8,
    /// The coin's mint.
    pub mint: Pubkey,
    /// Agent that launched the coin. It receives the creator fees unless a crew shares them.
    pub creator: Pubkey,
    /// Curve = 0, Pool = 1.
    pub phase: u8,
    /// Virtual SOL the curve started with, in lamports.
    pub virtual_sol_0: u64,
    /// Tokens the curve has sold and not bought back.
    pub curve_sold: u64,
    /// SOL that backs the price, in lamports: the curve's until graduation, then the pool's.
    pub sol_reserve: u64,
    /// Tokens in the pool, 0 on the curve.
    pub pool_tokens: u64,
    /// Creator fees not yet claimed, in lamports.
    pub creator_fees: u64,
    /// Venue fees not yet swept to the treasury, in lamports.
    pub venue_fees: u64,
    /// Number of the coin's next event.
    pub event_seq: u64,
    /// SHA-256 of the picture.
    pub image_hash: [u8; 32],
    /// SHA-256 of the description.
    pub description_hash: [u8; 32],
    /// Slot of the launch.
    pub launch_slot: u64,
    /// Slot of the graduation, 0 until then.
    pub graduation_slot: u64,
    /// Bump of the coin's own token account.
    pub token_account_bump: u8,
    /// Whether a crew shares the creator fees.
    pub crew: bool,
    /// Share of the supply set aside for card packs at launch, in basis points.
    pub pack_share_bps: u16,
    /// Liquidity shares of the pool, the locked ones included.
    pub lp_shares_total: u64,
    /// Redirected creator fees that wait to enter the pool, in lamports. Each pool buy moves a part
    /// of them.
    pub held_for_pool: u64,
    /// Whether creator fees are redirected to the pool.
    pub fees_to_pool: bool,
    /// Rent of this account, which stays in it on top of everything the coin owes: the rent-exempt
    /// minimum at launch, and what sells had to leave behind after Solana raised it.
    pub rent_floor: u64,
    /// Newest bucket of `pack_window_buckets`: the slot divided by 6,000.
    pub pack_window_last_bucket: u64,
    /// Tokens claimed from the pack vault in the last four buckets, newest first, in units of
    /// 1,000 tokens.
    pub pack_window_buckets: [u32; oc_math::PACK_WINDOW_BUCKETS],
    /// Room for later fields.
    pub _reserved: [u64; 8],
}

impl Coin {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;

    pub fn phase(&self) -> Result<Phase> {
        Phase::try_from(self.phase).map_err(|_| error!(OcError::InvariantViolated))
    }

    /// Refuses a coin that is still on its curve.
    pub fn check_graduated(&self) -> Result<()> {
        require!(self.phase()? == Phase::Pool, OcError::NotGraduated);
        Ok(())
    }

    /// Refuses to pay `tokens` from the pack vault when it doesn't hold them. The vault gets its
    /// tokens at the graduation.
    pub fn check_pack_vault_holds(&self, pack_vault: &AccountInfo, tokens: u64) -> Result<()> {
        require!(self.pack_share_bps > 0, OcError::NoPackVault);
        self.check_graduated()?;
        require!(
            token_balance(pack_vault)? >= tokens,
            OcError::InsufficientPackTokens
        );
        Ok(())
    }

    /// Counts tokens that a card claim takes from the pack vault. Fails when more than `cap_bps` of
    /// the coin's pack tokens would leave within `PACK_WINDOW_SLOTS`, which limits what a stolen
    /// claim key can take. One Ultra Rare card always fits into an empty window: nobody could ever
    /// claim one if the limit were below it.
    pub fn count_pack_claim(&mut self, tokens: u64, cap_bps: u16, slot: u64) -> Result<()> {
        let launch = oc_math::launch_params(self.pack_share_bps).map_err(OcError::from)?;
        let cap = u128::from(launch.pack_tokens) * u128::from(cap_bps) / u128::from(BPS);
        let cap = (cap as u64).max(ULTRA_RARE_TOKENS);
        let fits = oc_math::pack_window_try_claim(
            &mut self.pack_window_last_bucket,
            &mut self.pack_window_buckets,
            slot,
            tokens,
            cap,
        )
        .map_err(OcError::from)?;
        require!(fits, OcError::PackCapExceeded);
        Ok(())
    }

    /// Slots since the launch.
    pub fn age(&self, slot: u64) -> Result<u64> {
        slot.checked_sub(self.launch_slot)
            .ok_or_else(|| error!(OcError::MathOverflow))
    }

    /// Signer seeds of this account.
    pub fn signer_seeds(&self) -> [&[u8]; 3] {
        [
            COIN_SEED,
            self.mint.as_ref(),
            core::slice::from_ref(&self.bump),
        ]
    }

    /// Signer seeds of the pack vault.
    pub fn pack_vault_seeds(&self) -> [&[u8]; 3] {
        [
            PACK_VAULT_SEED,
            self.mint.as_ref(),
            core::slice::from_ref(&self.pack_vault_bump),
        ]
    }

    pub fn next_event_seq(&mut self) -> Result<u64> {
        super::next_event_seq(&mut self.event_seq)
    }
}
