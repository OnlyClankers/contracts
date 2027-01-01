//! Card packs: the pack vault that graduation fills, the venue's claims out of it as tokens or as a card NFT, the
//! pause, and the admin's withdrawal.

use crate::card_tests::{
    card_authority_address, card_counters, card_set_address, card_vault_address, init_card_set,
    redeem_card,
};
use crate::core_ix::read_core_account;
use crate::events::{
    expect_card_claimed, expect_card_claims_paused, expect_card_claims_resumed,
    expect_coin_graduated, expect_pack_tokens_withdrawn, expect_trade, CardClaimedEvent,
    CardClaimsEvent, PackTokensWithdrawnEvent,
};
use crate::harness::{
    advance_slots, current_slot, expect_error_named, global_config_address, mpl_core_id, send,
    send_admin, send_all,
};
use crate::ix::{
    admin_resume_card_claims, admin_set_global_config, admin_withdraw_pack_tokens,
    open_token_account, params_with_pack, token_transfer_checked, venue_claim_card_nft,
    venue_claim_card_tokens, venue_pause_card_claims, ParamsArgs, CARD_AMOUNTS,
};
use crate::market::{buy, graduate, launch, launch_and_graduate};
use crate::setup::{
    admit, associated_token_address, card_collection_address, coin_address, fixture, funded_wallet,
    pack_claim_bitset_address, pack_vault_address, read_coin, read_global_config,
    read_token_amount, Fixture, METADATA_HOST, TOKEN_DECIMALS,
};
use litesvm::types::TransactionResult;
use oc_math::{SOL, TOKEN};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

const COMMON: u8 = 0;
const UNCOMMON: u8 = 1;
const RARE: u8 = 2;
const ULTRA_RARE: u8 = 3;

/// The pack tokens of a coin with a pack share of 10%.
const PACK_TOKENS: u64 = 100_000_000 * TOKEN;

fn set_params(f: &mut Fixture, params: &ParamsArgs) {
    let admin = &f.env.admin;
    let set = |seq| admin_set_global_config(params, &admin.pubkey(), seq);
    send_admin(&mut f.env.svm, admin, set, &[]).expect("the settings");
}

/// Sets the claim key, the pause key and the pack share of new coins.
pub(crate) fn set_card_config(f: &mut Fixture, share_bps: u16, claim: &Keypair, pause: &Keypair) {
    f.config = params_with_pack(&f.config, &claim.pubkey(), &pause.pubkey(), share_bps);
    let params = f.config.clone();
    set_params(f, &params);
}

/// A launched coin, an agent that claims its cards, at first the coin's creator, and the keys for claims and for
/// their pause.
struct PackWorld {
    f: Fixture,
    agent: Keypair,
    mint: Address,
    claim_key: Keypair,
    pause_key: Keypair,
}

impl PackWorld {
    fn on_the_curve(share_bps: u16) -> PackWorld {
        let mut f = fixture();
        let (claim_key, pause_key) = (Keypair::new(), Keypair::new());
        set_card_config(&mut f, share_bps, &claim_key, &pause_key);
        let (agent, mint) = launch(&mut f, 0x0b);
        PackWorld {
            f,
            agent,
            mint,
            claim_key,
            pause_key,
        }
    }

    /// A graduated coin with a pack share of 10% and with a card set.
    fn graduated() -> PackWorld {
        let mut w = PackWorld::on_the_curve(1_000);
        w.graduate();
        w
    }

    fn graduate(&mut self) {
        graduate(&mut self.f, &self.agent, &self.mint);
        init_card_set(&mut self.f, &self.mint);
    }

    fn pack_vault_tokens(&self) -> u64 {
        read_token_amount(&self.f.env.svm, &pack_vault_address(&self.mint))
    }

    fn card_vault(&self) -> Address {
        card_vault_address(&card_set_address(&self.mint), &self.mint)
    }

