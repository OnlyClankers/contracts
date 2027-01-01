//! Random games. A game starts on a new chain with four agents, three wallets that aren't agents, and one coin. In each
//! step somebody sends a transaction, and a model says first what has to happen: it lands and changes the model's books, or
//! it fails for one of the reasons that the model gives and changes nothing. After every step the chain is compared with
//! the books: the settings, the SOL and the tokens of every account, and the records of agents, coins, crews, liquidity and
//! cards.
//!
//! The model takes its amounts from `oc_math`, which the program uses too. So the games find a program that uses the math
//! wrongly, but no mistake in the math itself. For that, `replay_tests` compares the program with the numbers of a separate
//! implementation.
//!
//! `fuzz_moves` has the moves. Together they send every instruction except the ones that create the settings and hand over
//! the admin's role. The accounts and the signatures are always the right ones: `account_copy_tests`,
//! `substitution_tests` and `signer_tests` send wrong ones. Other tests also have what the games never reach: cards that
//! are frozen or have a delegate, approvals to spend tokens, a rise of Solana's rent, and arguments that no app would send.
//!
//! A game is made of nothing but its number, so a failed game fails again in the same step.

use crate::card_tests::card_counters;
use crate::fuzz_moves::{Move, LAUNCH, MOVES};
use crate::harness::{advance_slots, current_slot, failure_name, send_admin, send_all};
use crate::hook_setup::deploy_cpi_helper;
use crate::ix::{admin_set_global_config, ParamsArgs, CARD_AMOUNTS};
use crate::launch_vectors::key;
use crate::setup::{
    admit, associated_token_address, clanker_address, fixture, lamports_of,
    liquidity_position_address, read_clanker, read_coin, read_crew, read_global_config,
    read_position, read_token_amount, Fixture, CLANKER_LEN, COIN_LEN, COIN_TOKEN_ACCOUNT_LEN,
    TRIAL_CLEARED_COOLDOWN_SLOTS,
};
use oc_math::{CoinState, LOCKED_SHARES, PACK_WINDOW_BUCKETS, SOL, TOTAL_SUPPLY};
use solana_address::Address;
use solana_keypair::{Keypair, Signer};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

const GAMES: u64 = 10_000;
const STEPS: u64 = 70;

/// The first four are agents from the start. The others can join.
pub(crate) const WALLETS: usize = 7;

/// Error 1 of the System program, too little SOL, and of Token-2022, too few tokens.
pub(crate) const TOO_LITTLE: &str = "code 1";
/// Error 0 of the System program: the account exists already.
pub(crate) const EXISTS_ALREADY: &str = "code 0";
/// Solana refuses a transaction that leaves an account with some SOL but less than its rent.
const BELOW_RENT: &str = "InsufficientFundsForRent";

/// The generator splitmix64.
pub(crate) struct Mix {
    state: u64,
}

impl Mix {
    pub(crate) fn new(seed: u64) -> Mix {
        Mix { state: seed }
    }

    pub(crate) fn next(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    pub(crate) fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }

    pub(crate) fn one_in(&mut self, n: u64) -> bool {
        self.below(n) == 0
    }

    pub(crate) fn pick<T>(&mut self, mut from: Vec<T>) -> Option<T> {
        let count = from.len() as u64;
        (count > 0).then(|| from.swap_remove(self.below(count) as usize))
    }

    /// Bytes for a new address, a new key or the id of a card.
    pub(crate) fn bytes(&mut self) -> [u8; 32] {
        std::array::from_fn(|_| self.next() as u8)
    }
}

