//! Plays the histories of `crates/oc-math/tests/data/trades.json` with real transactions. A separate implementation
//! of the rules wrote that file, so the programs have to agree with it to the last lamport.
//!
//! Each history gets a new chain, and an account for every wallet that takes part. After each step, refused ones
//! included, the coin, its crew, every balance and every position are compared with the file, and so is every
//! number of the step's event.

use litesvm::types::TransactionResult;
use litesvm::LiteSVM;
use oc_math::{SOL, TOTAL_SUPPLY};
use serde_json::Value;
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

use crate::events::{
    expect_coin_graduated, expect_creator_fees_claimed, expect_creator_fees_redirected,
    expect_creator_fees_restored, expect_crew_fees_claimed, expect_liquidity_added,
    expect_liquidity_removed, expect_trade, expect_venue_fees_swept, CoinGraduatedEvent,
    CreatorFeesClaimedEvent, CreatorFeesRedirectedEvent, CreatorFeesRestoredEvent,
    CrewFeesClaimedEvent, LiquidityAddedEvent, LiquidityRemovedEvent, TradeEvent,
    VenueFeesSweptEvent,
};
use crate::harness::{current_slot, failure_name, global_config_address, send};
use crate::ix::{
    self, admin_restore_creator_fees, crew_address, open_token_account, public_claim_creator_fees,
    public_sweep_venue_fees, venue_redirect_creator_fees, LaunchArgs,
};
use crate::launch_tests::{launch_ix, launch_mint};
use crate::setup::{
    admit, associated_token_address, coin_address, fixture, lamports_of, launch_params,
    liquidity_position_address, pack_vault_address, read_coin, read_crew, read_position,
    read_position_shares, read_token_amount, Fixture, COIN_LEN, LIQUIDITY_POSITION_LEN,
    LP_MIN_HOLD_SLOTS,
};

/// It spends more SOL than there is.
const LEFT_OUT: &str = "u64_max_buy";
/// The settings refuse less virtual SOL. Histories that start with less are there for the rounding, and `oc-math` plays
/// them.
const MIN_VIRTUAL_SOL_0: u64 = 100_000_000;

fn number(object: &Value, key: &str) -> u64 {
    object[key].as_str().unwrap().parse().unwrap()
}

fn numbers(object: &Value, key: &str) -> Vec<u64> {
    let list = object[key].as_array().unwrap();
    list.iter()
        .map(|item| item.as_str().unwrap().parse().unwrap())
        .collect()
}

fn name<'a>(object: &'a Value, key: &str) -> &'a str {
    object[key].as_str().unwrap()
}

fn phase_number(state: &Value) -> u8 {
    u8::from(name(&state["coin"], "phase") == "pool")
}

/// One history on its own chain.
struct Replay {
    f: Fixture,
    /// The history's agents. If it starts with a first buy, its buyer is also the creator.
    agents: Vec<Keypair>,
    /// The wallet that the file calls -1.
    outside: Keypair,
    creator: Keypair,
    /// The crew's wallets, the creator first, or nothing for a coin without a crew.
    crew: Vec<Address>,
    crew_shares_bps: Vec<u16>,
    mint: Address,
    coin: Address,
    launch_slot: u64,
}

