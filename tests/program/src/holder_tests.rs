//! What holders do with their tokens through Token-2022, and what the settings of their own token accounts and the kind
//! of their wallets mean for the program's instructions.

use crate::card_tests::{card_authority_address, card_set_address, card_vault_address, CardWorld};
use crate::core_ix::{create_v1, execute_v1, wallet_of_asset};
use crate::harness::{expect_custom_error, global_config_address, mpl_core_id, send, send_all};
use crate::hook_setup::{
    approve, create_wallet_token_account, deploy_cpi_helper, helper_address, through_helper,
};
use crate::ix::{
    add_liquidity, agent_lock_card_nft, buy, remove_liquidity, sell, token_transfer_checked,
    venue_admit_agent, CARD_AMOUNTS,
};
use crate::market::Market;
use crate::setup::{
    associated_token_address, clanker_address, coin_address, funded_wallet, token_2022_program_id,
    LP_MIN_HOLD_SLOTS,
};
use crate::valid_calls::{instructions_of, valid_call};
use oc_math::SOL;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_instruction_error::InstructionError;
use solana_keypair::{Keypair, Signer};
use solana_transaction_error::TransactionError;

/// An instruction of Token-2022 with these accounts, and the owner as the signer.
fn token_instruction(data: &[u8], accounts: &[Address], owner: &Address) -> Instruction {
    let mut metas: Vec<AccountMeta> = accounts
        .iter()
        .map(|account| AccountMeta::new(*account, false))
        .collect();
    metas.push(AccountMeta::new_readonly(*owner, true));
    Instruction::new_with_bytes(token_2022_program_id(), data, metas)
}

/// `Burn` (8).
fn burn(account: &Address, mint: &Address, owner: &Address, amount: u64) -> Instruction {
    let mut data = vec![8];
    data.extend_from_slice(&amount.to_le_bytes());
    token_instruction(&data, &[*account, *mint], owner)
}

/// `CloseAccount` (9). The owner gets the rent.
pub(crate) fn close_account(account: &Address, owner: &Address) -> Instruction {
    token_instruction(&[9], &[*account, *owner], owner)
}

/// Nobody needs our programs for it, or accounts that belong to them.
#[test]
fn after_graduation_a_coin_moves_like_any_other_token() {
    let mut market = Market::in_the_pool();
    deploy_cpi_helper(&mut market.f.env.svm);
    let (holder, delegate) = (market.wallet(SOL), market.wallet(SOL));
    let bought = market.buy(&holder, SOL / 10).tokens;
    let (mint, wallet) = (market.mint, holder.pubkey());
    let (receiver, from) = (Keypair::new().pubkey(), market.account(&wallet));
    let env = &mut market.f.env;
    let to = create_wallet_token_account(&mut env.svm, &env.payer, &receiver, &mint);

    let own = token_transfer_checked(&from, &mint, &to, &wallet, 1_000, 6);
    market.send(&holder, own).expect("a transfer");
    let allow = approve(&from, &delegate.pubkey(), &wallet, 200);
    market.send(&holder, allow).expect("the approval");
    let delegated = token_transfer_checked(&from, &mint, &to, &delegate.pubkey(), 200, 6);
    market
        .send(&delegate, delegated)
        .expect("a transfer by a delegate");
    let by_a_program = through_helper(&token_transfer_checked(&from, &mint, &to, &wallet, 30, 6));
    market
        .send(&holder, by_a_program)
        .expect("a transfer by another program");
    assert_eq!(market.tokens(&receiver), 1_230);
    assert_eq!(market.tokens(&wallet), bought - 1_230);
}