    fn token_account(&self) -> Address {
        associated_token_address(&self.agent.pubkey(), &self.mint)
    }

    fn agents_tokens(&self) -> u64 {
        read_token_amount(&self.f.env.svm, &self.token_account())
    }

    /// The claim of a pack's card as tokens, with every account in its place.
    fn tokens_claim(&self, rarity: u8, pack: u64, number: u8) -> Instruction {
        venue_claim_card_tokens(
            &self.agent.pubkey(),
            &self.claim_key.pubkey(),
            &coin_address(&self.mint),
            &self.mint,
            &pack_vault_address(&self.mint),
            &self.token_account(),
            rarity,
            false,
            pack,
            number,
        )
    }

    /// The claim of a pack's card as the NFT `asset`, with every account in its place.
    fn nft_claim(&self, asset: &Address, rarity: u8, pack: u64, number: u8) -> Instruction {
        venue_claim_card_nft(
            &self.agent.pubkey(),
            &self.claim_key.pubkey(),
            &global_config_address(),
            &coin_address(&self.mint),
            &self.mint,
            &pack_vault_address(&self.mint),
            &card_set_address(&self.mint),
            &self.card_vault(),
            asset,
            &card_collection_address(&self.mint),
            &card_authority_address(),
            &mpl_core_id(),
            rarity,
            false,
            pack,
            number,
        )
    }

    fn claim_tokens(&mut self, rarity: u8, pack: u64, number: u8) -> TransactionResult {
        let call = self.tokens_claim(rarity, pack, number);
        send(&mut self.f.env.svm, &self.agent, call, &[&self.claim_key])
    }

    fn claim_nft(
        &mut self,
        asset: &Keypair,
        rarity: u8,
        pack: u64,
        number: u8,
    ) -> TransactionResult {
        let call = self.nft_claim(&asset.pubkey(), rarity, pack, number);
        let signers = [&self.claim_key, asset];
        send(&mut self.f.env.svm, &self.agent, call, &signers)
    }

    /// Both forms of the claim are refused with this error.
    #[track_caller]
    fn refuse_both(&mut self, rarity: u8, pack: u64, number: u8, error: &str) {
        let before = self.pack_vault_tokens();
        let refused = self.claim_tokens(rarity, pack, number);
        assert!(refused.is_err(), "claimed as tokens in spite of {error}");
        expect_error_named(refused, error);
        let refused = self.claim_nft(&Keypair::new(), rarity, pack, number);
        assert!(refused.is_err(), "claimed as an NFT in spite of {error}");
        expect_error_named(refused, error);
        assert_eq!(self.pack_vault_tokens(), before);
    }

    fn pause(&mut self) {
        let pause = venue_pause_card_claims(&self.pause_key.pubkey(), &global_config_address());
        send(
            &mut self.f.env.svm,
            &self.f.env.payer,
            pause,
            &[&self.pause_key],
        )
        .expect("the pause");
    }

    fn resume(&mut self) {
        let admin = self.f.env.admin.insecure_clone();
        let resume = |seq| admin_resume_card_claims(&admin.pubkey(), &global_config_address(), seq);
        send_admin(&mut self.f.env.svm, &admin, resume, &[]).expect("the end of the pause");
    }

    /// `admin` withdraws pack tokens to the token account of `to`, which is opened first.
    fn withdraw_as(&mut self, admin: &Keypair, to: &Address, tokens: u64) -> TransactionResult {
        let svm = &mut self.f.env.svm;
        let account = associated_token_address(to, &self.mint);
        let open = open_token_account(&admin.pubkey(), &account, to, &self.mint);
        send(svm, admin, open, &[]).expect("the token account");
        let withdraw = admin_withdraw_pack_tokens(
            &admin.pubkey(),
            &global_config_address(),
            &coin_address(&self.mint),
            &self.mint,
            &pack_vault_address(&self.mint),
            &account,
            tokens,
        );
        send(svm, admin, withdraw, &[])
    }