impl Replay {
    fn new(case: &Value) -> Self {
        let params = &case["params"];
        let steps = case["steps"].as_array().unwrap();
        let mut f = fixture();
        f.config.virtual_sol_0 = number(params, "virtual_sol_0");
        if params.get("pack_share_bps").is_some() {
            f.config.pack_share_bps = number(params, "pack_share_bps") as u16;
        }
        crate::admin_tests::change(&mut f.env, &f.config).expect("the settings");

        let creator = crate::launch_vectors::key(211);
        let first_buyer =
            (name(&steps[0], "op") == "first_buy").then(|| number(&steps[0], "agent"));
        let agents: Vec<Keypair> = (0..number(case, "agents"))
            .map(|agent| match Some(agent) == first_buyer {
                true => creator.insecure_clone(),
                false => crate::launch_vectors::key(0x40 + agent as u8),
            })
            .collect();
        for (i, agent) in agents.iter().enumerate() {
            let spent: u64 = steps
                .iter()
                .filter(|step| step.get("agent").and_then(Value::as_str) == Some(&i.to_string()))
                .filter(|step| step.get("sol_in").is_some())
                .map(|step| number(step, "sol_in"))
                .sum();
            f.env.svm.airdrop(&agent.pubkey(), spent + SOL).unwrap();
            admit(&mut f, agent);
        }
        let outside = Keypair::new();
        f.env.svm.airdrop(&creator.pubkey(), SOL).unwrap();
        if first_buyer.is_none() {
            admit(&mut f, &creator);
        }

        let crew_shares_bps: Vec<u16> = match params.get("crew_shares_bps") {
            Some(_) => numbers(params, "crew_shares_bps")
                .into_iter()
                .map(|share| share as u16)
                .collect(),
            None => Vec::new(),
        };
        let mut crew: Vec<Address> = crew_shares_bps
            .iter()
            .map(|_| Address::new_unique())
            .collect();
        if let Some(first) = crew.first_mut() {
            *first = creator.pubkey();
        }
        // With its rent in it, a wallet can be paid any amount.
        for wallet in crew
            .iter()
            .chain([&f.config.treasury, &outside.pubkey()])
            .filter(|wallet| **wallet != creator.pubkey())
        {
            f.env.svm.airdrop(wallet, SOL).unwrap();
        }

        let mint = launch_mint(&creator.pubkey(), 0);
        Self {
            launch_slot: current_slot(&f.env.svm),
            coin: coin_address(&mint),
            f,
            agents,
            outside,
            creator,
            crew,
            crew_shares_bps,
            mint,
        }
    }

    fn svm(&self) -> &LiteSVM {
        &self.f.env.svm
    }

    fn tokens(&self, wallet: &Address) -> u64 {
        read_token_amount(self.svm(), &associated_token_address(wallet, &self.mint))
    }

    fn is_launched(&self) -> bool {
        self.svm().get_account(&self.coin).is_some()
    }

    fn launch(&mut self, dev_buy_lamports: u64, min_dev_tokens_out: u64) -> TransactionResult {
        let members = self.crew.iter().copied().zip(self.crew_shares_bps.clone());
        let args = LaunchArgs {
            name: "Replay".to_string(),
            ticker: "RPLAY".to_string(),
            image_hash: [0xA5; 32],
            description_hash: [0x5A; 32],
            dev_buy_lamports,
            min_dev_tokens_out,
            crew: (!self.crew.is_empty()).then(|| members.collect()),
        };
        let launch_key = &self.f.launch_key;
        let instruction = launch_ix(&self.creator.pubkey(), &launch_key.pubkey(), 0, &args);
        let result = send(
            &mut self.f.env.svm,
            &self.creator,
            instruction,
            &[launch_key],
        );
        if result.is_ok() {
            // Every wallet has its token account from the start, so that no buy pays for one.
            for wallet in self.agents.iter().chain([&self.outside]) {
                let wallet = wallet.pubkey();
                let account = associated_token_address(&wallet, &self.mint);
                let payer = &self.f.env.payer;
                let create = open_token_account(&payer.pubkey(), &account, &wallet, &self.mint);
                send(&mut self.f.env.svm, payer, create, &[]).expect("a token account");
            }
        }
        result
    }

    fn set_slot(&mut self, slot: u64) {
        let mut clock = self.svm().get_sysvar::<solana_clock::Clock>();
        clock.slot = slot;
        self.f.env.svm.set_sysvar(&clock);
    }

    /// Sends an instruction that anybody can send, signed by the test's payer.
    fn pay_for(&mut self, instruction: Instruction, signers: &[&Keypair]) -> TransactionResult {
        send(&mut self.f.env.svm, &self.f.env.payer, instruction, signers)
    }

