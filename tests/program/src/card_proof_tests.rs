//! What a redeem refuses, a fake card, a card that was redeemed before and a frozen card, and what the buyer of a card
//! gets.
//!
//! Next to each refusal stands the same kind of call that goes through, so that no refusal rests on a wrongly written
//! instruction.

use crate::card_tests::{card_authority_address, redeem_call, CardWorld};
use crate::core_ix::{
    add_plugin_v1, burn_v1, create_collection_v1, create_v1, move_into_collection,
    read_core_account, set_frozen, transfer_v1, UpdateAuthority, BURN_DELEGATE_PLUGIN,
    FREEZE_DELEGATE_PLUGIN, INVALID_AUTHORITY, NO_APPROVALS, TRANSFER_DELEGATE_PLUGIN,
};
use crate::harness::{expect_custom_error, expect_error_named, send, send_all};
use crate::ix::CARD_AMOUNTS;
use crate::setup::{card_oracle_address, funded_wallet, set_account_bytes};
use litesvm::types::TransactionResult;
use solana_address::Address;
use solana_keypair::{Keypair, Signer};

const ULTRA_RARE: u8 = 3;

/// The wallet asks Core for an asset with the name of an Ultra Rare card, in the collection if there is one.
/// Returns the asset's address.
fn fake_card(
    w: &mut CardWorld,
    wallet: &Keypair,
    collection: Option<&Address>,
    update_authority: Option<&Address>,
) -> (Address, TransactionResult) {
    let asset = Keypair::new();
    let call = create_v1(
        &asset.pubkey(),
        collection,
        &wallet.pubkey(),
        update_authority,
        "Ultra Rare",
    );
    let result = send(&mut w.f.env.svm, wallet, call, &[&asset]);
    (asset.pubkey(), result)
}

fn collection_of(w: &mut CardWorld, wallet: &Keypair, burn_delegate: Option<&Address>) -> Address {
    let collection = Keypair::new();
    let call = create_collection_v1(&collection.pubkey(), &wallet.pubkey(), burn_delegate);
    send(&mut w.f.env.svm, wallet, call, &[&collection]).expect("a collection");
    collection.pubkey()
}

fn update_authority_of(w: &CardWorld, asset: &Address) -> UpdateAuthority {
    read_core_account(&w.f.env.svm, asset).0.update_authority
}

/// Core puts an asset into a collection when the collection's update authority signs, and for a coin's cards that is
/// the program. A wallet can neither create an asset there nor move one in.
#[test]
fn no_wallet_puts_a_card_into_a_coins_collection() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let faker = funded_wallet(&mut w.f);
    let coins_collection = w.collection;
    let own_collection = collection_of(&mut w, &faker, None);

    let (_, created) = fake_card(&mut w, &faker, Some(&own_collection), None);
    created.expect("an asset in the wallet's own collection");
    let (fake, refused) = fake_card(&mut w, &faker, Some(&coins_collection), None);
    expect_custom_error(refused, NO_APPROVALS);
    assert!(w.f.env.svm.get_account(&fake).is_none());

    let (moved, created) = fake_card(&mut w, &faker, None, None);
    created.expect("an asset without a collection");
    let call = move_into_collection(&moved, &faker.pubkey(), &own_collection);
    send(&mut w.f.env.svm, &faker, call, &[]).expect("moved into the wallet's own collection");
    assert_eq!(
        update_authority_of(&w, &moved),
        UpdateAuthority::Collection(own_collection)
    );
    let (fake, created) = fake_card(&mut w, &faker, None, None);
    created.expect("another asset without a collection");
    let call = move_into_collection(&fake, &faker.pubkey(), &coins_collection);
    let refused = send(&mut w.f.env.svm, &faker, call, &[]);
    expect_custom_error(refused, INVALID_AUTHORITY);
    assert_eq!(
        update_authority_of(&w, &fake),
        UpdateAuthority::Address(faker.pubkey())
    );
}

/// The name alone doesn't make a card. The tokens in the vault belong to the real Ultra Rare.
#[test]
fn an_asset_outside_the_coins_collection_is_never_paid() {
    let mut w = CardWorld::new(CARD_AMOUNTS[3]);
    let real = w.lock(ULTRA_RARE);
    let faker = funded_wallet(&mut w.f);
    // Core lets a wallet write any address into an asset as its update authority, also the one of the coin's collection.
    // That doesn't put the asset into the collection.
    let (program_signer, coins_collection) = (card_authority_address(), w.collection);
    let burnable = collection_of(&mut w, &faker, Some(&faker.pubkey()));
    for (what, collection, update_authority) in [
        ("without a collection", None, None),
        ("that names the program", None, Some(&program_signer)),
        ("that names the collection", None, Some(&coins_collection)),
        ("in another collection", Some(&burnable), None),
    ] {
        let (fake, created) = fake_card(&mut w, &faker, collection, update_authority);
        created.expect("Core creates the asset");
        let expected = match (collection, update_authority) {
            (Some(collection), _) => UpdateAuthority::Collection(*collection),
            (None, Some(address)) => UpdateAuthority::Address(*address),
            (None, None) => UpdateAuthority::Address(faker.pubkey()),
        };
        assert_eq!(update_authority_of(&w, &fake), expected);
        let refused = w.redeem_by(&faker, &fake);
        assert!(refused.is_err(), "paid for an asset {what}");
        expect_error_named(refused, "AccountMismatch");
    }
    assert_eq!(w.vault_tokens(), CARD_AMOUNTS[3]);
    w.redeem(&real).expect("the real card");
    assert_eq!(w.vault_tokens(), 0);
}

