//! The smallest amounts: a payout that is just enough for an empty wallet, and a withdrawal of nothing.

use crate::harness::expect_error_named;
use crate::setup::{coin_offsets, lamports_of, patch_account_data, read_coin, set_lamports};
use crate::valid_calls::valid_call;
use solana_transaction_error::TransactionError;

/// Solana lets no wallet hold less than the rent of an empty account. So a creator or a treasury with an empty wallet
/// is paid from that amount on.
#[test]
fn a_payout_to_an_empty_wallet_has_to_cover_its_rent() {
    for (name, field, wallet_at) in [
        ("public_claim_creator_fees", coin_offsets::CREATOR_FEES, 1),
        ("public_sweep_venue_fees", coin_offsets::VENUE_FEES, 2),
    ] {
        for lacks in [1, 0] {
            let mut call = valid_call(name);
            let coin = call.instruction.accounts[0].pubkey;
            let wallet = call.instruction.accounts[wallet_at].pubkey;
            let rent = call.svm.minimum_balance_for_rent_exemption(0);
            let fees = rent - lacks;
            patch_account_data(&mut call.svm, &coin, field, &fees.to_le_bytes());
            let books = read_coin(&call.svm, &coin);
            let owed = books.rent_floor
                + books.sol_reserve
                + books.creator_fees
                + books.venue_fees
                + books.held_for_pool;
            set_lamports(&mut call.svm, &coin, owed);
            if call.svm.get_account(&wallet).is_some() {
                set_lamports(&mut call.svm, &wallet, 0);
            }
            let result = call.run();
            if lacks == 1 {
                // Solana's own refusal, at the end of the transaction. The fees stay in the coin.
                let refused = result.expect_err(name).err;
                let for_the_rent =
                    matches!(refused, TransactionError::InsufficientFundsForRent { .. });
                assert!(for_the_rent, "{name}: {refused:?}");
                assert_eq!(lamports_of(&call.svm, &coin), owed);
            } else {
                assert!(result.is_ok(), "{name}: {:?}", result.err());
                assert_eq!(lamports_of(&call.svm, &wallet), rent, "{name}");
            }
        }
    }
}

/// It would only make an event.
#[test]
fn a_pack_withdrawal_of_nothing_is_refused() {
    let mut call = valid_call("admin_withdraw_pack_tokens");
    call.instruction.data[8..16].copy_from_slice(&0u64.to_le_bytes());
    expect_error_named(call.run(), "ZeroAmount");
}