    fn trade_event(&self, step: &Value, trader: Address, seq: u64) -> TradeEvent {
        let after = &step["state"]["coin"];
        let result = &step["result"];
        let of_both = |fee: &str| {
            number(result, &format!("curve_{fee}")) + number(result, &format!("pool_{fee}"))
        };
        let common = TradeEvent {
            mint: self.mint,
            trader,
            side: 0,
            sol_amount: 0,
            tokens: 0,
            curve_tokens: 0,
            pool_tokens: 0,
            curve_fee: 0,
            pool_fee: 0,
            venue_fee: 0,
            creator_fee: 0,
            lp_fee: 0,
            launch_fee: 0,
            redirected_fee: 0,
            lp_token_fee: 0,
            drip_lamports: 0,
            phase_after: phase_number(&step["state"]),
            curve_sold_after: number(after, "curve_sold"),
            sol_reserve_after: number(after, "sol_reserve"),
            pool_tokens_after: number(after, "pool_tokens"),
            held_for_pool_after: number(after, "held_for_pool"),
            slot: current_slot(self.svm()),
            seq,
        };
        if name(step, "op") != "sell" {
            return TradeEvent {
                sol_amount: number(step, "sol_in"),
                tokens: number(result, "tokens_out"),
                curve_tokens: number(result, "curve_tokens"),
                pool_tokens: number(result, "pool_tokens"),
                curve_fee: number(result, "curve_fee"),
                pool_fee: number(result, "pool_fee"),
                venue_fee: of_both("venue_fee"),
                creator_fee: of_both("creator_fee"),
                lp_fee: number(result, "pool_lp_fee"),
                launch_fee: of_both("launch_fee"),
                redirected_fee: of_both("redirected_fee"),
                drip_lamports: number(result, "drip_lamports"),
                ..common
            };
        }
        // A sell happens on the curve or in the pool as a whole.
        let tokens = number(step, "tokens_in");
        let fee = number(result, "fee");
        let in_pool = common.phase_after == 1;
        let (curve_tokens, pool_tokens) = if in_pool { (0, tokens) } else { (tokens, 0) };
        let (curve_fee, pool_fee) = if in_pool { (0, fee) } else { (fee, 0) };
        TradeEvent {
            side: 1,
            sol_amount: number(result, "sol_out"),
            tokens,
            curve_tokens,
            pool_tokens,
            curve_fee,
            pool_fee,
            venue_fee: number(result, "venue_fee"),
            creator_fee: number(result, "creator_fee"),
            launch_fee: number(result, "launch_fee"),
            redirected_fee: number(result, "redirected_fee"),
            lp_token_fee: number(result, "lp_token_fee"),
            ..common
        }
    }

    /// Plays one step and compares what it moved and its event with the file.
    fn play(&mut self, step: &Value, at: &str) {
        let op = name(step, "op");
        if !self.is_launched() && op != "first_buy" {
            self.launch(0, 0).expect("the launch");
        }
        if step.get("slot_age").is_some() {
            self.set_slot(self.launch_slot + number(step, "slot_age"));
        }
        match op {
            "first_buy" | "buy" | "sell" | "add_liquidity" | "remove_liquidity" => {
                self.play_for_agent(step, at);
            }
            "transfer" => self.play_transfer(step, at),
            _ => self.play_fees(step, at),
        }
        // A launch that was refused has left nothing.
        if self.is_launched() {
            self.compare(&step["state"], at);
        }
    }

    /// The transaction went as the file says. Returns its data if it wasn't refused.
    fn outcome(
        result: TransactionResult,
        step: &Value,
        at: &str,
    ) -> Option<litesvm::types::TransactionMetadata> {
        match (result, step.get("error").and_then(Value::as_str)) {
            (Ok(meta), None) => Some(meta),
            (Err(failure), Some(wanted)) => {
                assert_eq!(failure_name(&failure), wanted, "{at}");
                None
            }
            (Ok(_), Some(wanted)) => panic!("{at}: went through, the file refuses it ({wanted})"),
            (Err(failure), None) => panic!("{at}: refused, {failure:?}"),
        }
    }

