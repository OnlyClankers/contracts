//! One call of every instruction that lands as it is. A test changes one thing about it, so that a refusal can
//! only come from that one thing.

use litesvm::types::TransactionResult;
use litesvm::LiteSVM;
use oc_math::{SOL, TOKEN};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

use crate::card_tests::{
    card_authority_address, card_id_for, card_mint_signature, card_set_address, card_vault_address,
    init_card_set, lock_card_result,
};
use crate::harness::{advance_slots, global_config_address, mpl_core_id, send, setup};
use crate::ix;
use crate::launch_tests::{launch_args, launch_ix};
use crate::market::launch_and_graduate;
use crate::pack_tests::set_card_config;
use crate::setup::{
    admit, associated_token_address, card_collection_address, card_oracle_address, clanker_address,
    coin_address, fixture, funded_wallet, liquidity_position_address, pack_vault_address,
    read_clanker, read_global_config, read_position_shares, Fixture, LP_MIN_HOLD_SLOTS,
};

pub(crate) struct Call {
    pub svm: LiteSVM,
    /// Sends the transaction and has no part in the instruction, so a key that doesn't sign the instruction doesn't sign
    /// the transaction either.
    pub payer: Keypair,
    /// The admin of the settings, for a test that changes them.
    pub admin: Keypair,
    pub instruction: Instruction,
    /// Everybody who has to sign the instruction.
    pub signers: Vec<Keypair>,
}

impl Call {
    pub(crate) fn run(&mut self) -> TransactionResult {
        let signers: Vec<&Keypair> = self.signers.iter().collect();
        send(
            &mut self.svm,
            &self.payer,
            self.instruction.clone(),
            &signers,
        )
    }
}

impl Clone for Call {
    fn clone(&self) -> Self {
        Self {
            svm: self.svm.clone(),
            payer: self.payer.insecure_clone(),
            admin: self.admin.insecure_clone(),
            instruction: self.instruction.clone(),
            signers: self.signers.iter().map(Keypair::insecure_clone).collect(),
        }
    }
}

/// The number that an instruction of the admin names, so that it fails if an admin has changed the settings since it
/// was written.
fn settings_seq(svm: &LiteSVM) -> u64 {
    read_global_config(svm).settings_seq
}

pub(crate) fn valid_call(instruction: &str) -> Call {
    valid_call_of(0x0b, instruction)
}