    fn withdraw(&mut self, tokens: u64) -> TransactionResult {
        let admin = self.f.env.admin.insecure_clone();
        let treasury = self.f.config.treasury;
        self.withdraw_as(&admin, &treasury, tokens)
    }

    fn treasurys_tokens(&self) -> u64 {
        let account = associated_token_address(&self.f.config.treasury, &self.mint);
        read_token_amount(&self.f.env.svm, &account)
    }

    fn set_slot(&mut self, slot: u64) {
        let now = current_slot(&self.f.env.svm);
        advance_slots(&mut self.f.env.svm, slot - now);
    }
}

// The pack vault.

/// With a pack share of 10%, 713,790,000 tokens are sold on the curve, the pool opens with 186,210,000, and
/// 100,000,000 go into the pack vault.
#[test]
fn the_graduating_buy_fills_the_pack_vault() {
    let mut w = PackWorld::on_the_curve(1_000);
    let bought = graduate(&mut w.f, &w.agent, &w.mint);
    assert_eq!(
        expect_coin_graduated(&bought).pool_tokens,
        186_210_000 * TOKEN
    );
    let coin = read_coin(&w.f.env.svm, &coin_address(&w.mint));
    assert_eq!((coin.phase, coin.curve_sold), (1, 713_790_000 * TOKEN));
    assert_eq!(w.pack_vault_tokens(), PACK_TOKENS);
}

#[test]
fn nothing_leaves_the_pack_vault_before_graduation() {
    let mut w = PackWorld::on_the_curve(1_000);
    w.refuse_both(COMMON, 1, 1, "NotGraduated");
    expect_error_named(w.withdraw(1), "NotGraduated");
}

#[test]
fn a_coin_without_a_pack_share_has_no_pack_vault() {
    let mut w = PackWorld::on_the_curve(0);
    w.graduate();
    let vault = pack_vault_address(&w.mint);
    assert!(w.f.env.svm.get_account(&vault).is_none());
    for refused in [
        w.claim_tokens(COMMON, 1, 1),
        w.claim_nft(&Keypair::new(), COMMON, 1, 1),
        w.withdraw(1),
    ] {
        expect_error_named(refused, "NoPackVault");
    }
}

/// The vault's tokens leave it by withdrawals until exactly the right number is left.
#[test]
fn a_claim_never_pays_more_than_the_pack_vault_holds() {
    let mut w = PackWorld::graduated();
    let rare = CARD_AMOUNTS[usize::from(RARE)];
    w.withdraw(PACK_TOKENS - (rare - 1)).expect("a withdrawal");
    w.refuse_both(RARE, 1, 1, "InsufficientPackTokens");
    let common = CARD_AMOUNTS[usize::from(COMMON)];
    w.withdraw(rare - 1 - common).expect("a withdrawal");
    w.claim_tokens(COMMON, 1, 1).expect("the last tokens");
    assert_eq!(w.pack_vault_tokens(), 0);
    w.refuse_both(COMMON, 1, 2, "InsufficientPackTokens");
}

#[test]
fn tokens_that_somebody_sends_into_the_pack_vault_can_be_claimed_and_withdrawn() {
    let mut w = PackWorld::graduated();
    let gift = token_transfer_checked(
        &w.token_account(),
        &w.mint,
        &pack_vault_address(&w.mint),
        &w.agent.pubkey(),
        5_000 * TOKEN,
        TOKEN_DECIMALS,
    );
    send(&mut w.f.env.svm, &w.agent, gift, &[]).expect("the gift");
    assert_eq!(w.pack_vault_tokens(), PACK_TOKENS + 5_000 * TOKEN);
    w.claim_tokens(COMMON, 1, 1).expect("a claim");
    let left = PACK_TOKENS + 4_000 * TOKEN;
    assert_eq!(w.pack_vault_tokens(), left);
    w.withdraw(left).expect("all that is left");
    assert_eq!((w.pack_vault_tokens(), w.treasurys_tokens()), (0, left));
}