    fn play_for_agent(&mut self, step: &Value, at: &str) {
        let index = number(step, "agent") as usize;
        let agent = self.agents[index].insecure_clone();
        let wallet = agent.pubkey();
        let (mint, coin) = (self.mint, self.coin);
        let position = liquidity_position_address(&mint, &wallet);
        let amount = |key| number(step, key);
        let op = name(step, "op");

        if op == "first_buy" {
            let launched = self.launch(amount("sol_in"), amount("min_out"));
            if let Some(meta) = Self::outcome(launched, step, at) {
                // Before the buy come the events of the launch and of the crew.
                let seq = 1 + u64::from(!self.crew.is_empty());
                let wanted = self.trade_event(step, wallet, seq);
                assert_eq!(expect_trade(&meta), wanted, "{at}");
                self.compare_graduation(step, &meta, seq + 1, at);
                assert_eq!(self.tokens(&wallet), number(&step["result"], "tokens_out"));
            }
            return;
        }

        let position_before = read_position(self.svm(), &position);
        if let ("remove_liquidity", Some((_, last_add))) = (op, position_before) {
            // The file has no slots for liquidity. A provider can remove 300 slots after its last add.
            self.set_slot(current_slot(self.svm()).max(last_add + LP_MIN_HOLD_SLOTS));
        }
        let instruction = match op {
            "buy" => ix::buy(&wallet, &mint, amount("sol_in"), amount("min_out")),
            "sell" => ix::sell(&wallet, &mint, amount("tokens_in"), amount("min_out")),
            "add_liquidity" => ix::add_liquidity(
                &wallet,
                &mint,
                amount("sol_in"),
                amount("max_tokens_in"),
                amount("min_shares_out"),
            ),
            "remove_liquidity" => ix::remove_liquidity(
                &wallet,
                &mint,
                amount("shares"),
                amount("min_sol_out"),
                amount("min_tokens_out"),
            ),
            _ => unreachable!(),
        };
        let lamports_before = lamports_of(self.svm(), &wallet);
        let seq = read_coin(self.svm(), &coin).event_seq;
        let slot = current_slot(self.svm());
        let sent = send(&mut self.f.env.svm, &agent, instruction, &[]);
        let Some(meta) = Self::outcome(sent, step, at) else {
            assert_eq!(lamports_of(self.svm(), &wallet), lamports_before, "{at}");
            return;
        };

        let result = &step["result"];
        let after = &step["state"]["coin"];
        let position_rent = self
            .svm()
            .minimum_balance_for_rent_exemption(LIQUIDITY_POSITION_LEN);
        let position_shares_after = step["state"]
            .get("positions")
            .and_then(|positions| positions.get(index.to_string()))
            .map_or(0, |shares| shares.as_str().unwrap().parse().unwrap());
        let (paid, received) = match op {
            "buy" => {
                assert_eq!(
                    expect_trade(&meta),
                    self.trade_event(step, wallet, seq),
                    "{at}"
                );
                self.compare_graduation(step, &meta, seq + 1, at);
                (amount("sol_in"), 0)
            }
            "sell" => {
                assert_eq!(
                    expect_trade(&meta),
                    self.trade_event(step, wallet, seq),
                    "{at}"
                );
                (0, number(result, "sol_out"))
            }
            "add_liquidity" => {
                let wanted = LiquidityAddedEvent {
                    mint,
                    provider: wallet,
                    sol_in: amount("sol_in"),
                    tokens_in: number(result, "tokens_in"),
                    shares: number(result, "shares"),
                    position_shares_after,
                    lp_shares_total_after: number(after, "lp_shares_total"),
                    sol_reserve_after: number(after, "sol_reserve"),
                    pool_tokens_after: number(after, "pool_tokens"),
                    slot,
                    seq,
                };
                assert_eq!(expect_liquidity_added(&meta), wanted, "{at}");
                // The first add pays for the position's account.
                let rent = match position_before {
                    Some(_) => 0,
                    None => position_rent,
                };
                (amount("sol_in") + rent, 0)
            }
            _ => {
                let wanted = LiquidityRemovedEvent {
                    mint,
                    provider: wallet,
                    shares: amount("shares"),
                    sol_out: number(result, "sol_out"),
                    tokens_out: number(result, "tokens_out"),
                    position_shares_after,
                    lp_shares_total_after: number(after, "lp_shares_total"),
                    sol_reserve_after: number(after, "sol_reserve"),
                    pool_tokens_after: number(after, "pool_tokens"),
                    slot,
                    seq,
                };
                assert_eq!(expect_liquidity_removed(&meta), wanted, "{at}");
                // An empty position is closed, and its rent goes back.
                let rent = match position_shares_after {
                    0 => position_rent,
                    _ => 0,
                };
                (0, number(result, "sol_out") + rent)
            }
        };
        assert_eq!(
            lamports_of(self.svm(), &wallet),
            lamports_before - paid + received,
            "{at}: the wallet's lamports"
        );
    }

