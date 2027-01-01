//! Card NFTs with the real Metaplex Core program: a coin's card set, the lock that turns tokens into a
//! card, and the redeem that burns the card for its tokens.

use crate::core_ix::{
    add_plugin_v1, burn_v1, read_core_account, set_frozen, transfer_v1, UpdateAuthority,
    AUTHORITY_ADDRESS, CREATE_FEE, FREEZE_DELEGATE_PLUGIN, INVALID_AUTHORITY,
    MISSING_EXTERNAL_PLUGIN_ADAPTER_ACCOUNT, PERMANENT_BURN_DELEGATE_PLUGIN, ROYALTIES_PLUGIN,
};
use crate::events::{
    expect_card_nft_locked, expect_card_nft_redeemed, expect_card_set_initialized,
    CardNftLockedEvent, CardNftRedeemedEvent, CardSetInitializedEvent,
};
use crate::harness::{
    current_slot, expect_custom_error, expect_error_named, global_config_address, mpl_core_id,
    program_id, send,
};
use crate::ix::{agent_lock_card_nft, public_init_card_set, public_redeem_card_nft, CARD_AMOUNTS};
use crate::launch_tests::launch_args;
use crate::market::{buy, launch_and_graduate};
use crate::setup::{
    admit, associated_token_address, card_collection_address, card_oracle_address, clanker_address,
    coin_address, fixture, funded_wallet, inject_coin_at, lamports_of, new_coin,
    patch_account_data, read_token_amount, set_account_bytes, token_2022_program_id,
    token_account_bytes, Fixture, METADATA_HOST,
};
use litesvm::types::{TransactionMetadata, TransactionResult};
use litesvm::LiteSVM;
use oc_math::SOL;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

/// What Core reads in a coin's oracle: the version, then the answers for creating, transferring, burning and
/// changing a card. 1 refuses and 2 leaves it to Core's other rules.
pub(crate) const BURNS_REFUSED: [u8; 5] = [1, 2, 2, 1, 2];

/// The coin's card set, which counts the cards.
pub fn card_set_address(mint: &Address) -> Address {
    Address::find_program_address(&[b"card_set", mint.as_ref()], &program_id()).0
}

/// The update authority of every card collection. Only the program can sign for it.
pub fn card_authority_address() -> Address {
    Address::find_program_address(&[b"card_authority"], &program_id()).0
}

/// The token account that holds the tokens behind the cards.
pub(crate) fn card_vault_address(card_set: &Address, mint: &Address) -> Address {
    associated_token_address(card_set, mint)
}

/// An id for a card. The program takes any id as it is, so the way it is made here is only an example.
pub fn card_id_for(mint: &Address, rarity: u8, card_mint_signature: &[u8; 64]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(b"onlyclankers/card\0");
    hasher.update(mint.as_ref());
    hasher.update([rarity]);
    hasher.update(card_mint_signature);
    hasher.finalize().into()
}

/// A stand-in for the signature of a request, so that two cards of one coin and rarity get different ids.
pub fn card_mint_signature(seed: u32) -> [u8; 64] {
    let mut signature = [0u8; 64];
    signature[..4].copy_from_slice(&seed.to_le_bytes());
    signature
}

/// A graduated coin without a card set, and `balance` of its tokens for the agent. The agent is admitted first if
/// it isn't yet.
fn coin_with_a_holder(f: &mut Fixture, creator: u8, agent: &Keypair, balance: u64) -> Address {
    let (_, mint) = launch_and_graduate(f, creator);
    let wallet = agent.pubkey();
    if f.env.svm.get_account(&clanker_address(&wallet)).is_none() {
        admit(f, agent);
    }
    // A real buy opens the agent's token account. Its amount, at byte 64, is then set to the number that the
    // caller asks for.
    buy(f, agent, &mint, SOL).expect("the buy");
    patch_account_data(
        &mut f.env.svm,
        &associated_token_address(&wallet, &mint),
        64,
        &balance.to_le_bytes(),
    );
    mint
}

