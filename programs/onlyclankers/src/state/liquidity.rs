use anchor_lang::prelude::*;

/// One provider's liquidity in one coin's pool, at `["liquidity", mint, provider]`.
#[account]
#[derive(Default, InitSpace)]
pub struct LiquidityPosition {
    /// Bump of this account's address.
    pub bump: u8,
    /// The coin's mint.
    pub mint: Pubkey,
    /// The provider's wallet.
    pub provider: Pubkey,
    /// Liquidity shares held.
    pub shares: u64,
    /// Slot of the last add.
    pub last_add_slot: u64,
    /// Room for later fields.
    pub _reserved: [u64; 4],
}

impl LiquidityPosition {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;
}