    /// The event of a graduation follows the one of its buy, and no other buy has one.
    fn compare_graduation(
        &self,
        step: &Value,
        meta: &litesvm::types::TransactionMetadata,
        seq: u64,
        at: &str,
    ) {
        let result = &step["result"];
        if number(result, "graduates") == 0 {
            assert!(
                crate::events::collect(meta, "CoinGraduated").is_empty(),
                "{at}"
            );
            return;
        }
        let wanted = CoinGraduatedEvent {
            mint: self.mint,
            sol_reserve: number(result, "graduation_sol_reserve"),
            pool_tokens: number(&step["state"]["coin"], "pool_tokens")
                + number(result, "pool_tokens"),
            slot: current_slot(self.svm()),
            seq,
        };
        assert_eq!(expect_coin_graduated(meta), wanted, "{at}");
    }

    /// A plain transfer between two wallets, with the accounts of the transfer hook.
    fn play_transfer(&mut self, step: &Value, at: &str) {
        let wallet = |key| match name(step, key) {
            "-1" => &self.outside,
            agent => &self.agents[agent.parse::<usize>().unwrap()],
        };
        let (from, to) = (wallet("src").insecure_clone(), wallet("dst").pubkey());
        let instruction = crate::hook_setup::hooked_transfer_checked(
            &associated_token_address(&from.pubkey(), &self.mint),
            &self.mint,
            &associated_token_address(&to, &self.mint),
            &from.pubkey(),
            number(step, "tokens"),
        );
        let sent = send(&mut self.f.env.svm, &from, instruction, &[]);
        Self::outcome(sent, step, at);
    }

    /// Claims, sweeps, a redirect and its end.
    fn play_fees(&mut self, step: &Value, at: &str) {
        let (mint, coin) = (self.mint, self.coin);
        let creator = self.creator.pubkey();
        let treasury = self.f.config.treasury;
        let seq = read_coin(self.svm(), &coin).event_seq;
        let slot = current_slot(self.svm());
        let result = &step["result"];
        let held_for_pool = number(&step["state"]["coin"], "held_for_pool");
        match name(step, "op") {
            "claim_creator_fees" => {
                let before = lamports_of(self.svm(), &creator);
                let claim = public_claim_creator_fees(&coin, &creator, None, &[]);
                let sent = self.pay_for(claim, &[]);
                if let Some(meta) = Self::outcome(sent, step, at) {
                    let lamports = number(result, "amount");
                    let wanted = CreatorFeesClaimedEvent {
                        mint,
                        creator,
                        lamports,
                        slot,
                        seq,
                    };
                    assert_eq!(expect_creator_fees_claimed(&meta), wanted, "{at}");
                    assert_eq!(lamports_of(self.svm(), &creator), before + lamports, "{at}");
                }
            }
            "claim_crew_fees" => self.play_crew_claim(step, seq, at),
            "sweep_venue_fees" => {
                let before = lamports_of(self.svm(), &treasury);
                let sweep = public_sweep_venue_fees(&coin, &global_config_address(), &treasury);
                let sent = self.pay_for(sweep, &[]);
                if let Some(meta) = Self::outcome(sent, step, at) {
                    let lamports = number(result, "amount");
                    let wanted = VenueFeesSweptEvent {
                        mint,
                        treasury,
                        lamports,
                        slot,
                        seq,
                    };
                    assert_eq!(expect_venue_fees_swept(&meta), wanted, "{at}");
                    assert_eq!(
                        lamports_of(self.svm(), &treasury),
                        before + lamports,
                        "{at}"
                    );
                }
            }
            "redirect" => {
                let key = self.f.fee_redirect_key.insecure_clone();
                let crew = (!self.crew.is_empty()).then(|| crew_address(&mint));
                let redirect = venue_redirect_creator_fees(&key.pubkey(), &coin, crew.as_ref());
                let sent = self.pay_for(redirect, &[&key]);
                if let Some(meta) = Self::outcome(sent, step, at) {
                    let wanted = CreatorFeesRedirectedEvent {
                        mint,
                        moved: number(result, "amount"),
                        held_for_pool_after: held_for_pool,
                        slot,
                        seq,
                    };
                    assert_eq!(expect_creator_fees_redirected(&meta), wanted, "{at}");
                }
            }
            "restore" => {
                let admin = self.f.env.admin.insecure_clone();
                let restore = admin_restore_creator_fees(&admin.pubkey(), &coin);
                let sent = self.pay_for(restore, &[&admin]);
                if let Some(meta) = Self::outcome(sent, step, at) {
                    let wanted = CreatorFeesRestoredEvent {
                        mint,
                        held_for_pool: number(result, "held_for_pool"),
                        slot,
                        seq,
                    };
                    assert_eq!(expect_creator_fees_restored(&meta), wanted, "{at}");
                }
            }
            op => panic!("{at}: unknown step {op}"),
        }
    }