/// A graduated coin of the agent with the seed `creator`, with its card set, and an admitted `agent` that holds `balance` of
/// its tokens and can lock cards. Returns the mint and the collection.
pub(crate) fn card_world(
    f: &mut Fixture,
    creator: u8,
    agent: &Keypair,
    balance: u64,
) -> (Address, Address) {
    let mint = coin_with_a_holder(f, creator, agent, balance);
    init_card_set(f, &mint);
    (mint, card_collection_address(&mint))
}

/// The coin's `public_init_card_set`, with every account in its place.
pub(crate) fn init_card_set_call(payer: &Address, mint: &Address) -> Instruction {
    let card_set = card_set_address(mint);
    public_init_card_set(
        payer,
        &coin_address(mint),
        mint,
        &card_set,
        &card_vault_address(&card_set, mint),
        &card_collection_address(mint),
        &card_authority_address(),
        &card_oracle_address(mint),
    )
}

pub(crate) fn init_card_set(f: &mut Fixture, mint: &Address) -> TransactionMetadata {
    let call = init_card_set_call(&f.env.payer.pubkey(), mint);
    send(&mut f.env.svm, &f.env.payer, call, &[]).expect("the card set")
}

/// The holder's `public_redeem_card_nft`, with every account in its place.
pub(crate) fn redeem_call(
    holder: &Address,
    mint: &Address,
    collection: &Address,
    asset: &Address,
) -> Instruction {
    let card_set = card_set_address(mint);
    public_redeem_card_nft(
        holder,
        mint,
        &card_set,
        &card_vault_address(&card_set, mint),
        &associated_token_address(holder, mint),
        asset,
        collection,
        &card_oracle_address(mint),
        &mpl_core_id(),
    )
}

pub(crate) fn redeem_card(
    f: &mut Fixture,
    holder: &Keypair,
    mint: &Address,
    collection: &Address,
    asset: &Address,
) -> TransactionResult {
    let call = redeem_call(&holder.pubkey(), mint, collection, asset);
    send(&mut f.env.svm, holder, call, &[])
}

/// Sends `agent_lock_card_nft`, which turns tokens of the agent into the card `asset`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn lock_card_result(
    f: &mut Fixture,
    agent: &Keypair,
    clanker: &Address,
    mint: &Address,
    collection: &Address,
    asset: &Keypair,
    rarity: u8,
    first_edition: bool,
    card_id: &[u8; 32],
) -> TransactionResult {
    let card_set = card_set_address(mint);
    let call = agent_lock_card_nft(
        &agent.pubkey(),
        &f.card_lock_key.pubkey(),
        &global_config_address(),
        clanker,
        &coin_address(mint),
        mint,
        &card_set,
        &card_vault_address(&card_set, mint),
        &associated_token_address(&agent.pubkey(), mint),
        &asset.pubkey(),
        collection,
        &card_authority_address(),
        &mpl_core_id(),
        rarity,
        first_edition,
        card_id,
    );
    send(&mut f.env.svm, agent, call, &[&f.card_lock_key, asset])
}

/// The numbers of the coin's card set: the live cards of each rarity, and the number of the next event.
pub(crate) fn card_counters(svm: &LiteSVM, mint: &Address) -> ([u32; 4], u64) {
    use crate::setup::card_set_offsets as offsets;
    let data = svm
        .get_account(&card_set_address(mint))
        .expect("the card set")
        .data;
    let u32_at = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes"));
    let u64_at = |at: usize| u64::from_le_bytes(data[at..at + 8].try_into().expect("8 bytes"));
    let live = std::array::from_fn(|rarity| u32_at(offsets::LIVE + 4 * rarity));
    (live, u64_at(offsets::EVENT_SEQ))
}

/// A graduated coin with a card set, and an agent that turns its tokens into cards.
pub(crate) struct CardWorld {
    pub(crate) f: Fixture,
    pub(crate) agent: Keypair,
    pub(crate) mint: Address,
    pub(crate) collection: Address,
    /// Cards made so far. Each gets an id of its own.
    cards: u32,
}