// Claims.

/// The agent here isn't the coin's creator and has no token account for the coin. The first claim opens it.
#[test]
fn a_claim_as_tokens_pays_the_agent_exactly_what_the_card_is_worth() {
    let mut w = PackWorld::graduated();
    let agent = funded_wallet(&mut w.f);
    admit(&mut w.f, &agent);
    w.agent = agent;
    assert!(w.f.env.svm.get_account(&w.token_account()).is_none());
    let seq = read_coin(&w.f.env.svm, &coin_address(&w.mint)).event_seq;
    let mut paid = 0;
    for (rarity, tokens) in (0u8..).zip(CARD_AMOUNTS) {
        let done = w.claim_tokens(rarity, 7, rarity + 1).expect("the claim");
        paid += tokens;
        assert_eq!(w.agents_tokens(), paid, "rarity {rarity}");
        assert_eq!(w.pack_vault_tokens(), PACK_TOKENS - paid);
        assert_eq!(
            expect_card_claimed(&done),
            CardClaimedEvent {
                mint: w.mint,
                agent: w.agent.pubkey(),
                pack_id: 7,
                pack_slot: rarity + 1,
                rarity,
                first_edition: false,
                tokens,
                asset: None,
                slot: current_slot(&w.f.env.svm),
                seq: seq + u64::from(rarity),
            }
        );
    }
}

/// The card's tokens go into the card vault, from which its holder gets them with a redeem.
#[test]
fn a_claim_as_an_nft_moves_exactly_what_the_card_is_worth_into_the_card_vault() {
    let mut w = PackWorld::graduated();
    let agent = w.agent.pubkey();
    let held = w.agents_tokens();
    let seq = read_coin(&w.f.env.svm, &coin_address(&w.mint)).event_seq;
    let (mut moved, mut live) = (0, [0; 4]);
    let names = ["Common", "Uncommon · 1st Ed", "Rare", "Ultra Rare · 1st Ed"];
    for (rarity, tokens) in (0u8..).zip(CARD_AMOUNTS) {
        let first_edition = rarity % 2 == 1;
        let asset = Keypair::new();
        let mut call = w.nft_claim(&asset.pubkey(), rarity, 9, rarity + 1);
        call.data[9] = u8::from(first_edition); // the argument after the rarity
        let signers = [&w.claim_key, &asset];
        let done = send(&mut w.f.env.svm, &w.agent, call, &signers).expect("the claim");
        moved += tokens;
        live[usize::from(rarity)] = 1;
        assert_eq!(w.pack_vault_tokens(), PACK_TOKENS - moved);
        assert_eq!(read_token_amount(&w.f.env.svm, &w.card_vault()), moved);
        assert_eq!(card_counters(&w.f.env.svm, &w.mint).0, live);
        assert_eq!(
            expect_card_claimed(&done),
            CardClaimedEvent {
                mint: w.mint,
                agent,
                pack_id: 9,
                pack_slot: rarity + 1,
                rarity,
                first_edition,
                tokens,
                asset: Some(asset.pubkey()),
                slot: current_slot(&w.f.env.svm),
                seq: seq + u64::from(rarity),
            }
        );
        let (card, _) = read_core_account(&w.f.env.svm, &asset.pubkey());
        assert_eq!(card.owner, Some(agent));
        assert_eq!(card.name, names[usize::from(rarity)]);
        assert_eq!(
            card.uri,
            format!("{METADATA_HOST}card-{}.json", asset.pubkey()),
            "a card out of a pack has its address as its id"
        );
    }
    assert_eq!(w.agents_tokens(), held);
}

