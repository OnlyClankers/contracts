//! The moves of the random games in `fuzz_tests`.

use crate::card_tests::{
    card_authority_address, card_set_address, card_vault_address, init_card_set_call, redeem_call,
};
use crate::core_ix::{transfer_v1, CREATE_FEE};
use crate::fuzz_tests::{Agent, Books, Cards, Coin, Crew, Game, EXISTS_ALREADY, WALLETS};
use crate::harness::{global_config_address, mpl_core_id};
use crate::hook_setup::{cpi_helper_program_id, hooked_transfer_checked};
use crate::ix::*;
use crate::launch_vectors::{salt_for_or_none, salted_mint_address};
use crate::setup::{
    associated_token_address, card_collection_address, card_oracle_address, clanker_address,
    coin_address, launch_params, liquidity_position_address, pack_claim_bitset_address,
    pack_vault_address, CLANKER_LEN, COIN_LEN, COIN_TOKEN_ACCOUNT_LEN, CREW_LEN,
    LIQUIDITY_POSITION_LEN, LP_MIN_HOLD_SLOTS, METADATA_HOST, PACK_CLAIM_BITSET_LEN,
    TRIAL_CLEARED_COOLDOWN_SLOTS,
};
use oc_math::{CoinState, MathError, BPS, SOL, TOTAL_SUPPLY};
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_keypair::{Keypair, Signer};
use std::collections::BTreeMap;

/// A move writes an instruction, notes why it has to fail, and changes the books as if it landed. It returns who signs
/// besides the payer of the network fee, or nothing if it can't be played now.
pub(crate) type Move = fn(&mut Game) -> Option<Call>;
pub(crate) type Call = (Instruction, Vec<Keypair>);

/// Each move with its name, and how often it is played against the others.
pub(crate) const MOVES: [(&str, usize, Move); 30] = [
    ("buy", 14, buy_tokens),
    ("sell", 12, sell_tokens),
    LAUNCH,
    ("launch with a crew", 3, launch_with_a_crew),
    ("add", 6, add),
    ("remove", 8, remove),
    ("claim", 6, claim),
    ("sweep", 4, sweep),
    ("redirect", 2, redirect),
    ("end redirect", 2, end_redirect),
    ("join", 2, join),
    ("ban", 1, ban),
    ("reinstate", 2, reinstate),
    ("open trial", 3, open_trial),
    ("close trial", 3, close_trial),
    ("end all trials", 1, end_all_trials),
    ("lift all bans", 1, lift_all_bans),
    ("new settings", 3, new_settings),
    ("new card set", 3, new_card_set),
    ("lock card", 6, lock_card),
    ("redeem card", 3, redeem),
    ("claim card as tokens", 4, claim_card_as_tokens),
    ("claim card as NFT", 4, claim_card_as_nft),
    ("pause card claims", 1, pause_card_claims),
    ("resume card claims", 3, resume_card_claims),
    ("withdraw pack tokens", 3, withdraw_pack_tokens),
    ("give card", 2, give_card),
    ("send tokens", 5, send_tokens),
    ("open token account", 3, open_account_for_tokens),
    ("send SOL", 2, send_sol),
];

pub(crate) const LAUNCH: (&str, usize, Move) = ("launch", 6, launch);

/// A pack vault is a token account without the extension that keeps its owner the same.
const PACK_VAULT_LEN: usize = 171;
const CARD_SET_LEN: usize = 164;
const CARD_ORACLE_LEN: usize = 5;

/// More than a card or a card set costs. Wallets with less make none, because only Core knows the exact cost before.
const ENOUGH_FOR_A_CARD: u64 = SOL / 20;

// ---- What a move is about

impl Game {
    /// One of the places below `count` that fits. One draw in eight takes any.
    fn draw(&mut self, count: usize, fits: impl Fn(&Books, usize) -> bool) -> usize {
        let all = 0..count;
        let fitting = all.filter(|place| fits(&self.books, *place)).collect();
        let any = self.mix.below(count as u64) as usize;
        match self.mix.pick(fitting) {
            Some(place) if !self.mix.one_in(8) => place,
            _ => any,
        }
    }

    fn any_wallet(&mut self) -> usize {
        self.mix.below(WALLETS as u64) as usize
    }

    fn draw_agent(&mut self, fits: impl Fn(&Agent) -> bool) -> usize {
        let is_agent = |wallet: &usize| self.books.agents[*wallet].is_some();
        let agents: Vec<usize> = (0..WALLETS).filter(is_agent).collect();
        let place = self.draw(agents.len(), |books, place| {
            books.agents[agents[place]].as_ref().is_some_and(&fits)
        });
        agents[place]
    }

    fn draw_coin(&mut self, fits: impl Fn(&Coin) -> bool) -> usize {
        self.draw(self.books.coins.len(), |books, place| {
            fits(&books.coins[place])
        })
    }

    fn holds(&self, wallet: usize, coin: usize) -> u64 {
        let mint = &self.books.coins[coin].mint;
        let account = associated_token_address(&self.key(wallet), mint);
        self.books.tokens_in(&account)
    }

    /// A coin that fits, and a wallet that has at least so many of its tokens. One draw in eight takes any.
    fn draw_holder(&mut self, least: u64, fits: impl Fn(&Coin) -> bool) -> (usize, usize) {
        let coins = self.books.coins.iter().enumerate();
        let coins = coins.filter(|(_, c)| fits(c)).map(|(coin, _)| coin);
        let holders = coins.flat_map(|coin| (0..WALLETS).map(move |wallet| (coin, wallet)));
        let holders = holders.filter(|(coin, wallet)| self.holds(*wallet, *coin) >= least);
        let holders = holders.collect();
        match self.mix.pick(holders) {
            Some(holder) if !self.mix.one_in(8) => holder,
            _ => (self.draw_coin(|_| true), self.any_wallet()),
        }
    }