/// What the chain has to hold, and why the transaction that is being written has to fail. If several reasons apply, any
/// of them is right.
#[derive(Clone)]
pub(crate) struct Books {
    pub(crate) refusals: Vec<&'static str>,
    pub(crate) params: ParamsArgs,
    pub(crate) settings_seq: u64,
    pub(crate) paused: bool,
    /// By wallet.
    pub(crate) agents: [Option<Agent>; WALLETS],
    pub(crate) coins: Vec<Coin>,
    /// The cards claimed out of packs: the pack and the card's number in it.
    pub(crate) claimed: BTreeSet<(u64, u8)>,
    /// The SOL of every account that has come up.
    pub(crate) lamports: BTreeMap<Address, u64>,
    /// Every token account, with its coin's mint and its tokens.
    pub(crate) tokens: BTreeMap<Address, (Address, u64)>,
    /// Accounts that Metaplex Core makes in the transaction, who pays for them, and Core's fee. How large they are is
    /// Core's business, so their cost is read from the chain afterwards.
    pub(crate) made_by_core: Vec<(Address, Address, u64)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Agent {
    pub(crate) banned: bool,
    pub(crate) on_trial: bool,
    pub(crate) launches: u32,
    pub(crate) event_seq: u64,
    pub(crate) trial_seq: u64,
    pub(crate) immune_until: u64,
}

#[derive(Clone)]
pub(crate) struct Coin {
    pub(crate) mint: Address,
    /// The coin's record, which also holds its SOL.
    pub(crate) record: Address,
    pub(crate) token_account: Address,
    pub(crate) pack_vault: Address,
    /// The creator's place in the wallets.
    pub(crate) creator: usize,
    pub(crate) state: CoinState,
    pub(crate) launch_slot: u64,
    pub(crate) graduation_slot: u64,
    pub(crate) crew: Option<Crew>,
    /// By wallet, the shares and the slot of the last add.
    pub(crate) positions: BTreeMap<usize, (u64, u64)>,
    /// What was claimed out of packs lately, as the coin's record counts it.
    pub(crate) window: (u64, [u32; PACK_WINDOW_BUCKETS]),
    pub(crate) cards: Option<Cards>,
}

#[derive(Clone)]
pub(crate) struct Crew {
    pub(crate) members: Vec<(Address, u16)>,
    pub(crate) paid: Vec<u64>,
}

#[derive(Clone)]
pub(crate) struct Cards {
    pub(crate) vault: Address,
    pub(crate) event_seq: u64,
    /// The place of each card's holder in the wallets, and the rarity.
    pub(crate) held: BTreeMap<Address, (usize, usize)>,
}

pub(crate) struct Game {
    pub(crate) f: Fixture,
    pub(crate) wallets: Vec<Keypair>,
    pub(crate) claim_key: Keypair,
    pub(crate) pause_key: Keypair,
    pub(crate) mix: Mix,
    pub(crate) books: Books,
    number: u64,
    step: u64,
    /// The moves of the step's transaction.
    moves: Vec<&'static str>,
    /// How often each move landed and was refused.
    counts: BTreeMap<&'static str, [u64; 2]>,
}

impl Game {
    fn new(number: u64) -> Game {
        let mut mix = Mix::new(number);
        let mut f = fixture();
        let mut wallets: Vec<Keypair> = (212..216).map(key).collect();
        wallets.extend((4..WALLETS).map(|_| Keypair::new_from_array(mix.bytes())));
        let [claim_key, pause_key] = [(); 2].map(|_| Keypair::new());
        f.config.card_claim_authority = claim_key.pubkey();
        f.config.card_pause_authority = pause_key.pubkey();
        f.config.treasury = Address::new_from_array(mix.bytes());
        f.config.pack_share_bps = if mix.one_in(4) { 0 } else { 1_000 };
        let (params, admin) = (f.config.clone(), &f.env.admin);
        let set = |seq| admin_set_global_config(&params, &admin.pubkey(), seq);
        send_admin(&mut f.env.svm, admin, set, &[]).expect("the settings");
        deploy_cpi_helper(&mut f.env.svm);

        let mut game = Game {
            books: Books {
                refusals: vec![],
                settings_seq: read_global_config(&f.env.svm).settings_seq,
                params,
                paused: false,
                agents: [None; WALLETS],
                coins: vec![],
                claimed: BTreeSet::new(),
                lamports: BTreeMap::new(),
                tokens: BTreeMap::new(),
                made_by_core: vec![],
            },
            f,
            wallets,
            claim_key,
            pause_key,
            mix,
            number,
            step: 0,
            moves: vec![],
            counts: BTreeMap::new(),
        };
        for i in 0..WALLETS {
            let wallet = game.wallets[i].insecure_clone();
            let sol = if i < 4 { 20 * SOL } else { 5 * SOL };
            let airdrop = game.f.env.svm.airdrop(&wallet.pubkey(), sol);
            airdrop.expect("SOL");
            game.books.lamports.insert(wallet.pubkey(), sol);
            if i < 4 {
                admit(&mut game.f, &wallet);
                game.open(
                    wallet.pubkey(),
                    clanker_address(&wallet.pubkey()),
                    CLANKER_LEN,
                );
                game.books.agents[i] = Some(Agent::admitted());
            }
        }
        while game.books.coins.is_empty() {
            game.play(&[LAUNCH]);
        }
        game
    }

