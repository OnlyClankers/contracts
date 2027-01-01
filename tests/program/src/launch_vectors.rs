//! The salts of the launches that these tests make. A launch needs a salt with which the mint's address ends in `CLKR`,
//! and finding one takes millions of tries, so they are written down here.
//!
//! The program `oc-salt` finds the salt for a new row: `cargo run --release -p oc-salt -- <program id> <agent>
//! <launch count> <threads>` in the root of the repository.

use solana_address::Address;
use solana_keypair::{Keypair, Signer};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// The agent's seed byte, how many coins it launched before, and the salt.
pub(crate) type LaunchVector = (u8, u32, u64);

/// The keypair whose 32 seed bytes are all `seed`.
pub(crate) fn key(seed: u8) -> Keypair {
    Keypair::new_from_array([seed; 32])
}

fn agents_by_pubkey() -> &'static BTreeMap<Address, u8> {
    static AGENTS: OnceLock<BTreeMap<Address, u8>> = OnceLock::new();
    AGENTS.get_or_init(|| {
        let mut map = BTreeMap::new();
        for &(seed, ..) in VECTORS {
            map.entry(key(seed).pubkey()).or_insert(seed);
        }
        map
    })
}

/// The seed bytes of the agents whose first launch is in the table.
pub(crate) fn first_launchers() -> impl Iterator<Item = u8> + Clone {
    let first = VECTORS.iter().filter(|(_, count, _)| *count == 0);
    first.map(|&(seed, ..)| seed)
}

/// The salt for an agent's launch, if the table has one. Without it the mint doesn't end in CLKR.
pub(crate) fn salt_for_or_none(agent: &Address, launch_count: u32) -> Option<u64> {
    let seed = *agents_by_pubkey().get(agent)?;
    VECTORS
        .iter()
        .find(|&&(a_seed, a_count, _)| a_seed == seed && a_count == launch_count)
        .map(|&(.., salt)| salt)
}

/// The salt for an agent's launch.
pub(crate) fn salt_for(agent: &Address, launch_count: u32) -> u64 {
    match salt_for_or_none(agent, launch_count) {
        Some(salt) => salt,
        None => panic!("no salt for launch {launch_count} of {agent}: add a row to `VECTORS`"),
    }
}

/// The mint of a launch with this salt: `["mint", agent, launch count, salt]`, with the count as four bytes and the salt as
/// eight, both little-endian.
pub(crate) fn salted_mint_address(agent: &Address, launch_count: u32, salt: u64) -> Address {
    Address::find_program_address(
        &[
            b"mint",
            agent.as_ref(),
            &launch_count.to_le_bytes(),
            &salt.to_le_bytes(),
        ],
        &crate::harness::program_id(),
    )
    .0
}

/// Two agents whose first coins fit a test that mixes up the accounts of both. A coin's record keeps the bumps of its own
/// accounts, so most pairs would be refused for that alone. An attacker can launch until they agree.
pub(crate) fn two_launchers(fit: impl Fn(&Address, &Address) -> bool) -> (u8, u8) {
    let first_mint = |seed| {
        let agent = key(seed).pubkey();
        salted_mint_address(&agent, 0, salt_for(&agent, 0))
    };
    for one in first_launchers() {
        for other in first_launchers() {
            if one != other && fit(&first_mint(one), &first_mint(other)) {
                return (one, other);
            }
        }
    }
    panic!(
        "No two agents in launch_vectors.rs have first coins with the same bumps. That is about the addresses of these \
         tests, not about the programs: add another agent there."
    )
}

/// The table, by seed byte, then by launch number.
pub(crate) const VECTORS: &[LaunchVector] = &[
    (0x0b, 0, 23374519),
    (0xc8, 0, 30098626),
    (0xc8, 1, 33320654),
    (0xc9, 0, 31287896),
    (0xc9, 1, 16237475),
    (0xca, 0, 140216672),
    (0xcb, 0, 25650895),
    (0xcc, 0, 29815451),
    (0xce, 0, 18080447),
    (0xd3, 0, 64440472),
    (0xd4, 0, 15683128),
    (0xd4, 1, 3691022),
    (0xd4, 2, 57541399),
    (0xd4, 3, 19450237),
    (0xd4, 4, 1154316),
    (0xd4, 5, 26492457),
    (0xd5, 0, 20454432),
    (0xd5, 1, 20940001),
    (0xd5, 2, 3131051),
    (0xd5, 3, 40138481),
    (0xd5, 4, 23577107),
    (0xd5, 5, 38363164),
    (0xd6, 0, 18193338),
    (0xd6, 1, 19753104),
    (0xd6, 2, 48857297),
    (0xd6, 3, 16969862),
    (0xd6, 4, 106555641),
    (0xd6, 5, 5563123),
    (0xd7, 0, 1040933),
    (0xd7, 1, 21291468),
    (0xd7, 2, 5936854),
    (0xd7, 3, 12446212),
    (0xd7, 4, 41594389),
    (0xd7, 5, 95019571),
];

/// Names the agent of every row that needs another salt, with the command that finds it.
#[test]
fn every_salt_makes_a_mint_that_ends_in_clkr() {
    let program = crate::harness::program_id();
    let wrong: Vec<String> = VECTORS
        .iter()
        .filter_map(|&(seed, launch_count, salt)| {
            let agent = key(seed).pubkey();
            let mint = salted_mint_address(&agent, launch_count, salt);
            let command =
                format!("cargo run --release -p oc-salt -- {program} {agent} {launch_count} 8");
            let fits = oc_math::mint_ends_in_clkr(&mint.to_bytes());
            (!fits).then(|| format!("({seed:#04x}, {launch_count}): {command}"))
        })
        .collect();
    assert!(
        wrong.is_empty(),
        "These rows of launch_vectors.rs need another salt. In the root of the repository, each command prints it, with 8 threads:\n{}",
        wrong.join("\n")
    );
}