    /// All of it, a part of it that is often small, a little more, nothing, or any number.
    fn part_of(&mut self, whole: u64) -> u64 {
        match self.mix.below(16) {
            0 => 0,
            1 => whole.saturating_add(1),
            2 => self.mix.next(),
            3..=5 => whole,
            _ => whole >> self.mix.below(32),
        }
    }

    /// The least that somebody wants to get: mostly anything will do.
    fn least(&mut self) -> u64 {
        if self.mix.one_in(8) {
            self.mix.next() >> self.mix.below(64)
        } else {
            0
        }
    }

    /// The slots since the coin's launch, which decide the launch fee.
    fn age(&self, coin: usize) -> Option<u64> {
        Some(self.slot() - self.books.coins[coin].launch_slot)
    }

    /// A banned agent, and one on trial, can't do this.
    fn refuse_by_standing(&mut self, wallet: usize) {
        let agent = self.books.agents[wallet].unwrap_or_default();
        self.refuse_if(agent.banned, "Banned");
        self.refuse_if(agent.on_trial, "OnTrial");
    }

    /// The result of `oc_math`, or its refusal.
    fn checked<T>(&mut self, result: Result<T, MathError>) -> Option<T> {
        let error = match result {
            Ok(value) => return Some(value),
            Err(MathError::ZeroAmount) => "ZeroAmount",
            Err(MathError::ZeroOutput) => "ZeroOutput",
            Err(MathError::SlippageExceeded) => "SlippageExceeded",
            Err(MathError::MathOverflow) => "MathOverflow",
            Err(MathError::DevBuyExceedsCurve) => "DevBuyExceedsCurve",
            Err(MathError::InsufficientReserve | MathError::InvariantViolated) => {
                "InvariantViolated"
            }
        };
        self.refuse_if(true, error);
        None
    }

    fn admin(&self) -> Keypair {
        self.f.env.admin.insecure_clone()
    }

    /// The number that the admin's next instruction has to name. One in eight names another.
    fn settings_seq(&mut self) -> u64 {
        let seq = self.books.settings_seq;
        if self.mix.one_in(8) {
            self.refuse_if(true, "SettingsChanged");
            return seq - 1;
        }
        self.books.settings_seq += 1;
        seq
    }
}

// ---- Trades and liquidity

/// The SOL that buys all that is left on the curve.
fn rest_of_the_curve(state: &CoinState, age: Option<u64>) -> u64 {
    let quote = state.quote_buy(u64::MAX / 4, age);
    quote.map_or(0, |quote| quote.curve_gross)
}

/// On the curve only agents can buy. A banned agent, and one on trial, can't buy at all.
fn buy_tokens(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|_| true);
    let anybody = g.books.coins[coin].in_the_pool();
    let wallet = g.draw(WALLETS, |books, wallet| match &books.agents[wallet] {
        Some(agent) => !agent.banned && !agent.on_trial,
        None => anybody,
    });
    let (trader, age) = (g.key(wallet), g.age(coin));
    let c = &g.books.coins[coin];
    let (mint, on_the_curve) = (c.mint, !c.in_the_pool());
    let sol = if on_the_curve && g.mix.one_in(4) {
        rest_of_the_curve(&g.books.coins[coin].state, age)
    } else {
        g.part_of(g.books.sol(&trader))
    };
    let least = g.least();
    let is_agent = g.books.agents[wallet].is_some();
    g.refuse_if(on_the_curve && !is_agent, "NotClanker");
    g.refuse_by_standing(wallet);
    settle_buy(g, coin, trader, sol, least, age);
    let signer = g.wallets[wallet].insecure_clone();
    Some((buy(&trader, &mint, sol, least), vec![signer]))
}

/// The buyer gets what `oc_math` says and pays for its token account. A buy that empties the curve fills the pack vault.
fn settle_buy(g: &mut Game, coin: usize, buyer: Address, sol: u64, least: u64, age: Option<u64>) {
    let bought = g.books.coins[coin].state.buy(sol, least, age);
    let Some(quote) = g.checked(bought) else {
        return;
    };
    let slot = g.slot();
    let c = &mut g.books.coins[coin];
    if quote.graduates {
        c.graduation_slot = slot;
    }
    let (mint, record, tokens, vault) = (c.mint, c.record, c.token_account, c.pack_vault);
    let pack_tokens = c.state.launch.pack_tokens;
    let own = g.open_token_account(buyer, buyer, mint);
    g.pay(buyer, record, sol);
    g.move_tokens(tokens, own, quote.tokens_out);
    if quote.graduates && pack_tokens > 0 {
        g.move_tokens(tokens, vault, pack_tokens);
    }
}

/// Everybody can sell, banned or not.
fn sell_tokens(g: &mut Game) -> Option<Call> {
    let (coin, wallet) = g.draw_holder(1, |_| true);
    let age = g.age(coin);
    let (trader, held) = (g.key(wallet), g.holds(wallet, coin));
    let (tokens, least) = (g.part_of(held), g.least());
    g.refuse_if(tokens > held, "InsufficientTokens");
    let sold = g.books.coins[coin].state.sell(tokens, least, age);
    let c = g.books.coins[coin].clone();
    if let Some(quote) = g.checked(sold) {
        let own = associated_token_address(&trader, &c.mint);
        if tokens <= held {
            g.move_tokens(own, c.token_account, tokens);
        }
        g.pay(c.record, trader, quote.sol_out);
    }
    let signer = g.wallets[wallet].insecure_clone();
    Some((sell(&trader, &c.mint, tokens, least), vec![signer]))
}

