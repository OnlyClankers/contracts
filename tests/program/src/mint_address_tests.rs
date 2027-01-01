//! The address of a coin's mint ends in `CLKR`. The agent finds a salt that gives such an address, and the launch
//! names the salt next to the mint.

use crate::harness::{expect_error_named, global_config_address, send};
use crate::ix::agent_launch_coin;
use crate::launch_tests::launch_args;
use crate::launch_vectors::{key, salt_for, salted_mint_address};
use crate::setup::{
    admit, associated_token_address, clanker_address, coin_address, fixture, pack_vault_address,
};
use litesvm::types::TransactionResult;
use oc_math::SOL;
use solana_address::Address;
use solana_keypair::{Keypair, Signer};

/// An agent's first launch, with this mint and this salt.
fn launch(agent: &Keypair, mint: &Address, salt: u64) -> TransactionResult {
    let mut f = fixture();
    f.env
        .svm
        .airdrop(&agent.pubkey(), 5 * SOL)
        .expect("SOL for the rent");
    admit(&mut f, agent);
    let coin = coin_address(mint);
    let call = agent_launch_coin(
        &agent.pubkey(),
        &f.launch_key.pubkey(),
        &clanker_address(&agent.pubkey()),
        &global_config_address(),
        mint,
        &coin,
        &associated_token_address(&coin, mint),
        &pack_vault_address(mint),
        &associated_token_address(&agent.pubkey(), mint),
        &launch_args(0, 0),
        salt,
    );
    send(&mut f.env.svm, agent, call, &[&f.launch_key])
}

#[test]
fn the_salt_has_to_give_the_mint_in_the_transaction() {
    let agent = key(200);
    let salt = salt_for(&agent.pubkey(), 0);
    let mint = salted_mint_address(&agent.pubkey(), 0, salt);
    let refused = launch(&agent, &mint, salt + 1);
    expect_error_named(refused, "AccountMismatch");
    launch(&agent, &mint, salt).expect("the launch with the mint's own salt");
}

#[test]
fn a_mint_has_to_end_in_clkr() {
    let agent = key(200);
    let mint = salted_mint_address(&agent.pubkey(), 0, 0);
    assert!(!mint.to_string().ends_with("CLKR"));
    expect_error_named(launch(&agent, &mint, 0), "MintNotClkr");
}