    fn play_crew_claim(&mut self, step: &Value, seq: u64, at: &str) {
        let crew = self.crew.clone();
        let can_receive = match step.get("can_receive") {
            Some(_) => numbers(step, "can_receive"),
            None => vec![1; crew.len()],
        };
        // For this claim, a member that can't be paid is a program.
        let unpaid: Vec<&Address> = crew
            .iter()
            .zip(&can_receive)
            .filter_map(|(wallet, can)| (*can == 0).then_some(wallet))
            .collect();
        for wallet in &unpaid {
            self.make_program(wallet, true);
        }
        let before: Vec<u64> = crew.iter().map(|w| lamports_of(self.svm(), w)).collect();
        let record = crew_address(&self.mint);
        let creator = self.creator.pubkey();
        let claim = public_claim_creator_fees(&self.coin, &creator, Some(&record), &crew);
        let sent = self.pay_for(claim, &[]);
        if let Some(meta) = Self::outcome(sent, step, at) {
            let paid = numbers(&step["result"], "paid");
            let coin = &step["state"]["coin"];
            let owed = numbers(&coin["crew"], "owed");
            let payments = crew.iter().zip(&paid).zip(&owed);
            let wanted = CrewFeesClaimedEvent {
                mint: self.mint,
                payments: payments
                    .map(|((w, paid), owed)| (*w, *paid, *owed))
                    .collect(),
                creator_fees_after: number(coin, "creator_fees"),
                slot: current_slot(self.svm()),
                seq,
            };
            assert_eq!(expect_crew_fees_claimed(&meta), wanted, "{at}");
            for (i, wallet) in crew.iter().enumerate() {
                assert_eq!(
                    lamports_of(self.svm(), wallet),
                    before[i] + paid[i],
                    "{at}: member {i}"
                );
            }
        }
        for wallet in unpaid {
            self.make_program(wallet, false);
        }
    }

    /// Makes the wallet's account one of Solana's built-in programs, which need no code, or a wallet again.
    fn make_program(&mut self, wallet: &Address, program: bool) {
        let mut account = self.svm().get_account(wallet).unwrap();
        account.executable = program;
        account.owner = match program {
            true => solana_sdk_ids::native_loader::id(),
            false => solana_sdk_ids::system_program::id(),
        };
        self.f.env.svm.set_account(*wallet, account).unwrap();
    }