    /// One transaction, and some time afterwards.
    fn step(&mut self) {
        self.play(&MOVES);
        self.check();
        // Most waits are short against the launch window, and against the time that liquidity has to stay. Some are long
        // enough for card claims to stop counting, and a few for the protection of a cleared agent to end.
        let longest = match self.mix.below(20) {
            0 => 2 * TRIAL_CLEARED_COOLDOWN_SLOTS,
            1 | 2 => 30_000,
            _ => 100,
        };
        let slots = self.mix.below(longest);
        advance_slots(&mut self.f.env.svm, slots);
        self.step += 1;
    }

    /// Sends a transaction of some of these moves. One in four has up to three instructions, all of which have to land.
    fn play(&mut self, moves: &[(&'static str, usize, Move)]) {
        let before = self.books.clone();
        let (mut instructions, mut signers) = (Vec::new(), Vec::<Keypair>::new());
        self.moves.clear();
        let most = if self.mix.one_in(4) { 3 } else { 1 };
        for _ in 0..most {
            let so_far = self.books.clone();
            let all = moves.iter();
            let all = all.flat_map(|(name, weight, play)| vec![(*name, *play); *weight]);
            let (name, play) = self.mix.pick(all.collect()).expect("a move");
            self.moves.push(name);
            let first = instructions.is_empty();
            match play(self) {
                Some((instruction, keys)) if first || self.books.refusals.is_empty() => {
                    instructions.push(instruction);
                    signers.extend(keys);
                }
                _ => {
                    self.moves.pop();
                    self.books = so_far;
                }
            }
            // The cost of an account that Core makes is known only afterwards, and Solana limits how many calls a
            // transaction makes, of which a launch needs a third.
            let is_long = self.books.coins.len() > before.coins.len();
            if is_long || !self.books.refusals.is_empty() || !self.books.made_by_core.is_empty() {
                break;
            }
        }
        if instructions.is_empty() {
            return;
        }
        let changed = |(address, sol): (&Address, &u64)| before.sol(address) != *sol;
        let poor = |sol: u64| sol > 0 && sol < self.rent(0);
        let mut accounts = self.books.lamports.iter();
        let below_rent = accounts.any(|(address, sol)| changed((address, sol)) && poor(*sol));
        self.refuse_if(below_rent, BELOW_RENT);

        signers.sort_by_key(Signer::pubkey);
        signers.dedup_by_key(|key| key.pubkey());
        let signers: Vec<&Keypair> = signers.iter().collect();
        let env = &mut self.f.env;
        let result = send_all(&mut env.svm, &env.payer, &instructions, &signers);
        let refusals = std::mem::take(&mut self.books.refusals);
        let landed = result.is_ok();
        match result {
            Ok(_) => assert!(refusals.is_empty(), "it landed in spite of {refusals:?}"),
            Err(failure) => {
                let mut error = failure_name(&failure);
                if error.contains(BELOW_RENT) {
                    error = BELOW_RENT.to_string();
                }
                let logs = &failure.meta.logs;
                let right = refusals.iter().any(|reason| error == *reason);
                assert!(right, "{error} and not one of {refusals:?}: {logs:#?}");
                self.books = before;
            }
        }
        self.book_what_core_made();
        for name in &self.moves {
            self.counts.entry(name).or_default()[usize::from(!landed)] += 1;
        }
    }

    fn book_what_core_made(&mut self) {
        for (payer, account, fee) in std::mem::take(&mut self.books.made_by_core) {
            let made = self.f.env.svm.get_account(&account).expect("made by Core");
            let cost = self.rent(made.data.len()) + fee;
            self.pay(payer, account, cost);
            assert!(self.books.refusals.is_empty(), "too little SOL for a card");
        }
    }

    // ---- What a move changes in the books

    pub(crate) fn key(&self, wallet: usize) -> Address {
        self.wallets[wallet].pubkey()
    }

    pub(crate) fn slot(&self) -> u64 {
        current_slot(&self.f.env.svm)
    }

    pub(crate) fn rent(&self, len: usize) -> u64 {
        self.f.env.svm.minimum_balance_for_rent_exemption(len)
    }

    pub(crate) fn refuse_if(&mut self, applies: bool, reason: &'static str) {
        if applies {
            self.books.refusals.push(reason);
        }
    }

    pub(crate) fn pay(&mut self, from: Address, to: Address, lamports: u64) {
        let books = &mut self.books;
        match books.sol(&from).checked_sub(lamports) {
            Some(left) => {
                books.lamports.insert(from, left);
                *books.lamports.entry(to).or_default() += lamports;
            }
            None => self.refuse_if(true, TOO_LITTLE),
        }
    }

    /// Pays the rent of a new account. SOL that somebody sent there before counts.
    pub(crate) fn open(&mut self, payer: Address, account: Address, len: usize) {
        let there = self.books.sol(&account);
        let missing = self.rent(len).saturating_sub(there);
        self.pay(payer, account, missing);
    }

    /// The token account of a wallet, which `payer` opens if it doesn't exist.
    pub(crate) fn open_token_account(
        &mut self,
        payer: Address,
        owner: Address,
        mint: Address,
    ) -> Address {
        let account = associated_token_address(&owner, &mint);
        if !self.books.tokens.contains_key(&account) {
            self.open(payer, account, COIN_TOKEN_ACCOUNT_LEN);
            self.books.tokens.insert(account, (mint, 0));
        }
        account
    }

    pub(crate) fn move_tokens(&mut self, from: Address, to: Address, amount: u64) {
        let books = &mut self.books;
        match books.tokens_in(&from).checked_sub(amount) {
            Some(left) => {
                books.tokens.get_mut(&from).expect("the sender").1 = left;
                books.tokens.get_mut(&to).expect("the receiver").1 += amount;
            }
            None => self.refuse_if(true, TOO_LITTLE),
        }
    }

    // ---- The chain against the books

    fn check(&self) {
        let (svm, books) = (&self.f.env.svm, &self.books);
        let settings = read_global_config(svm);
        let params = &books.params;
        assert_eq!(settings.treasury, params.treasury);
        assert_eq!(settings.virtual_sol_0, params.virtual_sol_0);
        assert_eq!(settings.pack_share_bps, params.pack_share_bps);
        assert_eq!(settings.pack_window_cap_bps, params.pack_window_cap_bps);
        assert_eq!(settings.card_claims_paused, books.paused);
        assert_eq!(settings.settings_seq, books.settings_seq);
        for (address, sol) in &books.lamports {
            assert_eq!(lamports_of(svm, address), *sol, "the SOL of {address}");
        }
        for (address, (_, tokens)) in &books.tokens {
            let on_chain = read_token_amount(svm, address);
            assert_eq!(on_chain, *tokens, "the tokens of {address}");
        }
        for (wallet, agent) in books.agents.iter().enumerate() {
            let record = clanker_address(&self.key(wallet));
            let on_chain = (lamports_of(svm, &record) > 0).then(|| {
                let record = read_clanker(svm, &record);
                Agent {
                    banned: record.banned,
                    on_trial: record.trial_open,
                    launches: record.launch_count,
                    event_seq: record.event_seq,
                    trial_seq: record.trial_seq,
                    immune_until: record.trial_immune_until_slot,
                }
            });
            assert_eq!(on_chain, *agent, "the agent of wallet {wallet}");
        }
        for (i, coin) in books.coins.iter().enumerate() {
            self.check_coin(i, coin);
        }
    }

    fn check_coin(&self, i: usize, coin: &Coin) {
        let (svm, books) = (&self.f.env.svm, &self.books);
        let on_chain = read_coin(svm, &coin.record);
        assert_eq!(on_chain.state(), coin.state, "coin {i}");
        let slots = (on_chain.launch_slot, on_chain.graduation_slot);
        assert_eq!(slots, (coin.launch_slot, coin.graduation_slot), "coin {i}");
        let window = (
            on_chain.pack_window_last_bucket,
            on_chain.pack_window_buckets,
        );
        assert_eq!(window, coin.window, "the claims of coin {i}");

        // The coin holds what it owes. A gift can make it more.
        let owed = coin.state.tracked_lamports().expect("what it owes") + self.rent(COIN_LEN);
        assert!(books.sol(&coin.record) >= owed, "coin {i} lacks SOL");
        let owed = coin.state.held_tokens().expect("what it owes");
        let held = books.tokens_in(&coin.token_account);
        assert!(held >= owed, "coin {i} lacks tokens");
        let of_this_coin = books.tokens.values().filter(|(mint, _)| *mint == coin.mint);
        let all: u64 = of_this_coin.map(|(_, tokens)| tokens).sum();
        assert_eq!(all, TOTAL_SUPPLY, "all tokens of coin {i}");

        for wallet in 0..WALLETS {
            let position = liquidity_position_address(&coin.mint, &self.key(wallet));
            let position = read_position(svm, &position);
            let expected = coin.positions.get(&wallet).copied();
            assert_eq!(position, expected, "wallet {wallet}'s part of coin {i}");
        }
        let locked = if coin.in_the_pool() { LOCKED_SHARES } else { 0 };
        let of_wallets: u64 = coin.positions.values().map(|(shares, _)| shares).sum();
        let all = coin.state.lp_shares_total;
        assert_eq!(all, locked + of_wallets, "all shares of coin {i}");

        if let Some(crew) = &coin.crew {
            let record = read_crew(svm, &coin.mint);
            let expected = (&crew.members, &crew.paid);
            assert_eq!(
                (&record.members, &record.paid),
                expected,
                "the crew of coin {i}"
            );
        }
        if let Some(cards) = &coin.cards {
            let mut live = [0; 4];
            for (card, (holder, rarity)) in &cards.held {
                live[*rarity] += 1;
                // Core writes the holder after the first byte.
                let data = svm.get_account(card).expect("the card").data;
                let expected = self.key(*holder);
                assert_eq!(&data[1..33], expected.as_ref(), "the holder of {card}");
            }
            let counters = card_counters(svm, &coin.mint);
            assert_eq!(counters, (live, cards.event_seq), "the cards of coin {i}");
            let worth = std::iter::zip(live, CARD_AMOUNTS);
            let worth: u64 = worth.map(|(count, tokens)| u64::from(count) * tokens).sum();
            assert!(
                books.tokens_in(&cards.vault) >= worth,
                "coin {i}'s card vault"
            );
        }
    }
}

impl Books {
    pub(crate) fn sol(&self, address: &Address) -> u64 {
        self.lamports.get(address).copied().unwrap_or(0)
    }

    pub(crate) fn tokens_in(&self, account: &Address) -> u64 {
        self.tokens.get(account).map_or(0, |(_, tokens)| *tokens)
    }
}

impl Agent {
    /// Its admission was event 0.
    pub(crate) fn admitted() -> Agent {
        Agent {
            event_seq: 1,
            ..Agent::default()
        }
    }
}

impl Coin {
    pub(crate) fn in_the_pool(&self) -> bool {
        self.state.phase == oc_math::Phase::Pool
    }
}

/// So that a failed game can be found.
impl Drop for Game {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let (number, step, moves) = (self.number, self.step, &self.moves);
            eprintln!("Game {number} failed in step {step}, with {moves:?}.");
            NEXT_GAME.store(GAMES, Ordering::Relaxed);
        }
    }
}

static NEXT_GAME: AtomicU64 = AtomicU64::new(0);

#[test]
fn random_games_end_as_the_model_says() {
    let counts = Mutex::new(BTreeMap::<&str, [u64; 2]>::new());
    let play_games = || loop {
        let number = NEXT_GAME.fetch_add(1, Ordering::Relaxed);
        if number >= GAMES {
            break;
        }
        let mut game = Game::new(number);
        for _ in 0..STEPS {
            game.step();
        }
        let mut counts = counts.lock().expect("the counts");
        for (name, [landed, refused]) in &game.counts {
            let count = counts.entry(name).or_default();
            *count = [count[0] + landed, count[1] + refused];
        }
    };
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(play_games);
        }
    });
    // A move that never lands, or is never refused, would prove nothing.
    let counts = counts.into_inner().expect("the counts");
    println!("random games: {GAMES} games of {STEPS} steps, landed and refused: {counts:?}");
    for (name, ..) in MOVES {
        let [landed, refused] = counts[name];
        assert!(landed > 0 && refused > 0, "{name}: {landed} and {refused}");
    }
}