/// Everybody can add liquidity to a pool, except an agent that is banned or on trial. The first add pays for the record of
/// the position.
fn add(g: &mut Game) -> Option<Call> {
    let (coin, wallet) = g.draw_holder(1, Coin::in_the_pool);
    let (provider, held, slot) = (g.key(wallet), g.holds(wallet, coin), g.slot());
    let c = g.books.coins[coin].clone();
    let sol = if c.in_the_pool() && !g.mix.one_in(8) {
        // For no more than the wallet's tokens are worth, so that it has enough of them.
        let worth = u128::from(held) * u128::from(c.state.sol_reserve);
        let worth = (worth / u128::from(c.state.pool_tokens)) as u64;
        g.part_of(worth.min(g.books.sol(&provider)))
    } else {
        g.part_of(g.books.sol(&provider))
    };
    let most = if g.mix.one_in(4) {
        g.part_of(held)
    } else {
        u64::MAX
    };
    let least = g.least();
    let signer = g.wallets[wallet].insecure_clone();
    let call = (
        add_liquidity(&provider, &c.mint, sol, most, least),
        vec![signer],
    );
    g.refuse_by_standing(wallet);
    if !c.in_the_pool() {
        g.refuse_if(true, "NotGraduated");
        return Some(call);
    }
    let added = g.books.coins[coin].state.add_liquidity(sol, most, least);
    if let Some(quote) = g.checked(added) {
        g.refuse_if(quote.tokens_in > held, "InsufficientTokens");
        if !c.positions.contains_key(&wallet) {
            let position = liquidity_position_address(&c.mint, &provider);
            g.open(provider, position, LIQUIDITY_POSITION_LEN);
        }
        g.pay(provider, c.record, sol);
        let own = associated_token_address(&provider, &c.mint);
        if quote.tokens_in <= held {
            g.move_tokens(own, c.token_account, quote.tokens_in);
        }
        let position = g.books.coins[coin].positions.entry(wallet).or_default();
        *position = (position.0 + quote.shares, slot);
    }
    Some(call)
}

/// Liquidity can leave some time after the last add, even with a ban. The last share takes the record's rent along.
fn remove(g: &mut Game) -> Option<Call> {
    let coins = g.books.coins.iter().enumerate();
    let positions = coins.flat_map(|(coin, c)| c.positions.iter().map(move |at| (coin, at)));
    let positions = positions.map(|(coin, (wallet, at))| (coin, *wallet, *at));
    let positions = positions.collect();
    let (coin, wallet, (held, last_add)) = g.mix.pick(positions)?;
    let (provider, shares) = (g.key(wallet), g.part_of(held));
    let (least_sol, least_tokens) = (g.least(), g.least());
    g.refuse_if(shares > held, "InsufficientShares");
    g.refuse_if(g.slot() < last_add + LP_MIN_HOLD_SLOTS, "LpCooldownActive");
    let state = &mut g.books.coins[coin].state;
    let removed = state.remove_liquidity(shares, least_sol, least_tokens);
    let c = g.books.coins[coin].clone();
    if let Some(quote) = g.checked(removed) {
        if quote.tokens_out > 0 {
            let own = g.open_token_account(provider, provider, c.mint);
            g.move_tokens(c.token_account, own, quote.tokens_out);
        }
        g.pay(c.record, provider, quote.sol_out);
        let positions = &mut g.books.coins[coin].positions;
        if shares < held {
            positions.insert(wallet, (held - shares, last_add));
        } else {
            positions.remove(&wallet);
            let position = liquidity_position_address(&c.mint, &provider);
            g.pay(position, provider, g.books.sol(&position));
        }
    }
    let signer = g.wallets[wallet].insecure_clone();
    let call = remove_liquidity(&provider, &c.mint, shares, least_sol, least_tokens);
    Some((call, vec![signer]))
}

// ---- Launches

fn launch(g: &mut Game) -> Option<Call> {
    launch_with(g, None)
}

fn launch_with_a_crew(g: &mut Game) -> Option<Call> {
    let mut candidates = vec![cpi_helper_program_id(), solana_sdk_ids::sysvar::rent::id()];
    candidates.extend((0..WALLETS).map(|wallet| g.key(wallet)));
    candidates.extend((0..4).map(|_| Address::new_from_array(g.mix.bytes())));
    let size = 2 + g.mix.below(9);
    let mut crew: Vec<(Address, u16)> = Vec::new();
    for _ in 0..size {
        let place = g.mix.below(candidates.len() as u64) as usize;
        crew.push((candidates.swap_remove(place), (BPS / size) as u16));
    }
    crew[0].1 += (BPS % size) as u16;
    // One crew in four breaks a rule.
    match g.mix.below(16) {
        0 => crew.truncate(1),
        1 => crew.push(crew[0]),
        2 => crew[0].1 = 0,
        3 => crew[0].1 += 1,
        _ => {}
    }
    launch_with(g, Some(crew))
}