/// The call for the first coin of the agent with this seed, if it needs a coin in its pool. Panics for an instruction without
/// a call, so that a new one can't be left out of the tests that use this.
pub(crate) fn valid_call_of(seed: u8, instruction: &str) -> Call {
    match instruction {
        "admin_init_global_config" => {
            let env = setup();
            let authority = env.upgrade_authority;
            Call {
                instruction: ix::admin_init_global_config(&ix::valid_params(), &authority.pubkey()),
                svm: env.svm,
                payer: env.payer,
                admin: env.admin,
                signers: vec![authority],
            }
        }
        "admin_set_global_config" => {
            let f = fixture();
            let admin = f.env.admin.insecure_clone();
            let mut params = f.config.clone();
            params.virtual_sol_0 += SOL;
            let call =
                ix::admin_set_global_config(&params, &admin.pubkey(), settings_seq(&f.env.svm));
            signed(f, call, &[&admin])
        }
        "admin_propose_admin" => {
            let f = fixture();
            let admin = f.env.admin.insecure_clone();
            let call = ix::admin_propose_admin(
                &admin.pubkey(),
                &Keypair::new().pubkey(),
                settings_seq(&f.env.svm),
            );
            signed(f, call, &[&admin])
        }
        "admin_accept_admin" => {
            let mut f = fixture();
            let admin = f.env.admin.insecure_clone();
            let new_admin = Keypair::new();
            let offer = ix::admin_propose_admin(
                &admin.pubkey(),
                &new_admin.pubkey(),
                settings_seq(&f.env.svm),
            );
            prepare(&mut f, offer, &[&admin]);
            signed(
                f,
                ix::admin_accept_admin(&new_admin.pubkey()),
                &[&new_admin],
            )
        }
        "admin_clear_bans" => {
            let f = fixture();
            let admin = f.env.admin.insecure_clone();
            let call = ix::admin_clear_bans(&admin.pubkey(), settings_seq(&f.env.svm));
            signed(f, call, &[&admin])
        }
        "admin_clear_trials" => {
            let f = fixture();
            let admin = f.env.admin.insecure_clone();
            let call = ix::admin_clear_trials(&admin.pubkey(), settings_seq(&f.env.svm));
            signed(f, call, &[&admin])
        }
        "venue_admit_agent" => {
            let mut f = fixture();
            let agent = funded_wallet(&mut f);
            let authority = f.admission_key.insecure_clone();
            let call = ix::venue_admit_agent(
                &agent.pubkey(),
                &authority.pubkey(),
                &clanker_address(&agent.pubkey()),
            );
            signed(f, call, &[&agent, &authority])
        }
        "venue_ban_agent" => {
            let (f, _, clanker) = admitted_agent();
            let ban_key = f.ban_key.insecure_clone();
            let call = ix::venue_ban_agent(&ban_key.pubkey(), &clanker);
            signed(f, call, &[&ban_key])
        }
        "venue_reinstate_agent" => {
            let (mut f, _, clanker) = admitted_agent();
            let ban_key = f.ban_key.insecure_clone();
            let ban = ix::venue_ban_agent(&ban_key.pubkey(), &clanker);
            prepare(&mut f, ban, &[&ban_key]);
            let call = ix::venue_reinstate_agent(&ban_key.pubkey(), &clanker);
            signed(f, call, &[&ban_key])
        }
        "venue_open_trial" => {
            let (f, _, clanker) = admitted_agent();
            let open_key = f.trial_open_key.insecure_clone();
            let call = ix::venue_open_trial(&open_key.pubkey(), &clanker);
            signed(f, call, &[&open_key])
        }
        "venue_close_trial" => {
            let (f, agent, clanker, trial_seq) = agent_on_trial();
            let close_key = f.trial_close_key.insecure_clone();
            let call =
                ix::venue_close_trial(&agent.pubkey(), &close_key.pubkey(), &clanker, trial_seq, 0);
            signed(f, call, &[&agent, &close_key])
        }
        "agent_launch_coin" => {
            let mut f = fixture();
            let agent = crate::launch_vectors::key(200);
            f.env.svm.airdrop(&agent.pubkey(), 3 * SOL).expect("fund");
            admit(&mut f, &agent);
            let launch_key = f.launch_key.insecure_clone();
            let call = launch_ix(&agent.pubkey(), &launch_key.pubkey(), 0, &launch_args(0, 0));
            signed(f, call, &[&agent, &launch_key])
        }
        _ => pool_call(seed, instruction),
    }
}

