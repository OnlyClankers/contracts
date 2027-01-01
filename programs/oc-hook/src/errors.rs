use anchor_lang::prelude::*;

// `onlyclankers` counts its errors from 6000. With a start of its own, a number names one error.
#[error_code(offset = 7000)]
pub enum OcHookError {
    #[msg("Token-2022 is not moving tokens out of this source account. Only its transfers can call the hook.")]
    NotTransferring,
    /// Neither side of the transfer is the coin's own token account.
    #[msg("Before it graduates, this coin moves only by trading on OnlyClankers. Bring your clanker to OnlyClankers.")]
    CurveClosed,
}