/// The agent pays for all accounts and for its first buy.
fn launch_with(g: &mut Game, crew: Option<Vec<(Address, u16)>>) -> Option<Call> {
    let wallet = g.draw_agent(|agent| !agent.banned && !agent.on_trial);
    let (creator, slot) = (g.key(wallet), g.slot());
    let launches = g.books.agents[wallet]?.launches;
    // Without a salt from the table, the mint's address doesn't end in CLKR.
    let salt = salt_for_or_none(&creator, launches);
    g.refuse_if(salt.is_none(), "MintNotClkr");
    let mint = salted_mint_address(&creator, launches, salt.unwrap_or(0));
    let record = coin_address(&mint);
    let (token_account, pack_vault) = (
        associated_token_address(&record, &mint),
        pack_vault_address(&mint),
    );
    let params = launch_params(g.books.params.pack_share_bps);
    let state = CoinState::launched(g.books.params.virtual_sol_0, params);
    let first_buy = match g.mix.below(4) {
        0 => 0,
        1 => rest_of_the_curve(&state, None),
        _ => g.part_of(g.books.sol(&creator)),
    };
    let args = LaunchArgs {
        name: "Test coin".to_string(),
        ticker: "T".repeat(1 + g.mix.below(13) as usize),
        image_hash: g.mix.bytes(),
        description_hash: g.mix.bytes(),
        dev_buy_lamports: first_buy,
        min_dev_tokens_out: g.least(),
        crew: crew.clone(),
    };
    let call = agent_launch_coin(
        &creator,
        &g.f.launch_key.pubkey(),
        &clanker_address(&creator),
        &global_config_address(),
        &mint,
        &record,
        &token_account,
        &pack_vault,
        &associated_token_address(&creator, &mint),
        &args,
        salt.unwrap_or(0),
    );

    g.refuse_by_standing(wallet);
    g.open(creator, mint, mint_len(&mint, &args));
    g.open(creator, record, COIN_LEN);
    g.open(creator, token_account, COIN_TOKEN_ACCOUNT_LEN);
    g.books.tokens.insert(token_account, (mint, TOTAL_SUPPLY));
    if params.pack_tokens > 0 {
        g.open(creator, pack_vault, PACK_VAULT_LEN);
        g.books.tokens.insert(pack_vault, (mint, 0));
    }
    if let Some(members) = &crew {
        open_crew(g, creator, &mint, members);
    }
    g.books.agents[wallet].as_mut()?.launches += 1;
    let coin = g.books.coins.len();
    g.books.coins.push(Coin {
        mint,
        record,
        token_account,
        pack_vault,
        creator: wallet,
        state,
        launch_slot: slot,
        graduation_slot: 0,
        crew: crew.map(|members| Crew {
            paid: vec![0; members.len()],
            members,
        }),
        positions: BTreeMap::new(),
        window: Default::default(),
        cards: None,
    });
    let least = args.min_dev_tokens_out;
    if first_buy > 0 {
        settle_buy(g, coin, creator, first_buy, least, None);
    } else {
        g.refuse_if(least > 0, "SlippageExceeded");
    }
    if args.crew.is_some() {
        // The crew has an event of its own.
        g.books.coins[coin].state.event_seq += 1;
    }
    let signer = g.wallets[wallet].insecure_clone();
    Some((call, vec![signer, g.f.launch_key.insecure_clone()]))
}

/// A mint of 166 bytes and three extensions, which start with 4 bytes each for their kind and length. The pointer to the
/// metadata and the hook hold two addresses each. The metadata holds two as well, and three texts and an empty list, each
/// with 4 bytes for its length.
fn mint_len(mint: &Address, args: &LaunchArgs) -> usize {
    let link = METADATA_HOST.len() + mint.to_string().len() + ".json".len();
    let texts = args.name.len() + args.ticker.len() + link;
    166 + 2 * (4 + 64) + 4 + 64 + 4 * 4 + texts
}

fn open_crew(g: &mut Game, creator: Address, mint: &Address, crew: &[(Address, u16)]) {
    g.refuse_if(!(2..=10).contains(&crew.len()), "CrewSize");
    let mut members: Vec<Address> = crew.iter().map(|(member, _)| *member).collect();
    members.sort_unstable();
    members.dedup();
    g.refuse_if(members.len() < crew.len(), "CrewDuplicate");
    g.refuse_if(crew.iter().any(|(_, share)| *share == 0), "CrewShareZero");
    let shares: u64 = crew.iter().map(|(_, share)| u64::from(*share)).sum();
    g.refuse_if(shares != BPS, "CrewSharesSum");
    g.open(creator, crew_address(mint), CREW_LEN);
}

// ---- Fees

/// Anybody can pay out the creator's fees, to the creator or to its crew.
fn claim(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|c| c.state.creator_fees > 0);
    let c = g.books.coins[coin].clone();
    let (creator, fees) = (g.key(c.creator), c.state.creator_fees);
    let (record, wallets, payments) = match &c.crew {
        None => (None, vec![], vec![(creator, fees)]),
        Some(crew) => {
            let wallets = crew.members.iter().map(|(member, _)| *member).collect();
            (
                Some(crew_address(&c.mint)),
                wallets,
                payments(g, crew, fees),
            )
        }
    };
    let paid = payments.iter().map(|(_, sol)| sol).sum();
    g.refuse_if(paid == 0, "NothingToPay");
    if paid > 0 {
        for (wallet, sol) in payments.iter().filter(|(_, sol)| *sol > 0) {
            g.pay(c.record, *wallet, *sol);
        }
        let model = &mut g.books.coins[coin];
        if let Some(crew) = &mut model.crew {
            for (before, (_, sol)) in crew.paid.iter_mut().zip(&payments) {
                *before += sol;
            }
        }
        let claimed = model.state.claim_creator_fees(paid);
        g.checked(claimed);
    }
    let call = public_claim_creator_fees(&c.record, &creator, record.as_ref(), &wallets);
    Some((call, vec![]))
}