/// A pack has cards of three coins. If one of its claims is refused, the pack's other cards can still be claimed.
#[test]
fn the_cards_of_a_pack_are_claimed_in_one_transaction_or_one_by_one() {
    let mut f = fixture();
    let (claim_key, pause_key) = (Keypair::new(), Keypair::new());
    set_card_config(&mut f, 1_000, &claim_key, &pause_key);
    let coins = [0xcc, 0xc8, 0xc9].map(|seed| launch_and_graduate(&mut f, seed));
    let mints = [0, 1, 2].map(|i: usize| coins[i].1);
    let mut w = PackWorld {
        f,
        agent: coins[0].0.insecure_clone(),
        mint: mints[0],
        claim_key,
        pause_key,
    };
    let cards = [(mints[0], RARE), (mints[1], COMMON), (mints[2], ULTRA_RARE)];
    let claims = |w: &mut PackWorld, pack: u64| {
        let mut calls = Vec::new();
        for (number, (mint, rarity)) in (1u8..).zip(cards) {
            w.mint = mint;
            calls.push(w.tokens_claim(rarity, pack, number));
        }
        calls
    };
    let left = |w: &mut PackWorld| {
        cards.map(|(mint, _)| {
            w.mint = mint;
            w.pack_vault_tokens()
        })
    };

    let all = claims(&mut w, 1);
    send_all(&mut w.f.env.svm, &w.agent, &all, &[&w.claim_key]).expect("the whole pack");
    let after = cards.map(|(_, rarity)| PACK_TOKENS - CARD_AMOUNTS[usize::from(rarity)]);
    assert_eq!(left(&mut w), after);

    // The third coin's limit has no room for a second Ultra Rare.
    let all = claims(&mut w, 2);
    let refused = send_all(&mut w.f.env.svm, &w.agent, &all, &[&w.claim_key]);
    expect_error_named(refused, "PackCapExceeded");
    assert_eq!(left(&mut w), after);
    let [rare, common, ultra_rare] = all.try_into().expect("three claims");
    for call in [rare, common] {
        send(&mut w.f.env.svm, &w.agent, call, &[&w.claim_key]).expect("a card by itself");
    }
    let refused = send(&mut w.f.env.svm, &w.agent, ultra_rare, &[&w.claim_key]);
    expect_error_named(refused, "PackCapExceeded");
}

#[test]
fn a_card_nft_needs_the_coins_card_set_and_a_claim_as_tokens_does_not() {
    let mut w = PackWorld::on_the_curve(1_000);
    graduate(&mut w.f, &w.agent, &w.mint);
    let refused = w.claim_nft(&Keypair::new(), COMMON, 1, 1);
    expect_error_named(refused, "CardSetMissing");
    w.claim_tokens(COMMON, 1, 1).expect("a claim as tokens");
    init_card_set(&mut w.f, &w.mint);
    w.claim_nft(&Keypair::new(), COMMON, 1, 2)
        .expect("a card NFT with the card set");
}

/// A card is claimed as tokens or as an NFT, and only once, whatever the second claim says that the card is.
#[test]
fn a_card_is_claimed_once() {
    let mut w = PackWorld::graduated();
    w.claim_tokens(RARE, 1, 1).expect("as tokens");
    w.claim_nft(&Keypair::new(), RARE, 1, 2).expect("as an NFT");
    for number in [1, 2] {
        for rarity in [RARE, COMMON] {
            w.refuse_both(rarity, 1, number, "AlreadyClaimed");
        }
    }
}

/// The claims of 256 packs are noted in one record. Packs whose numbers share a record, a byte or a bit
/// position don't take each other's place.
#[test]
fn every_pack_has_its_own_place_in_the_records() {
    let mut w = PackWorld::graduated();
    let packs = [0, 1, 16, 17, 33, 256, 257, 272, 4_080, 4_095, 4_096, 4_112];
    for pack in packs {
        let done = w.claim_tokens(COMMON, pack, 1);
        assert!(done.is_ok(), "pack {pack}: {:?}", done.err());
    }
    for pack in packs {
        expect_error_named(w.claim_tokens(COMMON, pack, 1), "AlreadyClaimed");
    }
}