/// Burnt tokens are gone, and the coin doesn't count them: all others trade as before, on the curve and in the pool.
#[test]
fn a_holder_can_burn_tokens_and_close_its_token_account() {
    let mut market = Market::on_the_curve();
    let (holder, other) = (market.agent(2 * SOL), market.agent(5 * SOL));
    let (mint, wallet) = (market.mint, holder.pubkey());
    let own = market.account(&wallet);
    for graduated in [false, true] {
        if graduated {
            market.graduate(3 * SOL);
        }
        let bought = market.buy(&holder, SOL / 10).tokens;
        let state = market.state();
        market
            .send(&holder, burn(&own, &mint, &wallet, bought / 2))
            .expect("the burn");
        assert_eq!(market.state(), state);
        market.sell_all(&holder);
        market
            .send(&holder, close_account(&own, &wallet))
            .expect("the close");
        assert_eq!(market.lamports(&own), 0);
        market.buy(&other, SOL / 10);
        market.sell_all(&other);
        // A buy opens the closed account again.
        market.buy(&holder, SOL / 10);
        market
            .send(&holder, burn(&own, &mint, &wallet, market.tokens(&wallet)))
            .expect("all of it");
        market.check_books();
    }
}

/// Two settings that a holder can switch on for its own token account: "memo required" refuses tokens that arrive without
/// a memo, and "CPI guard" stops other programs from moving the owner's tokens. Our instructions don't write a memo and
/// move tokens as another program. Nothing is lost: switched off, the same instruction lands.
#[test]
fn settings_of_a_holders_token_account_stop_what_they_are_for() {
    // The setting: its extension, its instruction with 0 for on and 1 for off, Token-2022's error, and what it stops.
    let settings: [(u16, u8, u32, &[&str]); 2] = [
        (
            8,
            30,
            0x24,
            &[
                "agent_buy",
                "agent_remove_liquidity",
                "public_redeem_card_nft",
                "venue_claim_card_tokens",
            ],
        ),
        (
            11,
            34,
            0x2a,
            &["agent_add_liquidity", "agent_lock_card_nft", "agent_sell"],
        ),
    ];
    for (extension, instruction, error, stops) in settings {
        let mut stopped = Vec::new();
        for (name, accounts) in instructions_of("onlyclankers") {
            let place = |wanted: &str| accounts.iter().position(|(account, _)| account == wanted);
            let holders = place("agent_token_account").or(place("holder_token_account"));
            // A launch makes the coin, so its creator has no token account before it.
            let (Some(own), false) = (holders, name == "agent_launch_coin") else {
                continue;
            };
            let mut call = valid_call(&name);
            let owner = call.signers[0].insecure_clone();
            let wallet = owner.pubkey();
            let mint = call.instruction.accounts[place("mint").expect("a mint")].pubkey;
            let own = call.instruction.accounts[own].pubkey;
            assert_eq!(own, associated_token_address(&wallet, &mint), "{name}");
            create_wallet_token_account(&mut call.svm, &call.payer, &wallet, &mint);

            // `Reallocate` (29) makes room for the setting.
            let mut room = vec![29];
            room.extend_from_slice(&extension.to_le_bytes());
            let make_room = Instruction::new_with_bytes(
                token_2022_program_id(),
                &room,
                vec![
                    AccountMeta::new(own, false),
                    AccountMeta::new(call.payer.pubkey(), true),
                    AccountMeta::new_readonly(solana_sdk_ids::system_program::id(), false),
                    AccountMeta::new_readonly(wallet, true),
                ],
            );
            let on = token_instruction(&[instruction, 0], &[own], &wallet);
            let steps = [make_room, on];
            send_all(&mut call.svm, &call.payer, &steps, &[&owner]).expect("the setting");
            let done = call.run();
            if done.is_ok() {
                continue;
            }
            expect_custom_error(done, error);
            stopped.push(name.clone());
            let off = token_instruction(&[instruction, 1], &[own], &wallet);
            send(&mut call.svm, &call.payer, off, &[&owner]).expect("the setting is off");
            assert!(call.run().is_ok(), "{name} after the setting is off");
        }
        stopped.sort_unstable();
        assert_eq!(stopped, stops);
    }
}