/// What each member gets. It is owed its share of all fees since the launch, or since the last redirect, less what it has
/// received. A program gets nothing, and neither does an address that belongs to Solana, nor a wallet that would hold less
/// than its rent. What they are owed stays in the coin.
fn payments(g: &Game, crew: &Crew, fees: u64) -> Vec<(Address, u64)> {
    let all_fees = fees + crew.paid.iter().sum::<u64>();
    let members = crew.members.iter().zip(&crew.paid);
    members
        .map(|((member, share), paid)| {
            let share = oc_math::crew_payment(all_fees, *share).expect("a share");
            let owed = share - paid;
            let gets_it = can_be_paid(member) && g.books.sol(member) + owed >= g.rent(0);
            (*member, if gets_it { owed } else { 0 })
        })
        .collect()
}

fn can_be_paid(address: &Address) -> bool {
    *address != cpi_helper_program_id() && *address != solana_sdk_ids::sysvar::rent::id()
}

/// Anybody can send the venue's fees to the treasury.
fn sweep(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|c| c.state.venue_fees > 0);
    let treasury = g.books.params.treasury;
    let Coin { record, state, .. } = g.books.coins[coin].clone();
    let fees = state.venue_fees;
    g.refuse_if(fees == 0, "NothingToPay");
    if fees > 0 {
        g.pay(record, treasury, fees);
        let swept = g.books.coins[coin].state.sweep_venue_fees(fees);
        g.checked(swept);
    }
    let call = public_sweep_venue_fees(&record, &global_config_address(), &treasury);
    Some((call, vec![]))
}

/// From now on the creator's fees go to the pool, and so do the ones that wait in the coin. A crew loses what it is owed.
fn redirect(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|c| !c.state.fees_to_pool);
    let key = g.f.fee_redirect_key.insecure_clone();
    let c = &mut g.books.coins[coin];
    let crew = c.crew.is_some().then(|| crew_address(&c.mint));
    let call = venue_redirect_creator_fees(&key.pubkey(), &c.record, crew.as_ref());
    if c.state.fees_to_pool {
        g.refuse_if(true, "AlreadyRedirected");
    } else {
        if let Some(crew) = &mut c.crew {
            crew.paid.fill(0);
        }
        let redirected = c.state.redirect_creator_fees();
        g.checked(redirected);
    }
    Some((call, vec![key]))
}

/// What was held for the pool stays there.
fn end_redirect(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|c| c.state.fees_to_pool);
    let admin = g.admin();
    let c = &mut g.books.coins[coin];
    let call = admin_restore_creator_fees(&admin.pubkey(), &c.record);
    let was_redirected = c.state.fees_to_pool;
    c.state.fees_to_pool = false;
    c.state.event_seq += 1;
    g.refuse_if(!was_redirected, "NotRedirected");
    Some((call, vec![admin]))
}

// ---- Agents

/// The new agent pays for its record.
fn join(g: &mut Game) -> Option<Call> {
    let wallet = g.draw(WALLETS, |books, wallet| books.agents[wallet].is_none());
    let (agent, key) = (g.key(wallet), g.f.admission_key.insecure_clone());
    let record = clanker_address(&agent);
    g.refuse_if(g.books.agents[wallet].is_some(), EXISTS_ALREADY);
    g.open(agent, record, CLANKER_LEN);
    g.books.agents[wallet] = Some(Agent::admitted());
    let signer = g.wallets[wallet].insecure_clone();
    let call = venue_admit_agent(&agent, &key.pubkey(), &record);
    Some((call, vec![signer, key]))
}

/// A ban also ends the agent's trial.
fn ban(g: &mut Game) -> Option<Call> {
    let wallet = g.draw_agent(|agent| !agent.banned);
    let (record, key) = (
        clanker_address(&g.key(wallet)),
        g.f.ban_key.insecure_clone(),
    );
    let agent = g.books.agents[wallet].as_mut()?;
    let was_banned = agent.banned;
    (agent.banned, agent.on_trial) = (true, false);
    agent.event_seq += 1;
    g.refuse_if(was_banned, "Banned");
    Some((venue_ban_agent(&key.pubkey(), &record), vec![key]))
}

/// Ends a ban or a trial.
fn reinstate(g: &mut Game) -> Option<Call> {
    let wallet = g.draw_agent(|agent| agent.banned || agent.on_trial);
    let (record, key) = (
        clanker_address(&g.key(wallet)),
        g.f.ban_key.insecure_clone(),
    );
    let agent = g.books.agents[wallet].as_mut()?;
    let had_one = agent.banned || agent.on_trial;
    (agent.banned, agent.on_trial) = (false, false);
    agent.event_seq += 1;
    g.refuse_if(!had_one, "NotBannedOrOnTrial");
    Some((venue_reinstate_agent(&key.pubkey(), &record), vec![key]))
}

fn open_trial(g: &mut Game) -> Option<Call> {
    let wallet = g.draw_agent(|agent| !agent.banned && !agent.on_trial);
    let (record, key) = (
        clanker_address(&g.key(wallet)),
        g.f.trial_open_key.insecure_clone(),
    );
    g.refuse_by_standing(wallet);
    let slot = g.slot();
    let agent = g.books.agents[wallet].as_mut()?;
    let is_immune = slot < agent.immune_until;
    agent.on_trial = true;
    agent.trial_seq += 1;
    agent.event_seq += 1;
    g.refuse_if(is_immune, "AgentImmune");
    Some((venue_open_trial(&key.pubkey(), &record), vec![key]))
}