/// Anybody can write the bytes of a card into an account of a program of its own.
#[test]
fn the_bytes_of_a_card_in_an_account_that_isnt_cores_are_no_card() {
    let mut w = CardWorld::new(CARD_AMOUNTS[3]);
    let real = w.lock(ULTRA_RARE);
    let before = w.counters();
    let bytes = w.f.env.svm.get_account(&real).expect("the card").data;
    let copy = Address::new_unique();
    set_account_bytes(&mut w.f.env.svm, copy, bytes, Address::new_unique());
    expect_error_named(w.redeem(&copy), "AccountMismatch");
    assert_eq!(w.counters(), before);
    assert_eq!(w.vault_tokens(), CARD_AMOUNTS[3]);
    w.redeem(&real).expect("the real card");
}

/// Not twice in one transaction, and not again after its burn. The second card's tokens lie in the same vault.
#[test]
fn a_card_is_paid_only_once() {
    let mut w = CardWorld::new(2 * CARD_AMOUNTS[0]);
    let holder = w.agent.pubkey();
    let (first, second) = (w.lock(0), w.lock(0));
    let redeem = redeem_call(&holder, &w.mint, &w.collection, &first);
    let twice = send_all(&mut w.f.env.svm, &w.agent, &[redeem.clone(), redeem], &[]);
    expect_error_named(twice, "AccountMismatch");
    assert_eq!(w.vault_tokens(), 2 * CARD_AMOUNTS[0]);
    assert_eq!(w.counters().0, [2, 0, 0, 0]);

    w.redeem(&first).expect("the first redeem");
    expect_error_named(w.redeem(&first), "AccountMismatch");
    assert_eq!(w.vault_tokens(), CARD_AMOUNTS[0]);
    assert_eq!(w.counters().0, [1, 0, 0, 0]);
    assert_eq!(w.tokens_of(&holder), CARD_AMOUNTS[0]);
    w.redeem(&second).expect("the other card");
}

/// A holder can give other wallets power over a card. None of them gets its tokens or burns it. A freeze by one of
/// them blocks the redeem until that wallet lifts it.
#[test]
fn a_cards_delegates_can_freeze_it_but_neither_redeem_nor_burn_it() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let holder = w.agent.pubkey();
    let card = w.lock(0);
    let [transferrer, burner, freezer] = std::array::from_fn(|_| funded_wallet(&mut w.f));
    let allow = |w: &mut CardWorld, plugin: u8, data: &[u8], delegate: &Keypair| {
        let to = delegate.pubkey();
        let call = add_plugin_v1(&card, &w.collection, &holder, plugin, data, Some(&to));
        send(&mut w.f.env.svm, &w.agent, call, &[]).expect("the plugin");
    };
    allow(&mut w, TRANSFER_DELEGATE_PLUGIN, &[], &transferrer);
    allow(&mut w, BURN_DELEGATE_PLUGIN, &[], &burner);
    for delegate in [&transferrer, &burner] {
        expect_error_named(w.redeem_by(delegate, &card), "NotCardHolder");
    }
    let oracle = card_oracle_address(&w.mint);
    let burn = burn_v1(&card, &w.collection, &burner.pubkey(), &[oracle]);
    let refused = send(&mut w.f.env.svm, &burner, burn, &[]);
    expect_custom_error(refused, INVALID_AUTHORITY);

    let frozen = [1];
    allow(&mut w, FREEZE_DELEGATE_PLUGIN, &frozen, &freezer);
    expect_custom_error(w.redeem(&card), INVALID_AUTHORITY);
    assert_eq!(w.vault_tokens(), CARD_AMOUNTS[0]);
    let lift = set_frozen(&card, &w.collection, &freezer.pubkey(), false);
    send(&mut w.f.env.svm, &freezer, lift, &[]).expect("the freeze is lifted");
    w.redeem(&card).expect("the redeem");
    assert_eq!(w.tokens_of(&holder), CARD_AMOUNTS[0]);
    assert_eq!(w.counters().0, [0; 4]);
}

/// A frozen card can't be sold, and the rights that the seller gave to others end with the sale.
#[test]
fn the_buyer_of_a_card_isnt_at_risk() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let seller = w.agent.pubkey();
    let card = w.lock(0);
    let [transferrer, freezer, buyer] = std::array::from_fn(|_| funded_wallet(&mut w.f));
    let rights: [(u8, &[u8], &Keypair); 2] = [
        (TRANSFER_DELEGATE_PLUGIN, &[], &transferrer),
        (FREEZE_DELEGATE_PLUGIN, &[1], &freezer),
    ];
    for (plugin, data, to) in rights {
        let to = to.pubkey();
        let call = add_plugin_v1(&card, &w.collection, &seller, plugin, data, Some(&to));
        send(&mut w.f.env.svm, &w.agent, call, &[]).expect("the plugin");
    }
    let transfer = |by: &Address, to: &Address| transfer_v1(&card, &w.collection, by, by, to, &[]);
    let freeze = |frozen| set_frozen(&card, &w.collection, &freezer.pubkey(), frozen);
    let sale = transfer(&seller, &buyer.pubkey());
    let svm = &mut w.f.env.svm;
    let while_frozen = send(svm, &w.agent, sale.clone(), &[]);
    expect_custom_error(while_frozen, INVALID_AUTHORITY);
    send(svm, &freezer, freeze(false), &[]).expect("the freeze is lifted");
    send(svm, &w.agent, sale, &[]).expect("the sale");

    let away = transfer(&transferrer.pubkey(), &transferrer.pubkey());
    expect_custom_error(send(svm, &transferrer, away, &[]), NO_APPROVALS);
    expect_custom_error(send(svm, &freezer, freeze(true), &[]), NO_APPROVALS);
    w.redeem_by(&buyer, &card).expect("the buyer's redeem");
    assert_eq!(w.tokens_of(&buyer.pubkey()), CARD_AMOUNTS[0]);
}
