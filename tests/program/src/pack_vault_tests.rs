//! The pack vault: the buy that graduates the coin fills it, and only that buy writes to it.

use crate::ix::buy;
use crate::market::Market;
use oc_math::{LAUNCH_FEE_SLOTS, SOL};
use solana_instruction_error::InstructionError;
use solana_keypair::Signer;
use solana_transaction_error::TransactionError;

/// The buy that graduates the coin takes the transfer hook off the mint and fills the pack vault. Every other buy can name
/// both as read-only, so buys of one coin and transfers of it don't have to wait for each other. Solana itself refuses to
/// write to a read-only account.
#[test]
fn only_the_buy_that_graduates_a_coin_writes_to_its_mint_and_its_pack_vault() {
    let mut market = Market::just_launched(300_000_000, 1_000);
    market.wait(LAUNCH_FEE_SLOTS);
    let creator = market.creator.insecure_clone();
    let read_only = |lamports: u64, places: &[usize]| {
        let mut call = buy(&creator.pubkey(), &market.mint, lamports, 0);
        for place in places {
            call.accounts[*place].is_writable = false;
        }
        call
    };
    let (mint, vault) = (4, 6);
    let graduating = [
        read_only(3 * SOL, &[mint]),
        read_only(3 * SOL, &[vault]),
        read_only(3 * SOL, &[mint, vault]),
    ];
    let on_the_curve = read_only(SOL / 100, &[mint, vault]);
    let in_the_pool = read_only(SOL / 10, &[mint, vault]);

    let bought = market.send(&creator, on_the_curve);
    bought.expect("a buy on the curve with both read-only");
    let before = (market.state(), market.tokens(&creator.pubkey()));
    for call in graduating {
        let refused = market.send(&creator, call);
        let error = TransactionError::InstructionError(0, InstructionError::PrivilegeEscalation);
        assert_eq!(refused.expect_err("a read-only account").err, error);
        let after = (market.state(), market.tokens(&creator.pubkey()));
        assert_eq!(after, before);
    }
    market.graduate(3 * SOL);
    let mut expected = market.state();
    let age = market.age();
    expected.buy(SOL / 10, 0, age).expect("oc_math's buy");
    let bought = market.send(&creator, in_the_pool);
    bought.expect("a buy in the pool with both read-only");
    assert_eq!(market.state(), expected);
    market.check_books();
}
