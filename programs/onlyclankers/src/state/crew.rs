use anchor_lang::prelude::*;

use crate::constants::CREW_MAX_MEMBERS;
use crate::errors::OcError;

/// A crew member and its part of the creator fees.
#[derive(
    AnchorSerialize, AnchorDeserialize, Clone, Copy, Debug, Default, PartialEq, Eq, InitSpace,
)]
pub struct CrewMember {
    /// Wallet that is paid.
    pub wallet: Pubkey,
    /// Share in basis points. A crew's shares add up to 10,000.
    pub share_bps: u16,
}

/// The crew that shares a coin's creator fees, at `["crew", mint]`.
///
/// What the members were paid and what is unclaimed are together all creator fees so far. A member is
/// owed its share of that sum, less what it was paid. So what rounding leaves out of one claim is
/// made up by a later one, and frequent claims lose nothing.
#[account]
#[derive(Default, InitSpace)]
pub struct Crew {
    /// Bump of this account's address.
    pub bump: u8,
    /// The coin's mint.
    pub mint: Pubkey,
    /// Number of members.
    pub count: u8,
    /// The members, in the first `count` entries.
    pub members: [CrewMember; CREW_MAX_MEMBERS],
    /// Lamports paid to each member since the launch or the last redirect.
    pub paid: [u64; CREW_MAX_MEMBERS],
    /// Room for later fields.
    pub _reserved: [u64; 8],
}

impl Crew {
    /// Size of the account in bytes, discriminator included.
    pub const LEN: usize = 8 + Self::INIT_SPACE;

    pub fn members(&self) -> &[CrewMember] {
        &self.members[..usize::from(self.count)]
    }

    /// Lamports that each member is owed. `creator_fees` are the coin's unclaimed creator fees.
    pub fn owed(&self, creator_fees: u64) -> Result<Vec<u64>> {
        let all_fees = self
            .paid
            .iter()
            .try_fold(creator_fees, |sum, paid| sum.checked_add(*paid))
            .ok_or(OcError::MathOverflow)?;
        self.members()
            .iter()
            .zip(&self.paid)
            .map(|(member, paid)| {
                let share =
                    oc_math::crew_payment(all_fees, member.share_bps).map_err(OcError::from)?;
                share
                    .checked_sub(*paid)
                    .ok_or_else(|| error!(OcError::InvariantViolated))
            })
            .collect()
    }
}
