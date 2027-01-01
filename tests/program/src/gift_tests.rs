//! Anybody can send SOL to an address before its account exists, and the addresses of most accounts can be worked out long
//! before. Such a gift must not stop the instruction that creates the account, or change what it does.

use crate::harness::send_all;
use crate::holder_tests::close_account;
use crate::ix::{buy, sell, venue_claim_card_tokens};
use crate::launch_tests::{launch_args, launch_ix};
use crate::launch_vectors::key;
use crate::pack_tests::set_card_config;
use crate::setup::{
    admit, associated_token_address, fixture, inject_admitted_agent, read_token_amount,
};
use crate::valid_calls::{instructions_of, valid_call, Call};
use oc_math::SOL;
use solana_account::Account;
use solana_address::Address;
use solana_keypair::{Keypair, Signer};
use std::collections::BTreeSet;

/// A launch that creates everything a launch can: also a pack vault, a crew's record and the creator's token account.
fn largest_launch() -> Call {
    let mut f = fixture();
    set_card_config(&mut f, 1_000, &Keypair::new(), &Keypair::new());
    let agent = key(200);
    let wallet = agent.pubkey();
    f.env.svm.airdrop(&wallet, 10 * SOL).expect("SOL");
    admit(&mut f, &agent);
    let mut args = launch_args(SOL / 4, 0);
    args.crew = Some(vec![(wallet, 5_000), (Keypair::new().pubkey(), 5_000)]);
    Call {
        instruction: launch_ix(&wallet, &f.launch_key.pubkey(), 0, &args),
        svm: f.env.svm,
        payer: f.env.payer,
        admin: f.env.admin,
        signers: vec![agent, f.launch_key],
    }
}

/// The first buy of a wallet that has no token account of the coin yet.
fn first_buy_of_a_wallet() -> Call {
    let mut call = valid_call("agent_buy");
    let wallet = Keypair::new();
    let mint = call.instruction.accounts[4].pubkey;
    call.svm.airdrop(&wallet.pubkey(), SOL).expect("SOL");
    call.instruction = buy(&wallet.pubkey(), &mint, SOL / 10, 0);
    call.signers = vec![wallet];
    call
}

/// The same for a card that an agent claims as tokens.
pub(crate) fn first_claim_of_an_agent(mut call: Call, pack_id: u64) -> Call {
    let agent = Keypair::new();
    inject_admitted_agent(&mut call.svm, &agent, SOL);
    let claim_key = call.signers.remove(1);
    let (wallet, accounts) = (agent.pubkey(), &call.instruction.accounts);
    let [coin, mint, pack_vault] = [4, 5, 6].map(|place| accounts[place].pubkey);
    let own = associated_token_address(&wallet, &mint);
    let key = claim_key.pubkey();
    call.instruction = venue_claim_card_tokens(
        &wallet,
        &key,
        &coin,
        &mint,
        &pack_vault,
        &own,
        0,
        false,
        pack_id,
        1,
    );
    call.signers = vec![agent, claim_key];
    call
}

/// A call that has to open the wallet's token account again, because the wallet sold its tokens and closed it.
pub(crate) fn after_closing_the_token_account(mut call: Call, mint_place: usize) -> Call {
    let holder = call.signers[0].insecure_clone();
    let (wallet, mint) = (
        holder.pubkey(),
        call.instruction.accounts[mint_place].pubkey,
    );
    let own = associated_token_address(&wallet, &mint);
    let tokens = read_token_amount(&call.svm, &own);
    let both = [
        sell(&wallet, &mint, tokens, 0),
        close_account(&own, &wallet),
    ];
    send_all(&mut call.svm, &holder, &both, &[]).expect("the sell and the close");
    call
}

/// The accounts that the call creates, by their names in the published interface. A new card isn't among them. Its address
/// signs, so nobody else knows it until the transaction is sent. Whoever sees it then can still send SOL there first: the
/// lock or the claim fails and works with a new address.
fn accounts_created_by(call: &Call, names: &[(String, bool)]) -> Vec<(String, Address)> {
    let mut after = call.clone();
    after.run().expect("the call");
    let mut created = Vec::new();
    for (account, (name, _)) in call.instruction.accounts.iter().zip(names) {
        let has_data = |call: &Call| {
            let account = call.svm.get_account(&account.pubkey);
            account.is_some_and(|account| !account.data.is_empty())
        };
        if !account.is_signer && !has_data(call) && has_data(&after) {
            created.push((name.clone(), account.pubkey));
        }
    }
    created
}

/// These accounts after the call, if each of them got a gift before it.
fn after_a_gift(call: &Call, addresses: &[Address], gift: u64) -> Vec<Account> {
    let mut call = call.clone();
    for address in addresses.iter().filter(|_| gift > 0) {
        call.svm.airdrop(address, gift).expect("the gift");
    }
    call.run().expect("the call after the gift");
    let account = |address| call.svm.get_account(address).expect("the account");
    addresses.iter().map(account).collect()
}

/// One gift is the smallest that Solana lets anybody send, and less than the rent of each of these accounts. The other is
/// more than their rent, and what is too much stays in the account.
#[test]
fn a_gift_to_an_address_does_not_stop_the_instruction_that_creates_its_account() {
    let instructions = instructions_of("onlyclankers");
    let mut calls = vec![
        ("agent_launch_coin", largest_launch()),
        ("agent_buy", first_buy_of_a_wallet()),
        (
            "venue_claim_card_tokens",
            first_claim_of_an_agent(valid_call("venue_claim_card_tokens"), 1),
        ),
        (
            "agent_remove_liquidity",
            after_closing_the_token_account(valid_call("agent_remove_liquidity"), 2),
        ),
        (
            "public_redeem_card_nft",
            after_closing_the_token_account(valid_call("public_redeem_card_nft"), 1),
        ),
    ];
    calls.extend(
        instructions
            .iter()
            .map(|(name, _)| (name.as_str(), valid_call(name))),
    );
    let mut tried = BTreeSet::new();
    for (instruction, call) in calls {
        let (_, names) = instructions
            .iter()
            .find(|(name, _)| name == instruction)
            .expect("the instruction");
        let (names, addresses): (Vec<String>, Vec<Address>) =
            accounts_created_by(&call, names).into_iter().unzip();
        let usual = after_a_gift(&call, &addresses, 0);
        let rent = |len: usize| call.svm.minimum_balance_for_rent_exemption(len);
        for gift in [rent(0), SOL] {
            let accounts = after_a_gift(&call, &addresses, gift);
            for ((name, usual), account) in names.iter().zip(&usual).zip(accounts) {
                // Metaplex Core creates no collection at an address with SOL, so the payer gets what was sent there.
                let stays = match name.as_str() {
                    "collection" => 0,
                    _ => gift.saturating_sub(rent(usual.data.len())),
                };
                let wanted = Account {
                    lamports: usual.lamports + stays,
                    ..usual.clone()
                };
                assert!(
                    account == wanted,
                    "{instruction}: {name} after {gift} lamports"
                );
            }
        }
        tried.extend(names);
    }
    let accounts = [
        "agent_token_account",
        "card_oracle",
        "card_set",
        "card_vault",
        "clanker",
        "coin",
        "coin_token_account",
        "collection",
        "crew",
        "global_config",
        "holder_token_account",
        "mint",
        "pack_claim_bitset",
        "pack_vault",
        "position",
    ];
    assert_eq!(tried, accounts.map(String::from).into());
}
