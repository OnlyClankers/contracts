//! A launched coin, and the wallets that trade it and add liquidity. Every buy, sell, add and remove that lands is checked
//! against `oc_math`: the event, the coin's record, and what the coin and the wallet have afterwards. The other steps only
//! return their result.

use crate::events::{
    expect_liquidity_added, expect_liquidity_removed, expect_trade, LiquidityAddedEvent,
    LiquidityRemovedEvent, TradeEvent,
};
use crate::harness::{advance_slots, current_slot, send, send_admin};
use crate::ix;
use crate::launch_tests::{launch_args, launch_ix, launch_mint};
use crate::launch_vectors::key;
use crate::setup::{
    admit, associated_token_address, coin_address, fixture, lamports_of,
    liquidity_position_address, pack_vault_address, read_coin, read_position_shares,
    read_token_amount, CoinView, Fixture, COIN_LEN,
};
use litesvm::types::{TransactionMetadata, TransactionResult};
use oc_math::{CoinState, Phase, LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

/// The SOL that the curve of a mainnet coin starts with, on paper only. The fixture's 0.3 SOL makes a coin that
/// graduates with less than 1 SOL.
pub(crate) const MAINNET_VIRTUAL_SOL: u64 = 30 * SOL;

/// The first coin of the agent with this seed, without a first buy. The agent gets 200 SOL and is admitted.
pub(crate) fn launch(f: &mut Fixture, seed: u8) -> (Keypair, Address) {
    let creator = key(seed);
    let wallet = creator.pubkey();
    f.env.svm.airdrop(&wallet, 200 * SOL).expect("SOL");
    admit(f, &creator);
    let launch = launch_ix(&wallet, &f.launch_key.pubkey(), 0, &launch_args(0, 0));
    send(&mut f.env.svm, &creator, launch, &[&f.launch_key]).expect("the launch");
    (creator, launch_mint(&wallet, 0))
}

/// Waits until the launch window is over and buys for 2 SOL, which graduates the coin.
pub(crate) fn graduate(f: &mut Fixture, agent: &Keypair, mint: &Address) -> TransactionMetadata {
    advance_slots(&mut f.env.svm, LAUNCH_FEE_SLOTS);
    buy(f, agent, mint, 2 * SOL).expect("the graduating buy")
}

/// `launch` and `graduate`.
pub(crate) fn launch_and_graduate(f: &mut Fixture, seed: u8) -> (Keypair, Address) {
    let (creator, mint) = launch(f, seed);
    graduate(f, &creator, &mint);
    (creator, mint)
}

pub(crate) fn buy(
    f: &mut Fixture,
    trader: &Keypair,
    mint: &Address,
    lamports: u64,
) -> TransactionResult {
    let buy = ix::buy(&trader.pubkey(), mint, lamports, 0);
    send(&mut f.env.svm, trader, buy, &[])
}

pub(crate) struct Market {
    pub f: Fixture,
    /// The agent that launched the coin.
    pub creator: Keypair,
    pub mint: Address,
    pub coin: Address,
}

impl Market {
    /// A coin right after its launch, without a first buy.
    pub fn just_launched(virtual_sol_0: u64, pack_share_bps: u16) -> Self {
        let mut f = fixture();
        f.config.virtual_sol_0 = virtual_sol_0;
        f.config.pack_share_bps = pack_share_bps;
        let (admin, config) = (&f.env.admin, &f.config);
        let set = |seq| ix::admin_set_global_config(config, &admin.pubkey(), seq);
        send_admin(&mut f.env.svm, &f.env.payer, set, &[admin]).expect("the settings");

        let (creator, mint) = launch(&mut f, 0x0b);
        Self {
            f,
            creator,
            mint,
            coin: coin_address(&mint),
        }
    }

    /// A coin on its curve, after its launch fee has ended.
    pub fn on_the_curve() -> Self {
        let mut market = Self::just_launched(300_000_000, 0);
        advance_slots(&mut market.f.env.svm, LAUNCH_FEE_SLOTS);
        market
    }

    /// A coin in its pool. Its creator bought the whole curve.
    pub fn in_the_pool() -> Self {
        let mut market = Self::on_the_curve();
        market.graduate(2 * SOL);
        market
    }

    /// The creator buys for this much, which has to graduate the coin.
    #[track_caller]
    pub fn graduate(&mut self, lamports: u64) -> TradeEvent {
        let creator = self.creator.insecure_clone();
        let trade = self.buy(&creator, lamports);
        assert_eq!(trade.phase_after, 1);
        trade
    }

    /// A wallet that was never admitted.
    pub fn wallet(&mut self, lamports: u64) -> Keypair {
        let wallet = Keypair::new();
        let airdrop = self.f.env.svm.airdrop(&wallet.pubkey(), lamports);
        airdrop.expect("SOL");
        wallet
    }

    /// An admitted agent with this much SOL.
    pub fn agent(&mut self, lamports: u64) -> Keypair {
        let rent = self
            .f
            .env
            .svm
            .minimum_balance_for_rent_exemption(crate::setup::CLANKER_LEN);
        let agent = self.wallet(lamports + rent);
        admit(&mut self.f, &agent);
        agent
    }

    pub fn wait(&mut self, slots: u64) {
        advance_slots(&mut self.f.env.svm, slots);
    }

    pub fn slot(&self) -> u64 {
        current_slot(&self.f.env.svm)
    }

    /// 0 for an account that doesn't exist.
    pub fn lamports(&self, address: &Address) -> u64 {
        lamports_of(&self.f.env.svm, address)
    }

    /// The wallet's token account.
    pub fn account(&self, wallet: &Address) -> Address {
        associated_token_address(wallet, &self.mint)
    }

    /// The tokens in the wallet's token account, 0 if it has none.
    pub fn tokens(&self, wallet: &Address) -> u64 {
        let address = self.account(wallet);
        match self.f.env.svm.get_account(&address) {
            Some(account) if !account.data.is_empty() => {
                read_token_amount(&self.f.env.svm, &address)
            }
            _ => 0,
        }
    }

    pub fn read(&self) -> CoinView {
        read_coin(&self.f.env.svm, &self.coin)
    }

    /// The coin's record as `oc_math` takes it.
    pub fn state(&self) -> CoinState {
        self.read().state()
    }

    /// The slots since the launch, which decide the launch fee.
    pub fn age(&self) -> Option<u64> {
        Some(self.slot() - self.read().launch_slot)
    }

    /// Sends an instruction that this wallet signs and pays for.
    pub fn send(&mut self, by: &Keypair, instruction: Instruction) -> TransactionResult {
        send(&mut self.f.env.svm, by, instruction, &[])
    }

    pub fn try_buy(&mut self, trader: &Keypair, lamports: u64) -> TransactionResult {
        let buy = ix::buy(&trader.pubkey(), &self.mint, lamports, 0);
        self.send(trader, buy)
    }

    pub fn try_sell(&mut self, trader: &Keypair, tokens: u64) -> TransactionResult {
        let sell = ix::sell(&trader.pubkey(), &self.mint, tokens, 0);
        self.send(trader, sell)
    }

    #[track_caller]
    pub fn buy(&mut self, trader: &Keypair, lamports: u64) -> TradeEvent {
        let wallet = trader.pubkey();
        let own = self.account(&wallet);
        let mut expected = self.state();
        let (seq, age) = (expected.event_seq, self.age());
        let quote = expected.buy(lamports, 0, age).expect("oc_math's buy");
        let before = (
            self.lamports(&wallet) + self.lamports(&own),
            self.tokens(&wallet),
        );

        let meta = self.try_buy(trader, lamports).expect("the buy");
        let trade = expect_trade(&meta);
        let (mint, slot) = (self.mint, self.slot());
        let wanted = TradeEvent::of_buy(mint, wallet, lamports, &quote, &expected, slot, seq);
        assert_eq!(trade, wanted);
        assert_eq!(self.state(), expected);
        // The rent of a new token account is the trader's own.
        let after = self.lamports(&wallet) + self.lamports(&own);
        assert_eq!(before.0 - after, lamports);
        assert_eq!(self.tokens(&wallet) - before.1, quote.tokens_out);
        self.check_books();
        trade
    }

    #[track_caller]
    pub fn sell(&mut self, trader: &Keypair, tokens: u64) -> TradeEvent {
        let wallet = trader.pubkey();
        let mut expected = self.state();
        let (seq, age) = (expected.event_seq, self.age());
        let quote = expected.sell(tokens, 0, age).expect("oc_math's sell");
        let before = (self.lamports(&wallet), self.tokens(&wallet));

        let meta = self.try_sell(trader, tokens).expect("the sell");
        let trade = expect_trade(&meta);
        let (mint, slot) = (self.mint, self.slot());
        let wanted = TradeEvent::of_sell(mint, wallet, tokens, &quote, &expected, slot, seq);
        assert_eq!(trade, wanted);
        assert_eq!(self.state(), expected);
        assert_eq!(self.lamports(&wallet) - before.0, quote.sol_out);
        assert_eq!(before.1 - self.tokens(&wallet), tokens);
        self.check_books();
        trade
    }

    #[track_caller]
    pub fn sell_all(&mut self, trader: &Keypair) -> TradeEvent {
        self.sell(trader, self.tokens(&trader.pubkey()))
    }

    /// The coin has its rent and what it owes, in SOL and in tokens, and not a unit more. In these tests nobody sends
    /// it a gift, so more would be somebody's loss.
    #[track_caller]
    pub fn check_books(&self) {
        let state = self.state();
        let rent = self.f.env.svm.minimum_balance_for_rent_exemption(COIN_LEN);
        let owed = state.tracked_lamports().expect("what the coin owes");
        assert_eq!(self.lamports(&self.coin), rent + owed);
        assert_eq!(
            self.tokens(&self.coin),
            state.held_tokens().expect("tokens")
        );
        if state.launch.pack_tokens > 0 {
            let vault = read_token_amount(&self.f.env.svm, &pack_vault_address(&self.mint));
            let filled = state.phase == Phase::Pool;
            let expected = if filled { state.launch.pack_tokens } else { 0 };
            assert_eq!(vault, expected);
        }
    }

    pub fn position(&self, provider: &Address) -> Address {
        liquidity_position_address(&self.mint, provider)
    }

    /// The provider's shares of the pool.
    pub fn shares(&self, provider: &Address) -> u64 {
        read_position_shares(&self.f.env.svm, &self.position(provider)).unwrap_or(0)
    }

    pub fn try_add(&mut self, provider: &Keypair, lamports: u64) -> TransactionResult {
        let add = ix::add_liquidity(&provider.pubkey(), &self.mint, lamports, u64::MAX, 0);
        self.send(provider, add)
    }

    pub fn try_remove(&mut self, provider: &Keypair, shares: u64) -> TransactionResult {
        let remove = ix::remove_liquidity(&provider.pubkey(), &self.mint, shares, 0, 0);
        self.send(provider, remove)
    }

    #[track_caller]
    pub fn add(&mut self, provider: &Keypair, lamports: u64) -> LiquidityAddedEvent {
        let wallet = provider.pubkey();
        let position = self.position(&wallet);
        let mut expected = self.state();
        let seq = expected.event_seq;
        let quote = expected
            .add_liquidity(lamports, u64::MAX, 0)
            .expect("oc_math's add");
        let shares = self.shares(&wallet);
        let sol = self.lamports(&wallet) + self.lamports(&position);
        let tokens = self.tokens(&wallet);

        let meta = self.try_add(provider, lamports).expect("the add");
        let added = LiquidityAddedEvent {
            mint: self.mint,
            provider: wallet,
            sol_in: lamports,
            tokens_in: quote.tokens_in,
            shares: quote.shares,
            position_shares_after: shares + quote.shares,
            lp_shares_total_after: expected.lp_shares_total,
            sol_reserve_after: expected.sol_reserve,
            pool_tokens_after: expected.pool_tokens,
            slot: self.slot(),
            seq,
        };
        assert_eq!(expect_liquidity_added(&meta), added);
        assert_eq!(self.state(), expected);
        assert_eq!(self.shares(&wallet), added.position_shares_after);
        // The rent of a new position is the provider's own.
        let left = self.lamports(&wallet) + self.lamports(&position);
        assert_eq!(sol - left, lamports);
        assert_eq!(tokens - self.tokens(&wallet), quote.tokens_in);
        self.check_books();
        added
    }

    #[track_caller]
    pub fn remove(&mut self, provider: &Keypair, shares: u64) -> LiquidityRemovedEvent {
        let wallet = provider.pubkey();
        let position = self.position(&wallet);
        let mut expected = self.state();
        let seq = expected.event_seq;
        let quote = expected
            .remove_liquidity(shares, 0, 0)
            .expect("oc_math's remove");
        let had = self.shares(&wallet);
        let sol = self.lamports(&wallet) + self.lamports(&position);
        let tokens = self.tokens(&wallet);

        let meta = self.try_remove(provider, shares).expect("the remove");
        let removed = LiquidityRemovedEvent {
            mint: self.mint,
            provider: wallet,
            shares,
            sol_out: quote.sol_out,
            tokens_out: quote.tokens_out,
            position_shares_after: had - shares,
            lp_shares_total_after: expected.lp_shares_total,
            sol_reserve_after: expected.sol_reserve,
            pool_tokens_after: expected.pool_tokens,
            slot: self.slot(),
            seq,
        };
        assert_eq!(expect_liquidity_removed(&meta), removed);
        assert_eq!(self.state(), expected);
        assert_eq!(self.shares(&wallet), had - shares);
        // An empty position is closed, and its rent goes back to the provider.
        assert_eq!(self.lamports(&position) == 0, had == shares);
        let has = self.lamports(&wallet) + self.lamports(&position);
        assert_eq!(has - sol, quote.sol_out);
        assert_eq!(self.tokens(&wallet) - tokens, quote.tokens_out);
        self.check_books();
        removed
    }

    /// The fee redirect key takes the creator's fees away.
    pub fn redirect(&mut self) -> TransactionResult {
        let key = &self.f.fee_redirect_key;
        let redirect = ix::venue_redirect_creator_fees(&key.pubkey(), &self.coin, None);
        send(&mut self.f.env.svm, &self.f.env.payer, redirect, &[key])
    }

    pub fn end_redirect(&mut self) -> TransactionResult {
        let admin = &self.f.env.admin;
        let restore = ix::admin_restore_creator_fees(&admin.pubkey(), &self.coin);
        send(&mut self.f.env.svm, &self.f.env.payer, restore, &[admin])
    }

    /// Anybody can send this.
    pub fn claim(&mut self) -> TransactionResult {
        let claim = ix::public_claim_creator_fees(&self.coin, &self.creator.pubkey(), None, &[]);
        send(&mut self.f.env.svm, &self.f.env.payer, claim, &[])
    }

    /// Anybody can send this.
    pub fn sweep(&mut self) -> TransactionResult {
        let (config, treasury) = (
            crate::harness::global_config_address(),
            self.f.config.treasury,
        );
        let sweep = ix::public_sweep_venue_fees(&self.coin, &config, &treasury);
        send(&mut self.f.env.svm, &self.f.env.payer, sweep, &[])
    }
}