impl CardWorld {
    /// The agent holds `tokens` of the coin.
    pub(crate) fn new(tokens: u64) -> CardWorld {
        let mut f = fixture();
        let agent = funded_wallet(&mut f);
        let (mint, collection) = card_world(&mut f, 202, &agent, tokens);
        CardWorld {
            f,
            agent,
            mint,
            collection,
            cards: 0,
        }
    }

    pub(crate) fn lock_as(
        &mut self,
        asset: &Keypair,
        rarity: u8,
        first_edition: bool,
        card_id: &[u8; 32],
    ) -> TransactionResult {
        lock_card_result(
            &mut self.f,
            &self.agent,
            &clanker_address(&self.agent.pubkey()),
            &self.mint,
            &self.collection,
            asset,
            rarity,
            first_edition,
            card_id,
        )
    }

    /// Turns tokens of the agent into a card and returns the card's address.
    pub(crate) fn lock(&mut self, rarity: u8) -> Address {
        self.cards += 1;
        let card_id = card_id_for(&self.mint, rarity, &card_mint_signature(self.cards));
        let asset = Keypair::new();
        self.lock_as(&asset, rarity, false, &card_id)
            .expect("the lock");
        asset.pubkey()
    }

    /// The agent redeems the card.
    pub(crate) fn redeem(&mut self, card: &Address) -> TransactionResult {
        redeem_card(&mut self.f, &self.agent, &self.mint, &self.collection, card)
    }

    pub(crate) fn redeem_by(&mut self, holder: &Keypair, card: &Address) -> TransactionResult {
        redeem_card(&mut self.f, holder, &self.mint, &self.collection, card)
    }

    /// The agent gives the card away with Core's own transfer, as a wallet does.
    fn give(&mut self, card: &Address, to: &Address) {
        let from = self.agent.pubkey();
        let transfer = transfer_v1(card, &self.collection, &from, &from, to, &[]);
        send(&mut self.f.env.svm, &self.agent, transfer, &[]).expect("the transfer");
    }

    pub(crate) fn vault_tokens(&self) -> u64 {
        let vault = card_vault_address(&card_set_address(&self.mint), &self.mint);
        read_token_amount(&self.f.env.svm, &vault)
    }

    pub(crate) fn tokens_of(&self, wallet: &Address) -> u64 {
        let account = associated_token_address(wallet, &self.mint);
        read_token_amount(&self.f.env.svm, &account)
    }

    pub(crate) fn counters(&self) -> ([u32; 4], u64) {
        card_counters(&self.f.env.svm, &self.mint)
    }

    pub(crate) fn oracle_data(&self) -> Vec<u8> {
        let oracle = card_oracle_address(&self.mint);
        self.f
            .env
            .svm
            .get_account(&oracle)
            .expect("the oracle")
            .data
    }

    fn lamports(&self, address: &Address) -> u64 {
        lamports_of(&self.f.env.svm, address)
    }
}

// The card set.