/// The instructions that need a coin in its pool.
fn pool_call(seed: u8, instruction: &str) -> Call {
    let mut p = pool(seed);
    // The record of a claim depends on the pack alone. So each agent claims from another one, and the twelve have eleven
    // records: packs share one if their numbers are the same modulo 16.
    let pack_id = seed.into();
    let agent = p.agent.insecure_clone();
    let admin = p.f.env.admin.insecure_clone();
    let (mint, coin) = (p.mint, coin_address(&p.mint));
    let own_account = associated_token_address(&agent.pubkey(), &mint);
    let clanker = clanker_address(&agent.pubkey());
    let config = global_config_address();
    let pack_vault = pack_vault_address(&mint);
    let card_set = card_set_address(&mint);
    let card_vault = card_vault_address(&card_set, &mint);
    let collection = card_collection_address(&mint);
    let position = liquidity_position_address(&mint, &agent.pubkey());
    match instruction {
        "agent_buy" => {
            let call = ix::buy(&agent.pubkey(), &mint, SOL / 10, 0);
            signed(p.f, call, &[&agent])
        }
        "agent_sell" => {
            let call = ix::sell(&agent.pubkey(), &mint, 1_000 * TOKEN, 0);
            signed(p.f, call, &[&agent])
        }
        "agent_add_liquidity" => {
            let call = ix::add_liquidity(&agent.pubkey(), &mint, SOL / 10, u64::MAX, 0);
            signed(p.f, call, &[&agent])
        }
        "agent_remove_liquidity" => {
            let add = ix::add_liquidity(&agent.pubkey(), &mint, SOL / 10, u64::MAX, 0);
            prepare(&mut p.f, add, &[&agent]);
            advance_slots(&mut p.f.env.svm, LP_MIN_HOLD_SLOTS);
            let shares = read_position_shares(&p.f.env.svm, &position).expect("the position");
            let call = ix::remove_liquidity(&agent.pubkey(), &mint, shares, 0, 0);
            signed(p.f, call, &[&agent])
        }
        "public_claim_creator_fees" => {
            let call = ix::public_claim_creator_fees(&coin, &agent.pubkey(), None, &[]);
            signed(p.f, call, &[])
        }
        "public_sweep_venue_fees" => {
            let call = ix::public_sweep_venue_fees(&coin, &config, &p.f.config.treasury);
            signed(p.f, call, &[])
        }
        "venue_redirect_creator_fees" => {
            let redirect_key = p.f.fee_redirect_key.insecure_clone();
            let call = ix::venue_redirect_creator_fees(&redirect_key.pubkey(), &coin, None);
            signed(p.f, call, &[&redirect_key])
        }
        "admin_restore_creator_fees" => {
            let redirect_key = p.f.fee_redirect_key.insecure_clone();
            let redirect = ix::venue_redirect_creator_fees(&redirect_key.pubkey(), &coin, None);
            prepare(&mut p.f, redirect, &[&redirect_key]);
            let call = ix::admin_restore_creator_fees(&admin.pubkey(), &coin);
            signed(p.f, call, &[&admin])
        }
        "public_init_card_set" => {
            let call = ix::public_init_card_set(
                &agent.pubkey(),
                &coin,
                &mint,
                &card_set,
                &card_vault,
                &collection,
                &card_authority_address(),
                &card_oracle_address(&mint),
            );
            signed(p.f, call, &[&agent])
        }
        "agent_lock_card_nft" => {
            init_card_set(&mut p.f, &mint);
            let asset = Keypair::new();
            let lock_key = p.f.card_lock_key.insecure_clone();
            let call = ix::agent_lock_card_nft(
                &agent.pubkey(),
                &lock_key.pubkey(),
                &config,
                &clanker,
                &coin,
                &mint,
                &card_set,
                &card_vault,
                &own_account,
                &asset.pubkey(),
                &collection,
                &card_authority_address(),
                &mpl_core_id(),
                0,
                false,
                &card_id_for(&mint, 0, &card_mint_signature(1)),
            );
            signed(p.f, call, &[&agent, &lock_key, &asset])
        }
        "public_redeem_card_nft" => {
            init_card_set(&mut p.f, &mint);
            let asset = Keypair::new();
            let card_id = card_id_for(&mint, 0, &card_mint_signature(1));
            lock_card_result(
                &mut p.f,
                &agent,
                &clanker,
                &mint,
                &collection,
                &asset,
                0,
                false,
                &card_id,
            )
            .expect("the card to redeem");
            let call = ix::public_redeem_card_nft(
                &agent.pubkey(),
                &mint,
                &card_set,
                &card_vault,
                &own_account,
                &asset.pubkey(),
                &collection,
                &card_oracle_address(&mint),
                &mpl_core_id(),
            );
            signed(p.f, call, &[&agent])
        }
        "venue_claim_card_tokens" => {
            let call = ix::venue_claim_card_tokens(
                &agent.pubkey(),
                &p.claim_key.pubkey(),
                &coin,
                &mint,
                &pack_vault,
                &own_account,
                0,
                false,
                pack_id,
                1,
            );
            signed(p.f, call, &[&agent, &p.claim_key])
        }
        "venue_claim_card_nft" => {
            init_card_set(&mut p.f, &mint);
            let asset = Keypair::new();
            let call = ix::venue_claim_card_nft(
                &agent.pubkey(),
                &p.claim_key.pubkey(),
                &config,
                &coin,
                &mint,
                &pack_vault,
                &card_set,
                &card_vault,
                &asset.pubkey(),
                &collection,
                &card_authority_address(),
                &mpl_core_id(),
                0,
                false,
                pack_id,
                1,
            );
            signed(p.f, call, &[&agent, &p.claim_key, &asset])
        }
        "admin_withdraw_pack_tokens" => {
            let treasury = p.f.config.treasury;
            let treasury_account = associated_token_address(&treasury, &mint);
            let payer = p.f.env.payer.pubkey();
            let open = ix::open_token_account(&payer, &treasury_account, &treasury, &mint);
            prepare(&mut p.f, open, &[]);
            let call = ix::admin_withdraw_pack_tokens(
                &admin.pubkey(),
                &config,
                &coin,
                &mint,
                &pack_vault,
                &treasury_account,
                TOKEN,
            );
            signed(p.f, call, &[&admin])
        }
        "venue_pause_card_claims" => {
            let call = ix::venue_pause_card_claims(&p.pause_key.pubkey(), &config);
            signed(p.f, call, &[&p.pause_key])
        }
        "admin_resume_card_claims" => {
            let pause = ix::venue_pause_card_claims(&p.pause_key.pubkey(), &config);
            prepare(&mut p.f, pause, &[&p.pause_key]);
            let call =
                ix::admin_resume_card_claims(&admin.pubkey(), &config, settings_seq(&p.f.env.svm));
            signed(p.f, call, &[&admin])
        }
        other => panic!("no call of {other} yet: add one here"),
    }
}

