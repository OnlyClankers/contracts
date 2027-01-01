//! Tests of the two built programs on a local chain. `harness` says how to run them.

#![cfg(test)]
// LiteSVM's error carries the logs of the whole transaction, and a test can afford to pass that around.
#![allow(clippy::result_large_err)]

mod account_copy_tests;
mod admin_tests;
mod books_tests;
mod card_lock_tests;
mod card_proof_tests;
mod card_tests;
mod clear_tests;
mod compute_tests;
mod core_ix;
mod crew_pay_tests;
mod crew_tests;
mod events;
mod fee_tests;
mod fuzz_moves;
mod fuzz_tests;
mod gift_tests;
mod harness;
mod holder_tests;
mod hook_setup;
mod hook_tests;
mod ix;
mod key_power_tests;
mod launch_fee_tests;
mod launch_tests;
mod launch_vectors;
mod liquidity_tests;
mod market;
mod mint_address_tests;
mod pack_tests;
mod pack_vault_tests;
mod promise_tests;
mod redirect_tests;
mod rent_tests;
mod replay_tests;
mod setup;
mod signer_tests;
mod smallest_amount_tests;
mod substitution_tests;
mod trade_tests;
mod two_coins_tests;
mod valid_calls;
mod venue_tests;