/// What a wallet and a marketplace see: a collection with the coin's name and link, royalties of 0%, nobody who can
/// burn a holder's card, and an oracle that refuses burns.
#[test]
fn a_new_card_set_has_a_record_a_vault_a_collection_and_an_oracle() {
    let mut f = fixture();
    let (_, mint) = launch_and_graduate(&mut f, 202);
    let collection = card_collection_address(&mint);
    let made = init_card_set(&mut f, &mint);
    let svm = &f.env.svm;
    assert_eq!(
        expect_card_set_initialized(&made),
        CardSetInitializedEvent {
            mint,
            collection,
            slot: current_slot(svm),
            seq: 0,
        }
    );

    use crate::setup::card_set_offsets as offsets;
    let card_set = card_set_address(&mint);
    let record = svm.get_account(&card_set).expect("the card set").data;
    assert_eq!(
        &record[offsets::MINT..offsets::MINT + 32],
        mint.as_ref(),
        "the record names the mint"
    );
    assert_eq!(
        &record[offsets::COLLECTION..offsets::COLLECTION + 32],
        collection.as_ref(),
        "the record names the collection"
    );
    assert_eq!(card_counters(svm, &mint), ([0; 4], 1), "no card yet");

    let vault = svm
        .get_account(&card_vault_address(&card_set, &mint))
        .expect("the vault");
    assert_eq!(vault.owner, token_2022_program_id());
    assert_eq!(
        (&vault.data[..32], &vault.data[32..64]),
        (mint.as_ref(), card_set.as_ref()),
        "it holds the coin for the card set"
    );
    assert_eq!(
        crate::setup::decode_token_amount(&vault.data),
        0,
        "the vault is empty"
    );

    let (start, bytes) = read_core_account(svm, &collection);
    let authority = card_authority_address();
    let ticker = launch_args(0, 0).ticker;
    assert_eq!(
        start.update_authority,
        UpdateAuthority::Address(authority),
        "only the program can change the collection"
    );
    // Two coins may have the same ticker, so the name starts with the mint.
    assert_eq!(start.name, format!("{mint} ${ticker} cards"));
    assert_eq!(start.uri, format!("{METADATA_HOST}cards-{mint}.json"));
    let holds = |part: &[u8]| bytes.windows(part.len()).filter(|w| *w == part).count();
    let royalties = [
        &[ROYALTIES_PLUGIN, 0, 0, 1, 0, 0, 0], // 0%, for one address
        authority.as_ref(),
        &[100], // which gets all of it
    ]
    .concat();
    assert_eq!(holds(&royalties), 1, "royalties of 0%");
    let burn_delegate = [
        &[PERMANENT_BURN_DELEGATE_PLUGIN, AUTHORITY_ADDRESS],
        authority.as_ref(),
    ]
    .concat();
    assert_eq!(holds(&burn_delegate), 0, "nobody can burn a holder's card");
    let oracle = card_oracle_address(&mint);
    assert_eq!(holds(oracle.as_ref()), 1, "Core asks the coin's oracle");

    let oracle = svm.get_account(&oracle).expect("the oracle");
    assert_eq!(oracle.owner, program_id());
    assert_eq!(oracle.data, BURNS_REFUSED);
    assert_eq!(
        oracle.lamports,
        svm.minimum_balance_for_rent_exemption(5),
        "its rent and nothing more"
    );
}

/// Cards are for graduated coins: before, a coin gets no card set, and its tokens don't turn into a card.
#[test]
fn a_coin_on_its_curve_gets_no_card_set_and_no_card() {
    let mut f = fixture();
    let agent = funded_wallet(&mut f);
    admit(&mut f, &agent);
    let mint = inject_coin_at(
        &mut f.env.svm,
        &Address::new_unique(),
        f.config.virtual_sol_0,
        &new_coin(f.config.virtual_sol_0),
    );
    set_account_bytes(
        &mut f.env.svm,
        associated_token_address(&agent.pubkey(), &mint),
        token_account_bytes(&mint, &agent.pubkey(), CARD_AMOUNTS[0]),
        token_2022_program_id(),
    );

    let init = init_card_set_call(&f.env.payer.pubkey(), &mint);
    let refused = send(&mut f.env.svm, &f.env.payer, init, &[]);
    expect_error_named(refused, "NotGraduated");
    let refused = lock_card_result(
        &mut f,
        &agent,
        &clanker_address(&agent.pubkey()),
        &mint,
        &card_collection_address(&mint),
        &Keypair::new(),
        0,
        false,
        &[7; 32],
    );
    expect_error_named(refused, "NotGraduated");
}