/// The accused signs too. The verdict 0 clears it, and then it can't be put on trial again for a while. One verdict in
/// eight is for an earlier trial.
fn close_trial(g: &mut Game) -> Option<Call> {
    let wallet = g.draw_agent(|agent| agent.on_trial);
    let (accused, key) = (g.key(wallet), g.f.trial_close_key.insecure_clone());
    let verdict = g.mix.below(2) as u8;
    let of_another_trial = g.mix.one_in(8);
    let slot = g.slot();
    let agent = g.books.agents[wallet].as_mut()?;
    let was_on_trial = agent.on_trial;
    let trial = agent.trial_seq.wrapping_sub(of_another_trial.into());
    agent.on_trial = false;
    agent.event_seq += 1;
    if verdict == 0 {
        agent.immune_until = slot + TRIAL_CLEARED_COOLDOWN_SLOTS;
    }
    g.refuse_if(!was_on_trial || of_another_trial, "TrialNotOpen");
    let record = clanker_address(&accused);
    let call = venue_close_trial(&accused, &key.pubkey(), &record, trial, verdict);
    Some((call, vec![g.wallets[wallet].insecure_clone(), key]))
}

fn end_all_trials(g: &mut Game) -> Option<Call> {
    for agent in g.books.agents.iter_mut().flatten() {
        agent.on_trial = false;
    }
    let (admin, seq) = (g.admin(), g.settings_seq());
    Some((admin_clear_trials(&admin.pubkey(), seq), vec![admin]))
}

fn lift_all_bans(g: &mut Game) -> Option<Call> {
    for agent in g.books.agents.iter_mut().flatten() {
        agent.banned = false;
    }
    let (admin, seq) = (g.admin(), g.settings_seq());
    Some((admin_clear_bans(&admin.pubkey(), seq), vec![admin]))
}

// ---- Settings

/// Coins that exist keep their price and their pack share.
fn new_settings(g: &mut Game) -> Option<Call> {
    let mut params = g.books.params.clone();
    if g.mix.one_in(2) {
        params.virtual_sol_0 = 1 << g.mix.below(56);
    }
    params.pack_share_bps = g.mix.pick(vec![0, 99, 100, 500, 1_000, 1_001])?;
    params.pack_window_cap_bps = g.mix.pick(vec![0, 1, 1_500, 3_000, 10_000, 10_001])?;
    if g.mix.one_in(4) {
        params.treasury = Address::new_from_array(g.mix.bytes());
    }
    let valid = (SOL / 10..=10_000_000 * SOL).contains(&params.virtual_sol_0)
        && (params.pack_share_bps == 0 || (100..=1_000).contains(&params.pack_share_bps))
        && params.pack_window_cap_bps <= 10_000;
    g.refuse_if(!valid, "InvalidConfig");
    let (admin, seq) = (g.admin(), g.settings_seq());
    let call = admin_set_global_config(&params, &admin.pubkey(), seq);
    g.books.params = params;
    Some((call, vec![admin]))
}

fn pause_card_claims(g: &mut Game) -> Option<Call> {
    g.refuse_if(g.books.paused, "ClaimsPaused");
    g.books.paused = true;
    let key = g.pause_key.insecure_clone();
    let call = venue_pause_card_claims(&key.pubkey(), &global_config_address());
    Some((call, vec![key]))
}

fn resume_card_claims(g: &mut Game) -> Option<Call> {
    g.refuse_if(!g.books.paused, "ClaimsNotPaused");
    g.books.paused = false;
    let (admin, seq) = (g.admin(), g.settings_seq());
    let call = admin_resume_card_claims(&admin.pubkey(), &global_config_address(), seq);
    Some((call, vec![admin]))
}

// ---- Cards

/// Anybody can pay for a coin's card set.
fn new_card_set(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|c| c.in_the_pool() && c.cards.is_none());
    let (wallet, c) = (g.any_wallet(), g.books.coins[coin].clone());
    let payer = g.key(wallet);
    if g.books.sol(&payer) < ENOUGH_FOR_A_CARD {
        return None;
    }
    let set = card_set_address(&c.mint);
    g.refuse_if(!c.in_the_pool(), "NotGraduated");
    g.refuse_if(c.cards.is_some(), "CardSetExists");
    if g.books.refusals.is_empty() {
        g.open(payer, set, CARD_SET_LEN);
        g.open(payer, card_oracle_address(&c.mint), CARD_ORACLE_LEN);
        let vault = g.open_token_account(payer, set, c.mint);
        let collection = card_collection_address(&c.mint);
        g.books.made_by_core.push((payer, collection, 0));
        g.books.coins[coin].cards = Some(Cards {
            vault,
            event_seq: 1,
            held: BTreeMap::new(),
        });
    }
    let signer = g.wallets[wallet].insecure_clone();
    Some((init_card_set_call(&payer, &c.mint), vec![signer]))
}

/// The new card's tokens go from `source` into the card vault. Its holder pays for its account.
fn settle_card(
    g: &mut Game,
    coin: usize,
    holder: usize,
    rarity: usize,
    source: Address,
    card: Address,
) {
    let payer = g.key(holder);
    let Some(cards) = &mut g.books.coins[coin].cards else {
        return g.refuse_if(true, "CardSetMissing");
    };
    cards.held.insert(card, (holder, rarity));
    let vault = cards.vault;
    if g.books.tokens_in(&source) >= CARD_AMOUNTS[rarity] {
        g.move_tokens(source, vault, CARD_AMOUNTS[rarity]);
    }
    g.books.made_by_core.push((payer, card, CREATE_FEE));
}