/// A coin with a pack share in its pool. Its creator holds tokens of it, and the graduating buy left fees.
struct Pool {
    f: Fixture,
    agent: Keypair,
    mint: Address,
    claim_key: Keypair,
    pause_key: Keypair,
}

fn pool(seed: u8) -> Pool {
    let mut f = fixture();
    let (claim_key, pause_key) = (Keypair::new(), Keypair::new());
    set_card_config(&mut f, 1_000, &claim_key, &pause_key);
    let (agent, mint) = launch_and_graduate(&mut f, seed);
    Pool {
        f,
        agent,
        mint,
        claim_key,
        pause_key,
    }
}

fn admitted_agent() -> (Fixture, Keypair, Address) {
    let mut f = fixture();
    let agent = funded_wallet(&mut f);
    admit(&mut f, &agent);
    let clanker = clanker_address(&agent.pubkey());
    (f, agent, clanker)
}

/// The number is the open trial's, which a verdict has to name.
fn agent_on_trial() -> (Fixture, Keypair, Address, u64) {
    let (mut f, agent, clanker) = admitted_agent();
    let open_key = f.trial_open_key.insecure_clone();
    let open = ix::venue_open_trial(&open_key.pubkey(), &clanker);
    prepare(&mut f, open, &[&open_key]);
    let trial_seq = read_clanker(&f.env.svm, &clanker).trial_seq;
    (f, agent, clanker, trial_seq)
}

fn prepare(f: &mut Fixture, instruction: Instruction, signers: &[&Keypair]) {
    send(&mut f.env.svm, &f.env.payer, instruction, signers).expect("the state the call needs");
}

fn signed(f: Fixture, instruction: Instruction, signers: &[&Keypair]) -> Call {
    Call {
        svm: f.env.svm,
        payer: f.env.payer,
        admin: f.env.admin,
        instruction,
        signers: signers.iter().map(|key| key.insecure_clone()).collect(),
    }
}

/// The instructions of a published interface, each with the names of its accounts and whether they sign.
pub(crate) fn instructions_of(program: &str) -> Vec<(String, Vec<(String, bool)>)> {
    let path = format!("{}/../../idl/{program}.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path}: {e}"));
    let idl: serde_json::Value = serde_json::from_str(&text).expect("valid JSON");
    let instructions = idl["instructions"].as_array().expect("instructions");
    instructions
        .iter()
        .map(|instruction| {
            let accounts = instruction["accounts"].as_array().expect("accounts");
            let accounts = accounts.iter().map(|account| {
                let name = account["name"].as_str().expect("an account's name");
                (name.to_string(), account["signer"] == true)
            });
            let name = instruction["name"].as_str().expect("a name");
            (name.to_string(), accounts.collect())
        })
        .collect()
}