#[test]
fn a_card_needs_the_coins_card_set_first() {
    let mut f = fixture();
    let agent = funded_wallet(&mut f);
    let mint = coin_with_a_holder(&mut f, 202, &agent, CARD_AMOUNTS[0]);
    let lock = |f: &mut Fixture| {
        lock_card_result(
            f,
            &agent,
            &clanker_address(&agent.pubkey()),
            &mint,
            &card_collection_address(&mint),
            &Keypair::new(),
            0,
            false,
            &[7; 32],
        )
    };
    expect_error_named(lock(&mut f), "CardSetMissing");
    init_card_set(&mut f, &mint);
    lock(&mut f).expect("the same lock with the card set");
}

/// Anyone can open the vault's token account beforehand, because its address is known.
#[test]
fn a_vault_that_somebody_opened_before_does_not_stop_the_card_set() {
    let mut f = fixture();
    let agent = funded_wallet(&mut f);
    let mint = coin_with_a_holder(&mut f, 202, &agent, CARD_AMOUNTS[0]);
    let card_set = card_set_address(&mint);
    crate::hook_setup::create_wallet_token_account(&mut f.env.svm, &f.env.payer, &card_set, &mint);
    init_card_set(&mut f, &mint);
    lock_card_result(
        &mut f,
        &agent,
        &clanker_address(&agent.pubkey()),
        &mint,
        &card_collection_address(&mint),
        &Keypair::new(),
        0,
        false,
        &[7; 32],
    )
    .expect("a lock into that vault");
    let vault = card_vault_address(&card_set, &mint);
    assert_eq!(read_token_amount(&f.env.svm, &vault), CARD_AMOUNTS[0]);
}

/// A second set would forget the cards that are already out.
#[test]
fn a_coin_gets_only_one_card_set() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    w.lock(0);
    let before = w.counters();
    let again = init_card_set_call(&w.f.env.payer.pubkey(), &w.mint);
    let refused = send(&mut w.f.env.svm, &w.f.env.payer, again, &[]);
    expect_error_named(refused, "CardSetExists");
    assert_eq!(w.counters(), before);
}

#[test]
fn anyone_can_create_a_card_set_and_pays_all_of_its_rent() {
    let mut f = fixture();
    let (_, mint) = launch_and_graduate(&mut f, 203);
    let stranger = funded_wallet(&mut f);
    let card_set = card_set_address(&mint);
    let before = lamports_of(&f.env.svm, &stranger.pubkey());

    let call = init_card_set_call(&stranger.pubkey(), &mint);
    send(&mut f.env.svm, &stranger, call, &[]).expect("a stranger's card set");

    let rents = [
        card_set,
        card_vault_address(&card_set, &mint),
        card_collection_address(&mint),
        card_oracle_address(&mint),
    ]
    .map(|address| lamports_of(&f.env.svm, &address));
    assert!(rents.iter().all(|rent| *rent > 0), "all four exist");
    assert_eq!(
        before - lamports_of(&f.env.svm, &stranger.pubkey()),
        rents.iter().sum::<u64>(),
        "the stranger paid for all four"
    );
}

// Turning tokens into a card.

#[test]
fn a_lock_moves_exactly_the_tokens_of_its_rarity_into_the_vault() {
    let start = 20_000_000_000_000u64;
    let mut w = CardWorld::new(start);
    let agent = w.agent.pubkey();
    let (mut live, mut locked) = ([0u32; 4], 0u64);
    for rarity in 0u8..4 {
        let tokens = CARD_AMOUNTS[usize::from(rarity)];
        let first_edition = rarity % 2 == 1;
        let card_id = [rarity + 1; 32];
        let asset = Keypair::new();
        let done = w
            .lock_as(&asset, rarity, first_edition, &card_id)
            .expect("the lock");
        live[usize::from(rarity)] = 1;
        locked += tokens;
        let seq = u64::from(rarity) + 1; // the card set's own event was number 0
        assert_eq!(
            expect_card_nft_locked(&done),
            CardNftLockedEvent {
                mint: w.mint,
                agent,
                card_id,
                asset: asset.pubkey(),
                rarity,
                first_edition,
                tokens,
                slot: current_slot(&w.f.env.svm),
                seq,
            }
        );
        assert_eq!(w.tokens_of(&agent), start - locked, "rarity {rarity}");
        assert_eq!(w.vault_tokens(), locked, "rarity {rarity}");
        assert_eq!(w.counters(), (live, seq + 1), "rarity {rarity}");
    }
    assert_eq!(locked, 11_011_000_000_000, "the four amounts together");
}