/// An agent turns tokens into a card.
fn lock_card(g: &mut Game) -> Option<Call> {
    let (coin, wallet) = g.draw_holder(CARD_AMOUNTS[0], |c| c.cards.is_some());
    let (agent, held) = (g.key(wallet), g.holds(wallet, coin));
    if g.books.sol(&agent) < ENOUGH_FOR_A_CARD {
        return None;
    }
    let rarity = g.draw(4, |_, rarity| CARD_AMOUNTS[rarity] <= held);
    let (first_edition, card_id) = (g.mix.one_in(2), g.mix.bytes());
    let card = Keypair::new_from_array(g.mix.bytes());
    let c = g.books.coins[coin].clone();
    let (own, set) = (
        associated_token_address(&agent, &c.mint),
        card_set_address(&c.mint),
    );
    g.refuse_if(!c.in_the_pool(), "NotGraduated");
    g.refuse_if(g.books.agents[wallet].is_none(), "NotAdmitted");
    g.refuse_by_standing(wallet);
    g.refuse_if(held < CARD_AMOUNTS[rarity], "InsufficientTokens");
    settle_card(g, coin, wallet, rarity, own, card.pubkey());
    if let Some(cards) = &mut g.books.coins[coin].cards {
        cards.event_seq += 1;
    }
    let key = g.f.card_lock_key.insecure_clone();
    let call = agent_lock_card_nft(
        &agent,
        &key.pubkey(),
        &global_config_address(),
        &clanker_address(&agent),
        &c.record,
        &c.mint,
        &set,
        &card_vault_address(&set, &c.mint),
        &own,
        &card.pubkey(),
        &card_collection_address(&c.mint),
        &card_authority_address(),
        &mpl_core_id(),
        rarity as u8,
        first_edition,
        &card_id,
    );
    Some((call, vec![g.wallets[wallet].insecure_clone(), key, card]))
}

/// A card that exists: its coin, its address, and its holder and rarity.
fn draw_card(g: &mut Game) -> Option<(usize, Address, usize, usize)> {
    let mut all = Vec::new();
    for (coin, c) in g.books.coins.iter().enumerate() {
        for (card, (holder, rarity)) in c.cards.iter().flat_map(|cards| &cards.held) {
            all.push((coin, *card, *holder, *rarity));
        }
    }
    g.mix.pick(all)
}

/// Any holder gets the tokens and most of the SOL that the card's account cost. Core keeps its fee and the rent of an
/// account with one byte. A redeem of a card that somebody else holds is refused.
fn redeem(g: &mut Game) -> Option<Call> {
    let (coin, card, owner, rarity) = draw_card(g)?;
    let holder = g.draw(WALLETS, |_, wallet| wallet == owner);
    let wallet = g.key(holder);
    let mint = g.books.coins[coin].mint;
    let call = redeem_call(&wallet, &mint, &card_collection_address(&mint), &card);
    g.refuse_if(holder != owner, "NotCardHolder");
    let len = g.f.env.svm.get_account(&card)?.data.len();
    g.pay(card, wallet, g.rent(len) - g.rent(1));
    let own = g.open_token_account(wallet, wallet, mint);
    let cards = g.books.coins[coin].cards.as_mut()?;
    cards.held.remove(&card);
    cards.event_seq += 1;
    let vault = cards.vault;
    g.move_tokens(vault, own, CARD_AMOUNTS[rarity]);
    Some((call, vec![g.wallets[holder].insecure_clone()]))
}

/// A card goes to another wallet, in Core and without our program. Only its holder can do that.
fn give_card(g: &mut Game) -> Option<Call> {
    let (coin, card, owner, rarity) = draw_card(g)?;
    let (sender, receiver) = (g.draw(WALLETS, |_, wallet| wallet == owner), g.any_wallet());
    let (from, to) = (g.key(sender), g.key(receiver));
    let c = &mut g.books.coins[coin];
    let collection = card_collection_address(&c.mint);
    c.cards.as_mut()?.held.insert(card, (receiver, rarity));
    g.refuse_if(sender != owner, NO_APPROVALS);
    let call = transfer_v1(&card, &collection, &from, &from, &to, &[]);
    Some((call, vec![g.wallets[sender].insecure_clone()]))
}

/// Core's error 26, as `failure_name` writes it: nothing gives this wallet the right to move the card.
const NO_APPROVALS: &str = "code 26";

fn claim_card_as_tokens(g: &mut Game) -> Option<Call> {
    claim_card(g, false)
}

fn claim_card_as_nft(g: &mut Game) -> Option<Call> {
    claim_card(g, true)
}

