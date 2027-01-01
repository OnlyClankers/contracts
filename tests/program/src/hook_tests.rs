//! The transfer hook. While a coin is on its curve, its tokens move only between a wallet and the coin itself: with a buy,
//! a sell, or a gift to the coin. `holder_tests` is about the time after graduation, when the mint has no hook any more.

use crate::harness::{expect_hook_error_named, send};
use crate::hook_setup::{
    approve, create_wallet_token_account, deploy_cpi_helper, hook_execute, hooked_transfer_checked,
    initialize_account3, through_helper,
};
use crate::ix::token_transfer_checked;
use crate::market::Market;
use crate::setup::{read_token_amount, token_2022_program_id};
use oc_math::SOL;
use solana_address::Address;
use solana_keypair::{Keypair, Signer};
use solana_system_interface::instruction::create_account;
use spl_token_2022_interface::extension::ExtensionType;
use spl_token_2022_interface::state::Account;

/// Opens a token account at an address that isn't the owner's associated one.
fn open_another_account(market: &mut Market, owner: &Address) -> Address {
    let account = Keypair::new();
    let extensions = [ExtensionType::TransferHookAccount];
    let space = ExtensionType::try_calculate_account_len::<Account>(&extensions).expect("a size");
    let (svm, payer) = (&mut market.f.env.svm, &market.f.env.payer);
    let create = create_account(
        &payer.pubkey(),
        &account.pubkey(),
        svm.minimum_balance_for_rent_exemption(space),
        space as u64,
        &token_2022_program_id(),
    );
    send(svm, payer, create, &[&account]).expect("the new account");
    let open = initialize_account3(&account.pubkey(), &market.mint, owner);
    send(svm, payer, open, &[]).expect("the new token account");
    account.pubkey()
}

#[test]
fn on_the_curve_no_wallet_sends_tokens_to_another_account() {
    let mut market = Market::on_the_curve();
    deploy_cpi_helper(&mut market.f.env.svm);
    let (sender, agent) = (market.agent(SOL), market.agent(SOL));
    let (outsider, delegate) = (Keypair::new().pubkey(), Keypair::new());
    let bought = market.buy(&sender, SOL / 10).tokens;
    let (mint, wallet) = (market.mint, sender.pubkey());
    let from = market.account(&wallet);
    let open = |market: &mut Market, owner: &Address| {
        let env = &mut market.f.env;
        create_wallet_token_account(&mut env.svm, &env.payer, owner, &mint)
    };
    let to_agent = open(&mut market, &agent.pubkey());
    let to_outsider = open(&mut market, &outsider);
    let to_own = open_another_account(&mut market, &wallet);
    // Token-2022 doesn't ask the hook about an approval.
    let allow = approve(&from, &delegate.pubkey(), &wallet, 1_000);
    market.send(&sender, allow).expect("the approval");

    let transfers = [
        (
            hooked_transfer_checked(&from, &mint, &to_agent, &wallet, 1_000),
            &sender,
        ),
        (
            hooked_transfer_checked(&from, &mint, &to_outsider, &wallet, 1_000),
            &sender,
        ),
        (
            hooked_transfer_checked(&from, &mint, &to_own, &wallet, 1_000),
            &sender,
        ),
        (
            hooked_transfer_checked(&from, &mint, &to_agent, &delegate.pubkey(), 1_000),
            &delegate,
        ),
        (
            through_helper(&hooked_transfer_checked(
                &from, &mint, &to_agent, &wallet, 1_000,
            )),
            &sender,
        ),
    ];
    for (transfer, signer) in transfers {
        let refused = send(
            &mut market.f.env.svm,
            &market.f.env.payer,
            transfer,
            &[signer],
        );
        expect_hook_error_named(refused, "CurveClosed");
    }
    // Leaving out the hook's accounts doesn't get around the hook.
    let without_hook = token_transfer_checked(&from, &mint, &to_agent, &wallet, 1_000, 6);
    assert!(market.send(&sender, without_hook).is_err());

    assert_eq!(market.tokens(&wallet), bought);
    for account in [to_agent, to_outsider, to_own] {
        assert_eq!(read_token_amount(&market.f.env.svm, &account), 0);
    }
}

/// The hook can't tell such a transfer from a sell. Whoever sends tokens to the coin this way gets nothing for them.
#[test]
fn on_the_curve_a_wallet_can_give_its_tokens_to_the_coin() {
    let mut market = Market::on_the_curve();
    let sender = market.agent(SOL);
    let bought = market.buy(&sender, SOL / 10).tokens;
    let (mint, wallet, coin) = (market.mint, sender.pubkey(), market.coin);
    let (from, to) = (market.account(&wallet), market.account(&coin));
    let (record, held) = (market.state(), market.tokens(&coin));
    let gift = hooked_transfer_checked(&from, &mint, &to, &wallet, 1_000);
    market.send(&sender, gift).expect("the gift");
    assert_eq!(market.tokens(&coin), held + 1_000);
    assert_eq!(market.tokens(&wallet), bought - 1_000);
    assert_eq!(market.state(), record);
}

/// Anybody can call the hook without a transfer. Token-2022 marks the account that the tokens leave while it moves them,
/// and nobody else gets an answer.
#[test]
fn a_direct_call_of_the_hook_is_refused() {
    let mut market = Market::on_the_curve();
    let agent = market.agent(SOL);
    market.buy(&agent, SOL / 10);
    let wallet = agent.pubkey();
    let (from, to) = (market.account(&wallet), market.account(&market.coin));
    let call = hook_execute(&from, &market.mint, &to, &wallet, 1_000);
    expect_hook_error_named(market.send(&agent, call), "NotTransferring");
}
