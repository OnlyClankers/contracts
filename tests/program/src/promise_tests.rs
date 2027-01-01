//! Two promises to users, that a trade on the curve pays a fee of 1% and that the metadata of a launched coin never
//! changes. And the admin can be the wallet of another program.

use crate::harness::{
    advance_slots, expect_custom_error, expect_error_named, global_config_address,
    programdata_address, send,
};
use crate::hook_setup::{deploy_cpi_helper, helper_address, through_helper};
use crate::ix::{buy, sell};
use crate::market::launch;
use crate::setup::{
    associated_token_address, coin_address, config_offsets, fixture, inject_admitted_agent,
    inject_launched_coin, patch_account_data, read_coin, read_token_amount, token_2022_program_id,
};
use crate::valid_calls::{instructions_of, valid_call};
use oc_math::SOL;
use sha2::{Digest, Sha256};
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::{Keypair, Signer};

/// 60% of the fee are the venue's and 40% the creator's. A buy pays the fee out of the SOL that it brings, and a
/// sell out of the SOL that it gets.
#[test]
fn a_trade_on_the_curve_pays_one_percent_split_60_to_40() {
    let mut f = fixture();
    let creator = Address::new_unique();
    let mint = inject_launched_coin(&mut f.env.svm, &creator, 0, f.config.virtual_sol_0);
    let agent = Keypair::new();
    inject_admitted_agent(&mut f.env.svm, &agent, 2 * SOL);
    advance_slots(&mut f.env.svm, oc_math::LAUNCH_FEE_SLOTS);
    let wallet = agent.pubkey();
    let coin = coin_address(&mint);
    let done = send(
        &mut f.env.svm,
        &agent,
        buy(&wallet, &mint, 100_000_000, 0),
        &[],
    );
    let done = done.expect("the buy");
    let trade = crate::events::expect_trade(&done);
    assert_eq!((trade.curve_fee, trade.pool_fee), (1_000_000, 0));
    let after_buy = read_coin(&f.env.svm, &coin);
    assert_eq!(
        (after_buy.venue_fees, after_buy.creator_fees),
        (600_000, 400_000)
    );

    // Selling everything gives back the 99,000,000 lamports that the buy left in the curve, less one that is lost
    // to rounding.
    let tokens = read_token_amount(&f.env.svm, &associated_token_address(&wallet, &mint));
    let done = send(&mut f.env.svm, &agent, sell(&wallet, &mint, tokens, 0), &[]);
    let done = done.expect("the sell");
    let trade = crate::events::expect_trade(&done);
    assert_eq!((trade.curve_fee, trade.pool_fee), (990_000, 0));
    assert_eq!(trade.sol_amount, 98_009_999);
    let after_sell = read_coin(&f.env.svm, &coin);
    assert_eq!(
        (after_sell.venue_fees, after_sell.creator_fees),
        (600_000 + 594_000, 400_000 + 396_000)
    );
}

/// `TokenMetadataError::ImmutableMetadata`: the metadata has no update authority.
const IMMUTABLE_METADATA: u32 = 901_952_961;

/// The token program's two instructions for it, signed by the creator and by the admin: another name, and another
/// wallet that may change the name.
#[test]
fn nobody_can_change_the_metadata_of_a_launched_coin() {
    let mut f = fixture();
    let (creator, mint) = launch(&mut f, 0xc8);
    let discriminator = |name: &str| {
        let hash = Sha256::digest(format!("spl_token_metadata_interface:{name}"));
        hash[..8].to_vec()
    };
    let mut rename = discriminator("updating_field");
    rename.push(0); // the name
    rename.extend(crate::core_ix::borsh_string("Another Name"));
    for signer in [&creator, &f.env.admin] {
        let mut take_over = discriminator("update_the_authority");
        take_over.extend_from_slice(signer.pubkey().as_ref());
        for data in [&rename, &take_over] {
            let call = Instruction::new_with_bytes(
                token_2022_program_id(),
                data,
                vec![
                    AccountMeta::new(mint, false),
                    AccountMeta::new_readonly(signer.pubkey(), true),
                ],
            );
            let refused = send(&mut f.env.svm, &f.env.payer, call, &[signer]);
            expect_custom_error(refused, IMMUTABLE_METADATA);
        }
    }
}

/// Every instruction of the admin, and the one of the upgrade authority. Another wallet is refused.
#[test]
fn the_wallet_of_a_program_can_be_the_admin_and_the_upgrade_authority() {
    let names: Vec<String> = instructions_of("onlyclankers")
        .into_iter()
        .map(|(name, _)| name)
        .filter(|name| name.starts_with("admin_"))
        .collect();
    assert!(!names.is_empty());
    for name in names {
        let mut call = valid_call(&name);
        let svm = &mut call.svm;
        deploy_cpi_helper(svm);
        svm.airdrop(&helper_address(), SOL)
            .expect("SOL for the rent");
        match name.as_str() {
            "admin_init_global_config" => {
                // The loader keeps the upgrade authority next to the program's code.
                let mut code = svm.get_account(&programdata_address()).expect("the code");
                code.data = crate::harness::encode_programdata_state(&helper_address());
                svm.set_account(programdata_address(), code)
                    .expect("the upgrade authority");
            }
            "admin_accept_admin" => {
                let at = config_offsets::PENDING_ADMIN;
                patch_account_data(svm, &global_config_address(), at, helper_address().as_ref());
            }
            _ => {
                let at = config_offsets::ADMIN;
                patch_account_data(svm, &global_config_address(), at, helper_address().as_ref());
            }
        }
        let [wallet] = call.signers.try_into().expect("one signer");
        let refused = send(svm, &call.payer, call.instruction.clone(), &[&wallet]);
        assert!(refused.is_err(), "{name} by the wallet");
        expect_error_named(refused, "Unauthorized");

        let mut by_helper = call.instruction;
        for account in &mut by_helper.accounts {
            if account.pubkey == wallet.pubkey() {
                account.pubkey = helper_address();
            }
        }
        let done = send(svm, &call.payer, through_helper(&by_helper), &[]);
        assert!(done.is_ok(), "{name} by the program: {:?}", done.err());
    }
}