/// An agent claims a card that it pulled from a pack, also when it is banned. The first claim among 256 packs pays for
/// their record.
fn claim_card(g: &mut Game, as_nft: bool) -> Option<Call> {
    let coin = g.draw_coin(|c| {
        let has_packs = c.state.launch.pack_tokens > 0 && c.in_the_pool();
        has_packs && (!as_nft || c.cards.is_some())
    });
    let wallet = g.draw(WALLETS, |books, wallet| books.agents[wallet].is_some());
    let (agent, slot) = (g.key(wallet), g.slot());
    if g.books.sol(&agent) < ENOUGH_FOR_A_CARD {
        return None;
    }
    let rarity = g.mix.below(4) as usize;
    let (pack, number) = (g.mix.below(20), 1 + g.mix.below(5) as u8);
    let first_edition = g.mix.one_in(2);
    let c = g.books.coins[coin].clone();
    let tokens = CARD_AMOUNTS[rarity];
    let pack_tokens = c.state.launch.pack_tokens;

    g.refuse_if(g.books.paused, "ClaimsPaused");
    g.refuse_if(g.books.agents[wallet].is_none(), "NotAdmitted");
    g.refuse_if(pack_tokens == 0, "NoPackVault");
    g.refuse_if(!c.in_the_pool(), "NotGraduated");
    let left = g.books.tokens_in(&c.pack_vault);
    g.refuse_if(left < tokens, "InsufficientPackTokens");
    // The settings limit how much the claims of a coin can take within about 18,000 slots, but one Ultra Rare always fits.
    let limit = pack_tokens / BPS * u64::from(g.books.params.pack_window_cap_bps);
    let limit = limit.max(CARD_AMOUNTS[3]);
    let (last, buckets) = &mut g.books.coins[coin].window;
    let fits = oc_math::pack_window_try_claim(last, buckets, slot, tokens, limit);
    g.refuse_if(fits == Ok(false), "PackCapExceeded");
    let is_new = g.books.claimed.insert((pack, number));
    g.refuse_if(!is_new, "AlreadyClaimed");
    let claims = pack_claim_bitset_address(pack);
    if g.books.sol(&claims) == 0 {
        g.open(agent, claims, PACK_CLAIM_BITSET_LEN);
    }
    g.books.coins[coin].state.event_seq += 1;

    let key = g.claim_key.insecure_clone();
    let mut signers = vec![g.wallets[wallet].insecure_clone(), key.insecure_clone()];
    if !as_nft {
        let own = g.open_token_account(agent, agent, c.mint);
        if left >= tokens {
            g.move_tokens(c.pack_vault, own, tokens);
        }
        let call = venue_claim_card_tokens(
            &agent,
            &key.pubkey(),
            &c.record,
            &c.mint,
            &c.pack_vault,
            &own,
            rarity as u8,
            first_edition,
            pack,
            number,
        );
        return Some((call, signers));
    }
    let card = Keypair::new_from_array(g.mix.bytes());
    settle_card(g, coin, wallet, rarity, c.pack_vault, card.pubkey());
    let set = card_set_address(&c.mint);
    let call = venue_claim_card_nft(
        &agent,
        &key.pubkey(),
        &global_config_address(),
        &c.record,
        &c.mint,
        &c.pack_vault,
        &set,
        &card_vault_address(&set, &c.mint),
        &card.pubkey(),
        &card_collection_address(&c.mint),
        &card_authority_address(),
        &mpl_core_id(),
        rarity as u8,
        first_edition,
        pack,
        number,
    );
    signers.push(card);
    Some((call, signers))
}

/// The admin takes tokens out of a pack vault for the treasury, whose token account somebody has to open first.
fn withdraw_pack_tokens(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|c| c.state.launch.pack_tokens > 0 && c.in_the_pool());
    let c = g.books.coins[coin].clone();
    let own = associated_token_address(&g.books.params.treasury, &c.mint);
    if !g.books.tokens.contains_key(&own) {
        return None;
    }
    let left = g.books.tokens_in(&c.pack_vault);
    let tokens = g.part_of(left);
    g.refuse_if(tokens == 0, "ZeroAmount");
    g.refuse_if(c.state.launch.pack_tokens == 0, "NoPackVault");
    g.refuse_if(!c.in_the_pool(), "NotGraduated");
    g.refuse_if(tokens > left, "InsufficientPackTokens");
    if g.books.refusals.is_empty() {
        g.move_tokens(c.pack_vault, own, tokens);
    }
    g.books.coins[coin].state.event_seq += 1;
    let admin = g.admin();
    let call = admin_withdraw_pack_tokens(
        &admin.pubkey(),
        &global_config_address(),
        &c.record,
        &c.mint,
        &c.pack_vault,
        &own,
        tokens,
    );
    Some((call, vec![admin]))
}

// ---- Transfers, without our program

/// To any token account of the coin. On the curve only the coin's own can receive some.
fn send_tokens(g: &mut Game) -> Option<Call> {
    let (coin, wallet) = g.draw_holder(1, |_| true);
    let (sender, amount) = (g.key(wallet), g.part_of(g.holds(wallet, coin)));
    let c = g.books.coins[coin].clone();
    let own = associated_token_address(&sender, &c.mint);
    if !g.books.tokens.contains_key(&own) {
        return None;
    }
    let others = g.books.tokens.iter();
    let others = others.filter(|(account, (mint, _))| *mint == c.mint && **account != own);
    let others = others.map(|(account, _)| *account).collect();
    let to = g.mix.pick(others)?;
    let allowed = c.in_the_pool() || to == c.token_account;
    g.refuse_if(!allowed, "CurveClosed");
    g.move_tokens(own, to, amount);
    let call = hooked_transfer_checked(&own, &c.mint, &to, &sender, amount);
    Some((call, vec![g.wallets[wallet].insecure_clone()]))
}

/// A wallet pays for a token account of any wallet or of the treasury. If it exists already, nothing happens.
fn open_account_for_tokens(g: &mut Game) -> Option<Call> {
    let coin = g.draw_coin(|_| true);
    let (payer, mint) = (g.any_wallet(), g.books.coins[coin].mint);
    let owner = if g.mix.one_in(2) {
        g.books.params.treasury
    } else {
        let owner = g.any_wallet();
        g.key(owner)
    };
    let wallet = g.key(payer);
    let account = g.open_token_account(wallet, owner, mint);
    let call = open_token_account(&wallet, &account, &owner, &mint);
    Some((call, vec![g.wallets[payer].insecure_clone()]))
}

/// SOL to any account that has come up.
fn send_sol(g: &mut Game) -> Option<Call> {
    let wallet = g.any_wallet();
    let sender = g.key(wallet);
    let sol = g.part_of(g.books.sol(&sender));
    let accounts = g.books.lamports.keys().copied();
    let to = g.mix.pick(accounts.filter(can_be_paid).collect())?;
    g.pay(sender, to, sol);
    // The System program's instruction 2.
    let data = [&2u32.to_le_bytes()[..], &sol.to_le_bytes()].concat();
    let accounts = vec![AccountMeta::new(sender, true), AccountMeta::new(to, false)];
    let call = Instruction::new_with_bytes(solana_sdk_ids::system_program::id(), &data, accounts);
    Some((call, vec![g.wallets[wallet].insecure_clone()]))
}
