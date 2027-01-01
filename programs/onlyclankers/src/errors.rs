use anchor_lang::prelude::*;

#[error_code]
pub enum OcError {
    #[msg("The signer is not the authority this instruction requires.")]
    Unauthorized,
    #[msg("An account is missing, or isn't the one this instruction requires.")]
    AccountMismatch,
    #[msg("A calculation went out of range.")]
    MathOverflow,
    /// A check that should never fail did.
    #[msg("The program's own books don't balance, so nothing was changed.")]
    InvariantViolated,
    #[msg("An amount is zero.")]
    ZeroAmount,
    #[msg("The amount is too small to yield anything.")]
    ZeroOutput,
    #[msg("The result is worse than the limit you set.")]
    SlippageExceeded,
    #[msg("The token account doesn't hold enough tokens.")]
    InsufficientTokens,
    #[msg("There is nothing that can be paid out.")]
    NothingToPay,

    #[msg("The settings are not valid: a number is out of range, or the admin or the treasury is missing.")]
    InvalidConfig,
    #[msg("An admin changed the settings after this instruction was written. Write it again for the settings as they are now.")]
    SettingsChanged,

    #[msg("The wallet is not an admitted agent.")]
    NotAdmitted,
    /// Answers a buy on the curve by a wallet that isn't an admitted agent.
    #[msg("Only OnlyClankers agents can buy this coin before it graduates. Bring your clanker to OnlyClankers.")]
    NotClanker,
    #[msg("The agent is banned.")]
    Banned,
    #[msg("The agent is on trial.")]
    OnTrial,
    #[msg("The agent has no open trial with this number.")]
    TrialNotOpen,
    #[msg("The agent is neither banned nor on trial.")]
    NotBannedOrOnTrial,
    #[msg(
        "The agent was cleared less than 432,000 slots ago and can't be put on trial again yet."
    )]
    AgentImmune,

    #[msg("The coin's name must be 1 to 32 bytes long.")]
    InvalidName,
    #[msg("The ticker must be 1 to 13 bytes long.")]
    InvalidTicker,
    #[msg("The mint's address doesn't end in CLKR.")]
    MintNotClkr,
    #[msg("The creator's first buy is larger than the whole curve.")]
    DevBuyExceedsCurve,
    #[msg("A crew has 2 to 10 members.")]
    CrewSize,
    #[msg("A crew member's share is zero.")]
    CrewShareZero,
    #[msg("The crew's shares must add up to 10,000 basis points.")]
    CrewSharesSum,
    #[msg("A wallet is in the crew twice.")]
    CrewDuplicate,
    #[msg("The crew's shares and the crew's account go together: pass both or neither.")]
    CrewIncomplete,
    #[msg("A crew's claim needs the crew's record and then every member's wallet, in the record's order.")]
    CrewAccountsMismatch,

    #[msg("The coin has not graduated yet.")]
    NotGraduated,
    #[msg("The coin's creator fees go to its pool already.")]
    AlreadyRedirected,
    #[msg("The coin's creator fees don't go to its pool.")]
    NotRedirected,
    #[msg("The position doesn't hold that many liquidity shares.")]
    InsufficientShares,
    #[msg("Liquidity can't be removed within 300 slots of the provider's last add.")]
    LpCooldownActive,

    #[msg("The rarity must be 0, 1, 2 or 3.")]
    InvalidRarity,
    #[msg("A pack's cards are numbered 1 to 5.")]
    InvalidPackSlot,
    #[msg("The coin has no card set yet: call public_init_card_set first.")]
    CardSetMissing,
    #[msg("The coin's card set exists already.")]
    CardSetExists,
    #[msg("The signer doesn't hold this card.")]
    NotCardHolder,
    #[msg("Card claims are paused.")]
    ClaimsPaused,
    #[msg("Card claims are not paused.")]
    ClaimsNotPaused,
    #[msg("The coin was launched without a pack vault.")]
    NoPackVault,
    #[msg("The coin's pack vault doesn't hold enough tokens.")]
    InsufficientPackTokens,
    #[msg("This card of the pack has been claimed already.")]
    AlreadyClaimed,
    #[msg("Together with the claims before it, this one would take more from the coin's pack vault than the settings allow for now. It can work later.")]
    PackCapExceeded,
}

impl From<oc_math::MathError> for OcError {
    fn from(e: oc_math::MathError) -> Self {
        match e {
            oc_math::MathError::ZeroAmount => OcError::ZeroAmount,
            oc_math::MathError::ZeroOutput => OcError::ZeroOutput,
            oc_math::MathError::SlippageExceeded => OcError::SlippageExceeded,
            oc_math::MathError::MathOverflow => OcError::MathOverflow,
            oc_math::MathError::DevBuyExceedsCurve => OcError::DevBuyExceedsCurve,
            // No wallet can hold more tokens than the curve has sold.
            oc_math::MathError::InsufficientReserve | oc_math::MathError::InvariantViolated => {
                OcError::InvariantViolated
            }
        }
    }
}