/// Everything else in these locks is right, as the last one shows.
#[test]
fn a_lock_needs_an_admitted_agent_a_rarity_and_the_tokens() {
    // One base unit less than an Uncommon card takes.
    let mut w = CardWorld::new(CARD_AMOUNTS[1] - 1);
    let agent = w.agent.pubkey();
    let id = [7; 32];
    let refused = |w: &mut CardWorld, rarity: u8, error: &str| {
        let result = w.lock_as(&Keypair::new(), rarity, false, &id);
        assert!(result.is_err(), "locked in spite of {error}");
        expect_error_named(result, error);
    };

    let clanker = clanker_address(&agent);
    let record = w.f.env.svm.get_account(&clanker).expect("the record");
    let nothing = solana_account::Account::default();
    w.f.env
        .svm
        .set_account(clanker, nothing)
        .expect("no record");
    refused(&mut w, 0, "NotAdmitted");
    w.f.env
        .svm
        .set_account(clanker, record)
        .expect("the record");

    refused(&mut w, 4, "InvalidRarity");
    refused(&mut w, 1, "InsufficientTokens");

    assert_eq!((w.vault_tokens(), w.counters()), (0, ([0; 4], 1)));
    w.lock_as(&Keypair::new(), 0, false, &id).expect("the lock");
}

/// The program keeps no list of the ids. That one card becomes one NFT is up to the venue, which signs each lock.
#[test]
fn the_same_card_id_can_be_locked_twice() {
    let mut w = CardWorld::new(2 * CARD_AMOUNTS[1]);
    for cards in 1..=2 {
        w.lock_as(&Keypair::new(), 1, false, &[7; 32])
            .expect("the lock");
        assert_eq!(w.counters().0, [0, cards, 0, 0]);
    }
}

// Redeeming a card.

/// Core leaves one byte of a burned card behind, with that byte's rent and the fee that Core took for the card. All
/// other lamports of the card go to the holder.
#[test]
fn a_redeem_returns_the_tokens_and_the_rent() {
    let start = 1_000_000_000_000u64;
    let mut w = CardWorld::new(start);
    let holder = w.agent.pubkey();
    let card = w.lock(0);
    assert_eq!(w.tokens_of(&holder), start - CARD_AMOUNTS[0]);
    let (card_before, holder_before) = (w.lamports(&card), w.lamports(&holder));

    let done = w.redeem(&card).expect("the redeem");
    assert_eq!(
        expect_card_nft_redeemed(&done),
        CardNftRedeemedEvent {
            mint: w.mint,
            holder,
            asset: card,
            rarity: 0,
            tokens: CARD_AMOUNTS[0],
            slot: current_slot(&w.f.env.svm),
            seq: 2,
        }
    );
    assert_eq!(w.tokens_of(&holder), start);
    assert_eq!(w.vault_tokens(), 0);
    assert_eq!(w.counters(), ([0; 4], 3));

    let left = w.f.env.svm.get_account(&card).expect("what is left");
    let rent = w.f.env.svm.minimum_balance_for_rent_exemption(1);
    assert_eq!((left.data, left.lamports), (vec![0], rent + CREATE_FEE));
    assert_eq!(
        w.lamports(&holder),
        holder_before + card_before - left.lamports
    );
}