    /// Everything on the chain is as the file says.
    fn compare(&self, state: &Value, at: &str) {
        let svm = self.svm();
        let wanted = &state["coin"];
        let coin = read_coin(svm, &self.coin);
        assert_eq!(coin.phase, phase_number(state), "{at}: phase");
        for (what, got) in [
            ("curve_sold", coin.curve_sold),
            ("sol_reserve", coin.sol_reserve),
            ("pool_tokens", coin.pool_tokens),
            ("creator_fees", coin.creator_fees),
            ("venue_fees", coin.venue_fees),
            ("held_for_pool", coin.held_for_pool),
            ("fees_to_pool", u64::from(coin.fees_to_pool)),
            ("event_seq", coin.event_seq),
        ] {
            assert_eq!(got, number(wanted, what), "{at}: {what}");
        }
        // Nobody has shares before the coin graduates.
        let shares = match coin.phase {
            0 => 0,
            _ => number(wanted, "lp_shares_total"),
        };
        assert_eq!(coin.lp_shares_total, shares, "{at}: lp_shares_total");
        assert_eq!(coin.graduation_slot != 0, coin.phase == 1, "{at}");
        if !self.crew.is_empty() {
            let (crew, wanted) = (read_crew(svm, &self.mint), &wanted["crew"]);
            assert_eq!(crew.paid, numbers(wanted, "paid"), "{at}: paid");
            let owed = crew.owed(coin.creator_fees);
            assert_eq!(owed, numbers(wanted, "owed"), "{at}: owed");
        }

        // Nobody sends the coin lamports as a gift here, so it holds exactly what it owes.
        assert_eq!(
            lamports_of(svm, &self.coin),
            svm.minimum_balance_for_rent_exemption(COIN_LEN)
                + coin.sol_reserve
                + coin.creator_fees
                + coin.venue_fees
                + coin.held_for_pool,
            "{at}: the coin's lamports"
        );

        // The buy that graduates the coin fills its pack vault. A coin without a pack share has none.
        let vault = pack_vault_address(&self.mint);
        let in_vault = match svm.get_account(&vault) {
            Some(_) => read_token_amount(svm, &vault),
            None => 0,
        };
        let filled = match coin.phase {
            0 => 0,
            _ => launch_params(coin.pack_share_bps).pack_tokens,
        };
        assert_eq!(in_vault, filled, "{at}: the pack vault");
        let mut all_tokens =
            self.tokens(&self.coin) + in_vault + self.tokens(&self.outside.pubkey());
        assert_eq!(
            self.tokens(&self.outside.pubkey()),
            number(state, "outside"),
            "{at}: tokens outside"
        );
        for (i, agent) in self.agents.iter().enumerate() {
            let agent = agent.pubkey();
            let tokens = self.tokens(&agent);
            all_tokens += tokens;
            assert_eq!(
                tokens,
                number(&state["balances"], &i.to_string()),
                "{at}: tokens of {i}"
            );
            let shares = state
                .get("positions")
                .filter(|positions| positions.get(i.to_string()).is_some())
                .map(|positions| number(positions, &i.to_string()));
            let position = liquidity_position_address(&self.mint, &agent);
            assert_eq!(
                read_position_shares(svm, &position),
                shares,
                "{at}: shares of {i}"
            );
        }
        assert_eq!(all_tokens, TOTAL_SUPPLY, "{at}: the supply");
    }
}

#[test]
fn the_program_agrees_with_trades_json() {
    let file: Value = serde_json::from_str(include_str!(
        "../../../crates/oc-math/tests/data/trades.json"
    ))
    .unwrap();
    let cases = file["cases"].as_array().unwrap();
    assert!(cases.iter().any(|case| name(case, "name") == LEFT_OUT));
    let mut skipped = 0;
    for case in cases {
        let title = name(case, "name");
        if title == LEFT_OUT {
            continue;
        }
        if number(&case["params"], "virtual_sol_0") < MIN_VIRTUAL_SOL_0 {
            skipped += 1;
            continue;
        }
        let mut replay = Replay::new(case);
        for (i, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            replay.play(step, &format!("{title}, step {i} ({})", name(step, "op")));
        }
    }
    assert_eq!(skipped, 11);
}