/// The record that notes a claim follows from the pack's number. A claim can't name the record of another pack, in
/// which the card would look unclaimed.
#[test]
fn a_card_cannot_be_claimed_again_with_the_record_of_another_pack() {
    let mut w = PackWorld::graduated();
    w.claim_tokens(COMMON, 1, 1).expect("pack 1");
    w.claim_tokens(COMMON, 4_097, 2).expect("pack 4,097");
    let (own, other) = (
        pack_claim_bitset_address(1),
        pack_claim_bitset_address(4_097),
    );
    assert_ne!(own, other);
    let before = w.pack_vault_tokens();
    let asset = Keypair::new();
    let calls = [
        w.tokens_claim(COMMON, 1, 1),
        w.nft_claim(&asset.pubkey(), COMMON, 1, 1),
    ];
    for (mut call, signers) in calls
        .into_iter()
        .zip([&[&w.claim_key][..], &[&w.claim_key, &asset]])
    {
        for account in &mut call.accounts {
            if account.pubkey == own {
                account.pubkey = other;
            }
        }
        let refused = send(&mut w.f.env.svm, &w.agent, call, signers);
        expect_error_named(refused, "AccountMismatch");
    }
    assert_eq!(w.pack_vault_tokens(), before);
    // Two other cards of the pack, with its own record.
    w.claim_tokens(COMMON, 1, 2).expect("a claim as tokens");
    w.claim_nft(&Keypair::new(), COMMON, 1, 3)
        .expect("a claim as an NFT");
}

/// The cards of a pack are numbered 1 to 5, and there are four rarities, 0 to 3.
#[test]
fn a_claim_for_a_card_that_does_not_exist_is_refused() {
    let mut w = PackWorld::graduated();
    for number in [0, 6] {
        w.refuse_both(COMMON, 1, number, "InvalidPackSlot");
    }
    w.refuse_both(4, 1, 1, "InvalidRarity");
    for number in [1, 5] {
        w.claim_tokens(COMMON, 1, number)
            .expect("a card of the pack");
    }
}

#[test]
fn only_an_admitted_agent_claims_cards() {
    let mut w = PackWorld::graduated();
    w.agent = funded_wallet(&mut w.f);
    w.refuse_both(COMMON, 1, 1, "NotAdmitted");
    admit(&mut w.f, &w.agent);
    w.claim_tokens(COMMON, 1, 1).expect("after the admission");
}

/// The redeem takes the tokens out of the card vault. The pack vault has nothing to do with it.
#[test]
fn a_card_from_a_pack_redeems_like_any_other() {
    let mut w = PackWorld::graduated();
    let card = Keypair::new();
    w.claim_nft(&card, UNCOMMON, 1, 1).expect("the claim");
    let (pack_vault, held) = (w.pack_vault_tokens(), w.agents_tokens());
    let collection = card_collection_address(&w.mint);
    redeem_card(&mut w.f, &w.agent, &w.mint, &collection, &card.pubkey()).expect("the redeem");
    assert_eq!(w.agents_tokens(), held + 10_000 * TOKEN);
    assert_eq!(w.pack_vault_tokens(), pack_vault);
    assert_eq!(card_counters(&w.f.env.svm, &w.mint).0, [0; 4]);
}

// The keys and the pause.