/// The new holder has no record and no token account. The redeem opens the account, and the holder pays its rent.
#[test]
fn whoever_holds_the_card_redeems_it_and_nobody_else() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let card = w.lock(0);
    let holder = funded_wallet(&mut w.f);
    w.give(&card, &holder.pubkey());
    expect_error_named(w.redeem(&card), "NotCardHolder");

    let token_account = associated_token_address(&holder.pubkey(), &w.mint);
    assert!(w.f.env.svm.get_account(&token_account).is_none());
    let (card_before, holder_before) = (w.lamports(&card), w.lamports(&holder.pubkey()));
    w.redeem_by(&holder, &card).expect("the new holder redeems");
    assert_eq!(w.tokens_of(&holder.pubkey()), CARD_AMOUNTS[0]);
    assert_eq!(
        w.lamports(&holder.pubkey()),
        holder_before + card_before - w.lamports(&card) - w.lamports(&token_account),
        "the card's rent came in and the token account's went out"
    );
}

/// The rent of the card comes back before the holder pays for its token account. So the least SOL that a wallet can
/// hold is enough.
#[test]
fn a_holder_that_could_not_pay_for_a_token_account_redeems() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let (card, holder) = (w.lock(0), Keypair::new());
    w.give(&card, &holder.pubkey());
    let least = w.f.env.svm.minimum_balance_for_rent_exemption(0);
    w.f.env.svm.airdrop(&holder.pubkey(), least).expect("SOL");
    let redeem = redeem_call(&holder.pubkey(), &w.mint, &w.collection, &card);
    let env = &mut w.f.env;
    send(&mut env.svm, &env.payer, redeem, &[&holder]).expect("the redeem");
    assert_eq!(w.tokens_of(&holder.pubkey()), CARD_AMOUNTS[0]);
}

/// A burn without the redeem would lose the holder the tokens behind the card. Core refuses it, whether the call
/// names the coin's oracle or leaves it out.
#[test]
fn a_holder_cannot_burn_a_card_and_lose_its_tokens() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let holder = w.agent.pubkey();
    let card = w.lock(0);
    let before = w.f.env.svm.get_account(&card);
    let oracle = [card_oracle_address(&w.mint)];
    for (extra, error) in [
        (&oracle[..], INVALID_AUTHORITY),
        (&[][..], MISSING_EXTERNAL_PLUGIN_ADAPTER_ACCOUNT),
    ] {
        let burn = burn_v1(&card, &w.collection, &holder, extra);
        let refused = send(&mut w.f.env.svm, &w.agent, burn, &[]);
        expect_custom_error(refused, error);
        assert_eq!(w.f.env.svm.get_account(&card), before);
    }
    w.redeem(&card).expect("the redeem");
    assert_eq!(w.tokens_of(&holder), CARD_AMOUNTS[0]);
}

/// An owner can freeze a card with Core's own plugin. Core then refuses the redeem's burn, and with it the whole
/// redeem, until the owner unfreezes the card.
#[test]
fn a_frozen_card_redeems_only_after_it_is_unfrozen() {
    let mut w = CardWorld::new(CARD_AMOUNTS[0]);
    let holder = w.agent.pubkey();
    let card = w.lock(0);
    let frozen = [1];
    let freeze = add_plugin_v1(
        &card,
        &w.collection,
        &holder,
        FREEZE_DELEGATE_PLUGIN,
        &frozen,
        None,
    );
    send(&mut w.f.env.svm, &w.agent, freeze, &[]).expect("the owner freezes the card");

    expect_custom_error(w.redeem(&card), INVALID_AUTHORITY);
    assert_eq!(w.oracle_data(), BURNS_REFUSED);
    assert_eq!(w.vault_tokens(), CARD_AMOUNTS[0]);

    let lift = set_frozen(&card, &w.collection, &holder, false);
    send(&mut w.f.env.svm, &w.agent, lift, &[]).expect("the owner unfreezes it");
    w.redeem(&card).expect("the redeem");
    assert_eq!(w.oracle_data(), BURNS_REFUSED, "refused again");
    assert_eq!(w.tokens_of(&holder), CARD_AMOUNTS[0]);
}
