//! What an agent can turn into a card, and what the card then says about itself.

use crate::card_tests::{
    card_authority_address, card_set_address, card_vault_address, card_world, init_card_set,
    CardWorld,
};
use crate::core_ix::{borsh_string, read_core_account, CoreAccount, UpdateAuthority};
use crate::harness::{expect_error_named, global_config_address, mpl_core_id, send};
use crate::ix::{agent_lock_card_nft, open_token_account, CARD_AMOUNTS};
use crate::launch_vectors::two_launchers;
use crate::market::launch_and_graduate;
use crate::setup::{
    associated_token_address, associated_token_program_id, card_collection_address,
    clanker_address, coin_address, fixture, funded_wallet, read_token_amount,
    token_2022_program_id, METADATA_HOST,
};
use solana_address::Address;
use solana_keypair::{Keypair, Signer};

const CARD_ID: [u8; 32] = [7; 32];

/// A card pays out the tokens of its collection's coin. Tokens of one coin must not make a card of another,
/// which could be worth far more. The program signs for the collections of all coins, so nothing but the lock
/// itself keeps them apart.
#[test]
fn tokens_of_one_coin_never_make_a_card_of_another() {
    // The dear coin's set keeps the bump of its own vault. The vault for the cheap mint has the same one.
    let vault_bump = |set: &Address, mint: &Address| {
        let token_program = token_2022_program_id();
        let seeds = [set.as_ref(), token_program.as_ref(), mint.as_ref()];
        Address::find_program_address(&seeds, &associated_token_program_id()).1
    };
    let (cheap_creator, dear_creator) = two_launchers(|cheap, dear| {
        let set = card_set_address(dear);
        vault_bump(&set, cheap) == vault_bump(&set, dear)
    });
    let mut f = fixture();
    let agent = funded_wallet(&mut f);
    let (cheap, own_collection) = card_world(&mut f, cheap_creator, &agent, CARD_AMOUNTS[0]);
    let (_, dear) = launch_and_graduate(&mut f, dear_creator);
    init_card_set(&mut f, &dear);

    let (cheap_set, dear_set) = (card_set_address(&cheap), card_set_address(&dear));
    // Anybody can open the token account in which the dear coin's set holds tokens of the cheap coin.
    let crossed_vault = card_vault_address(&dear_set, &cheap);
    let open = open_token_account(&agent.pubkey(), &crossed_vault, &dear_set, &cheap);
    send(&mut f.env.svm, &agent, open, &[]).expect("the crossed vault");

    let own_vault = card_vault_address(&cheap_set, &cheap);
    let dear_collection = card_collection_address(&dear);
    let own_tokens = associated_token_address(&agent.pubkey(), &cheap);
    let asset = Keypair::new();
    let lock = |set: &Address, vault: &Address, collection: &Address| {
        agent_lock_card_nft(
            &agent.pubkey(),
            &f.card_lock_key.pubkey(),
            &global_config_address(),
            &clanker_address(&agent.pubkey()),
            &coin_address(&cheap),
            &cheap,
            set,
            vault,
            &own_tokens,
            &asset.pubkey(),
            collection,
            &card_authority_address(),
            &mpl_core_id(),
            0,
            false,
            &CARD_ID,
        )
    };
    let signers = [&f.card_lock_key, &asset];
    for (what, call) in [
        ("set", lock(&dear_set, &crossed_vault, &dear_collection)),
        ("collection", lock(&cheap_set, &own_vault, &dear_collection)),
    ] {
        let refused = send(&mut f.env.svm, &agent, call, &signers);
        assert!(
            refused.is_err(),
            "a card was made with the other coin's {what}"
        );
        expect_error_named(refused, "AccountMismatch");
    }
    let own = lock(&cheap_set, &own_vault, &own_collection);
    send(&mut f.env.svm, &agent, own, &signers).expect("the lock with its own coin's accounts");
    assert_eq!(
        read_token_amount(&f.env.svm, &own_tokens),
        0,
        "one card was paid"
    );
}

/// A card's name and attributes never change, so a wrong word stays for good. A wallet or a market shows them, and
/// the redeem reads the rarity from the name.
#[test]
fn every_card_says_its_rarity_its_tokens_and_its_coin() {
    let mut w = CardWorld::new(2 * CARD_AMOUNTS.iter().sum::<u64>());
    let cards = [
        ("Common", "common", "1000"),
        ("Uncommon", "uncommon", "10000"),
        ("Rare", "rare", "1000000"),
        ("Ultra Rare", "ultra", "10000000"),
    ];
    for (rarity, (name, word, tokens)) in (0u8..).zip(cards) {
        for (first_edition, suffix, answer) in [(false, "", "no"), (true, " · 1st Ed", "yes")] {
            let card_id = [2 * rarity + u8::from(first_edition) + 1; 32];
            let asset = Keypair::new();
            w.lock_as(&asset, rarity, first_edition, &card_id)
                .expect("the lock");
            let id = Address::new_from_array(card_id).to_string();
            let (card, bytes) = read_core_account(&w.f.env.svm, &asset.pubkey());
            assert_eq!(
                card,
                CoreAccount {
                    owner: Some(w.agent.pubkey()),
                    update_authority: UpdateAuthority::Collection(w.collection),
                    name: format!("{name}{suffix}"),
                    uri: format!("{METADATA_HOST}card-{id}.json"),
                }
            );
            let mint = w.mint.to_string();
            let mut attributes = 5u32.to_le_bytes().to_vec();
            for (key, value) in [
                ("coin", mint.as_str()),
                ("rarity", word),
                ("first_edition", answer),
                ("card_id", id.as_str()),
                ("tokens", tokens),
            ] {
                attributes.extend(borsh_string(key));
                attributes.extend(borsh_string(value));
            }
            assert!(
                bytes
                    .windows(attributes.len())
                    .any(|part| part == attributes),
                "the attributes of {name}{suffix}"
            );
        }
    }
}