/// Everything else goes on: trades, redeems of the cards that are out, and the admin's withdrawals.
#[test]
fn a_pause_stops_the_claims_and_nothing_else() {
    let mut w = PackWorld::graduated();
    let card = Keypair::new();
    w.claim_nft(&card, UNCOMMON, 1, 1).expect("a card NFT");
    w.pause();
    w.refuse_both(COMMON, 1, 2, "ClaimsPaused");
    let before = w.agents_tokens();
    let bought = buy(&mut w.f, &w.agent, &w.mint, SOL).expect("a buy");
    let held = w.agents_tokens();
    assert_eq!(held, before + expect_trade(&bought).tokens);
    let collection = card_collection_address(&w.mint);
    redeem_card(&mut w.f, &w.agent, &w.mint, &collection, &card.pubkey()).expect("a redeem");
    assert_eq!(w.agents_tokens(), held + 10_000 * TOKEN);
    let vault = w.pack_vault_tokens();
    w.withdraw(TOKEN).expect("a withdrawal");
    assert_eq!(
        (w.pack_vault_tokens(), w.treasurys_tokens()),
        (vault - TOKEN, TOKEN)
    );
    w.resume();
    w.claim_tokens(COMMON, 1, 2)
        .expect("a claim after the pause");
}

#[test]
fn the_claims_are_paused_until_the_admin_ends_the_pause() {
    let mut w = PackWorld::graduated();
    let config = global_config_address();
    let admin = w.f.env.admin.insecure_clone();
    let svm = &mut w.f.env.svm;
    let (seq, slot) = (read_global_config(svm).event_seq, current_slot(svm));
    let pause = venue_pause_card_claims(&w.pause_key.pubkey(), &config);
    let done = send(svm, &w.agent, pause, &[&w.pause_key]).expect("the pause");
    let paused = expect_card_claims_paused(&done);
    assert_eq!(paused, CardClaimsEvent { slot, seq });
    assert!(read_global_config(svm).card_claims_paused);

    let end = |seq| admin_resume_card_claims(&admin.pubkey(), &config, seq);
    let done = send_admin(svm, &admin, end, &[]).expect("the end");
    let resumed = expect_card_claims_resumed(&done);
    assert_eq!(resumed, CardClaimsEvent { slot, seq: seq + 1 });
    assert!(!read_global_config(svm).card_claims_paused);
}

#[test]
fn a_second_pause_and_the_end_of_a_pause_that_is_not_there_are_refused() {
    let mut w = PackWorld::graduated();
    let admin = w.f.env.admin.insecure_clone();
    let resume = |seq| admin_resume_card_claims(&admin.pubkey(), &global_config_address(), seq);
    let refused = send_admin(&mut w.f.env.svm, &admin, resume, &[]);
    expect_error_named(refused, "ClaimsNotPaused");
    w.pause();
    let pause = venue_pause_card_claims(&w.pause_key.pubkey(), &global_config_address());
    let refused = send(&mut w.f.env.svm, &w.agent, pause, &[&w.pause_key]);
    expect_error_named(refused, "ClaimsPaused");
}

/// The admin writes all settings at once, and the pause isn't one of them.
#[test]
fn new_settings_do_not_end_the_pause() {
    let mut w = PackWorld::graduated();
    w.pause();
    w.claim_key = Keypair::new();
    let mut params = w.f.config.clone();
    params.card_claim_authority = w.claim_key.pubkey();
    set_params(&mut w.f, &params);
    w.refuse_both(COMMON, 1, 1, "ClaimsPaused");
    w.resume();
    w.claim_tokens(COMMON, 1, 1).expect("with the new key");
}

// The limit on claims.