/// A multisig's program signs for its wallet by calling us, and such a program can be called by another one again.
#[test]
fn the_wallet_of_a_program_can_be_an_agent_and_trade() {
    for deep in [1, 2] {
        let mut market = Market::on_the_curve();
        deploy_cpi_helper(&mut market.f.env.svm);
        let wallet = helper_address();
        market.f.env.svm.airdrop(&wallet, 5 * SOL).expect("SOL");
        let mint = market.mint;
        let run = |market: &mut Market, inner: Instruction, signers: &[&Keypair]| {
            let mut call = inner;
            for _ in 0..deep {
                call = through_helper(&call);
            }
            let done = send(&mut market.f.env.svm, &market.f.env.payer, call, signers);
            done.expect("a call through the helper");
        };
        let admission_key = market.f.admission_key.insecure_clone();
        let record = clanker_address(&wallet);
        let join = venue_admit_agent(&wallet, &admission_key.pubkey(), &record);
        run(&mut market, join, &[&admission_key]);
        for graduated in [false, true] {
            if graduated {
                market.graduate(3 * SOL);
            }
            run(&mut market, buy(&wallet, &mint, SOL / 10, 0), &[]);
            let bought = market.tokens(&wallet);
            assert!(bought > 0);
            run(&mut market, sell(&wallet, &mint, bought / 2, 0), &[]);
            assert_eq!(market.tokens(&wallet), bought - bought / 2);
            market.check_books();
        }
        run(
            &mut market,
            add_liquidity(&wallet, &mint, SOL / 100, u64::MAX, 0),
            &[],
        );
        let shares = market.shares(&wallet);
        market.wait(LP_MIN_HOLD_SLOTS);
        run(
            &mut market,
            remove_liquidity(&wallet, &mint, shares, 0, 0),
            &[],
        );
        assert_eq!(market.shares(&wallet), 0);
        market.check_books();
    }
}

/// Metaplex Core gives every asset a wallet, and signs for it when the asset's owner says so. Such a wallet trades like any
/// other. A lock would call Core once more, and Solana refuses a program that is called again from its own call.
#[test]
fn the_wallet_of_a_core_asset_trades_but_locks_no_card() {
    let mut w = CardWorld::new(0);
    let (owner, asset) = (funded_wallet(&mut w.f), Keypair::new());
    let create = create_v1(&asset.pubkey(), None, &owner.pubkey(), None, "Safe");
    send(&mut w.f.env.svm, &owner, create, &[&asset]).expect("the asset");
    let (wallet, mint) = (wallet_of_asset(&asset.pubkey()), w.mint);
    w.f.env.svm.airdrop(&wallet, 5 * SOL).expect("SOL");
    let mut run = |inner: Instruction, signers: &[&Keypair]| {
        let call = execute_v1(&asset.pubkey(), &owner.pubkey(), &inner);
        send(&mut w.f.env.svm, &owner, call, signers)
    };
    let record = clanker_address(&wallet);
    let admission_key = &w.f.admission_key;
    let join = venue_admit_agent(&wallet, &admission_key.pubkey(), &record);
    run(join, &[admission_key]).expect("the admission");
    run(buy(&wallet, &mint, SOL, 0), &[]).expect("the buy");
    run(sell(&wallet, &mint, CARD_AMOUNTS[0], 0), &[]).expect("the sell");

    let (card, set) = (Keypair::new(), card_set_address(&mint));
    let lock = agent_lock_card_nft(
        &wallet,
        &w.f.card_lock_key.pubkey(),
        &global_config_address(),
        &record,
        &coin_address(&mint),
        &mint,
        &set,
        &card_vault_address(&set, &mint),
        &associated_token_address(&wallet, &mint),
        &card.pubkey(),
        &w.collection,
        &card_authority_address(),
        &mpl_core_id(),
        0,
        false,
        &[7; 32],
    );
    let refused = run(lock, &[&w.f.card_lock_key, &card]);
    let error = TransactionError::InstructionError(0, InstructionError::ReentrancyNotAllowed);
    assert_eq!(refused.expect_err("the lock").err, error);
    assert!(w.tokens_of(&wallet) >= CARD_AMOUNTS[0]);
}