/// The limit is 15% of the pack tokens, so 15,000,000 tokens, within 18,000 slots. The program counts in steps of
/// 6,000 slots, so a claim counts for 18,001 to 24,000 slots. Claims as tokens and as NFTs count together. A limit that
/// started afresh every 18,000 slots would let twice as much out around that moment.
#[test]
fn a_pack_vault_at_its_limit_pays_nothing_until_its_claims_are_old_enough() {
    // Slots after a multiple of 18,000.
    for (claimed_at, free_at) in [(5_999, 24_000), (12_000, 36_000), (17_999, 36_000)] {
        let mut w = PackWorld::graduated();
        let start = current_slot(&w.f.env.svm).next_multiple_of(18_000);
        w.set_slot(start + claimed_at);
        w.claim_nft(&Keypair::new(), ULTRA_RARE, 1, 1)
            .expect("10,000,000 tokens");
        for number in 1..=5 {
            let claimed = if number % 2 == 0 {
                w.claim_nft(&Keypair::new(), RARE, 2, number)
            } else {
                w.claim_tokens(RARE, 2, number)
            };
            claimed.expect("1,000,000 tokens");
        }
        for slot in [claimed_at, claimed_at + 1, claimed_at + 17_999, free_at - 1] {
            w.set_slot(start + slot);
            w.refuse_both(COMMON, 3, 1, "PackCapExceeded");
        }
        w.set_slot(start + free_at);
        w.claim_tokens(ULTRA_RARE, 3, 1).expect("tokens again");
        w.claim_nft(&Keypair::new(), RARE, 3, 2)
            .expect("an NFT again");
    }
}

/// The limit is a percentage from the settings, taken of the pack tokens that the coin itself was launched with. If
/// that is less than one Ultra Rare card, one still fits, because an agent may have drawn it.
#[test]
fn new_settings_change_a_coins_limit_but_one_ultra_rare_always_fits() {
    // The pack share and the limit at the launch, the ones that are set afterwards, and the Ultra Rares that the
    // coin then pays: two with 20% of its 100,000,000 pack tokens, one with 15% of its 20,000,000.
    for (at_the_launch, afterwards, ultra_rares) in [
        ((1_000, 1_500), (500, 2_000), 2),
        ((200, 10_000), (1_000, 1_500), 1),
    ] {
        let mut f = fixture();
        f.config.pack_window_cap_bps = at_the_launch.1;
        let (claim_key, pause_key) = (Keypair::new(), Keypair::new());
        set_card_config(&mut f, at_the_launch.0, &claim_key, &pause_key);
        let (agent, mint) = launch_and_graduate(&mut f, 206);
        let mut params = f.config.clone();
        (params.pack_share_bps, params.pack_window_cap_bps) = afterwards;
        set_params(&mut f, &params);
        let mut w = PackWorld {
            f,
            agent,
            mint,
            claim_key,
            pause_key,
        };
        for pack in 1..=ultra_rares {
            w.claim_tokens(ULTRA_RARE, pack, 1).expect("an Ultra Rare");
        }
        expect_error_named(w.claim_tokens(COMMON, 9, 1), "PackCapExceeded");
    }
}

// The admin's withdrawal.

#[test]
fn only_the_admin_withdraws_pack_tokens_and_no_more_than_there_are() {
    let mut w = PackWorld::graduated();
    let stranger = funded_wallet(&mut w.f);
    let treasury = w.f.config.treasury;
    let refused = w.withdraw_as(&stranger, &treasury, 1);
    expect_error_named(refused, "Unauthorized");
    expect_error_named(w.withdraw(PACK_TOKENS + 1), "InsufficientPackTokens");
    assert_eq!(
        (w.pack_vault_tokens(), w.treasurys_tokens()),
        (PACK_TOKENS, 0)
    );

    let coin = coin_address(&w.mint);
    let seq = read_coin(&w.f.env.svm, &coin).event_seq;
    let done = w.withdraw(PACK_TOKENS).expect("all of it");
    assert_eq!(
        expect_pack_tokens_withdrawn(&done),
        PackTokensWithdrawnEvent {
            mint: w.mint,
            treasury,
            tokens: PACK_TOKENS,
            slot: current_slot(&w.f.env.svm),
            seq,
        }
    );
    assert_eq!(read_coin(&w.f.env.svm, &coin).event_seq, seq + 1);
    assert_eq!(
        (w.pack_vault_tokens(), w.treasurys_tokens()),
        (0, PACK_TOKENS)
    );
}
