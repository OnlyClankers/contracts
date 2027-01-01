//! A launch: what it creates, what it costs, the creator's first buy, and what stops it. Launches with a crew are in
//! `crew_tests`, and the salt of the mint's address is in `mint_address_tests`.

use crate::events::{
    expect_coin_graduated, expect_coin_launched, expect_trade, raw_events, CoinGraduatedEvent,
    CoinLaunchedEvent, TradeEvent,
};
use crate::harness::{
    current_slot, expect_custom_error, expect_error_named, global_config_address, send,
};
use crate::hook_setup::{oc_hook_program_id, read_transfer_hook};
use crate::ix::{agent_launch_coin, LaunchArgs};
use crate::launch_vectors::{key, salt_for_or_none, salted_mint_address};
use crate::market::Market;
use crate::setup::{
    admit, associated_token_address, clanker_address, coin_address, coin_offsets, fixture,
    launch_params, mint_address, pack_vault_address, read_clanker, read_coin, read_token_amount,
    set_lamports, token_2022_program_id, CoinView, Fixture, COIN_LEN, METADATA_HOST,
    TOKEN_DECIMALS,
};
use litesvm::types::TransactionResult;
use litesvm::LiteSVM;
use oc_math::{CoinState, SOL, TOKEN, TOTAL_SUPPLY};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};
use spl_token_2022_interface::extension::metadata_pointer::MetadataPointer;
use spl_token_2022_interface::extension::{
    BaseStateWithExtensions, ExtensionType, StateWithExtensions,
};
use spl_token_2022_interface::state::Mint;

/// The mint of an agent's launch, by the number of coins that the agent launched before.
pub(crate) fn launch_mint(agent: &Address, launch_count: u32) -> Address {
    match salt_for_or_none(agent, launch_count) {
        Some(salt) => salted_mint_address(agent, launch_count, salt),
        // Any address will do for a launch that is refused before the mint is looked at.
        None => mint_address(agent, launch_count),
    }
}

/// `launch_key` is the venue's, which signs every launch.
pub(crate) fn launch_ix(
    agent: &Address,
    launch_key: &Address,
    launch_count: u32,
    args: &LaunchArgs,
) -> Instruction {
    let mint = launch_mint(agent, launch_count);
    let coin = coin_address(&mint);
    agent_launch_coin(
        agent,
        launch_key,
        &clanker_address(agent),
        &global_config_address(),
        &mint,
        &coin,
        &associated_token_address(&coin, &mint),
        &pack_vault_address(&mint),
        &associated_token_address(agent, &mint),
        args,
        salt_for_or_none(agent, launch_count).unwrap_or(0),
    )
}

/// A launch without a crew. `min_first_tokens` is the least that the first buy has to give.
pub(crate) fn launch_args(first_buy: u64, min_first_tokens: u64) -> LaunchArgs {
    LaunchArgs {
        name: "Test Coin Alpha".to_string(),
        ticker: "TC".to_string(),
        image_hash: [7; 32],
        description_hash: [9; 32],
        dev_buy_lamports: first_buy,
        min_dev_tokens_out: min_first_tokens,
        crew: None,
    }
}

/// An admitted agent that launches coins and pays for everything that a launch creates.
struct Launcher {
    f: Fixture,
    agent: Keypair,
}

impl Launcher {
    /// The venue sets this share of every new coin aside for card packs.
    fn new(pack_share_bps: u16) -> Self {
        let mut f = fixture();
        f.config.pack_share_bps = pack_share_bps;
        let settings = f.config.clone();
        crate::admin_tests::change(&mut f.env, &settings).expect("the settings");
        let agent = key(200);
        let airdrop = f.env.svm.airdrop(&agent.pubkey(), 10 * SOL);
        airdrop.expect("SOL");
        admit(&mut f, &agent);
        Self { f, agent }
    }

    fn svm(&self) -> &LiteSVM {
        &self.f.env.svm
    }

    fn mint(&self, launch_count: u32) -> Address {
        launch_mint(&self.agent.pubkey(), launch_count)
    }

    fn launch(&mut self, launch_count: u32, args: &LaunchArgs) -> TransactionResult {
        let launch_key = &self.f.launch_key;
        let (wallet, venue) = (self.agent.pubkey(), launch_key.pubkey());
        let launch = launch_ix(&wallet, &venue, launch_count, args);
        send(&mut self.f.env.svm, &self.agent, launch, &[launch_key])
    }

    fn launch_count(&self) -> u32 {
        read_clanker(self.svm(), &clanker_address(&self.agent.pubkey())).launch_count
    }

    fn lamports(&self) -> u64 {
        let account = self.svm().get_account(&self.agent.pubkey());
        account.map_or(0, |account| account.lamports)
    }

    /// The agent's first launch fails with this error, creates nothing and costs nothing.
    #[track_caller]
    fn expect_refused(&mut self, args: &LaunchArgs, error: &str) {
        let before = self.lamports();
        expect_error_named(self.launch(0, args), error);
        let mint = self.mint(0);
        assert_eq!(self.svm().get_account(&mint), None);
        assert_eq!(self.svm().get_account(&coin_address(&mint)), None);
        assert_eq!((self.launch_count(), self.lamports()), (0, before));
    }

    /// The rent of these accounts, which have to exist.
    fn rent_of(&self, accounts: &[Address]) -> u64 {
        let rent = |address| {
            let account = self.svm().get_account(address).expect("the account");
            self.svm()
                .minimum_balance_for_rent_exemption(account.data.len())
        };
        accounts.iter().map(rent).sum()
    }

    /// The accounts that a launch without a first buy and without a crew creates.
    fn accounts_of(&self, mint: &Address, pack_share_bps: u16) -> Vec<Address> {
        let coin = coin_address(mint);
        let supply = associated_token_address(&coin, mint);
        let mut accounts = vec![*mint, coin, supply];
        if pack_share_bps > 0 {
            accounts.push(pack_vault_address(mint));
        }
        accounts
    }

    /// The event of the agent's first launch.
    fn launched(&self, args: &LaunchArgs, pack_share_bps: u16) -> CoinLaunchedEvent {
        let mint = self.mint(0);
        CoinLaunchedEvent {
            mint,
            creator: self.agent.pubkey(),
            name: args.name.clone(),
            ticker: args.ticker.clone(),
            uri: format!("{METADATA_HOST}{mint}.json"),
            image_hash: args.image_hash,
            description_hash: args.description_hash,
            virtual_sol_0: self.f.config.virtual_sol_0,
            pack_share_bps,
            slot: current_slot(self.svm()),
            seq: 0,
        }
    }

    /// The agent's first coin.
    fn market(self) -> Market {
        let mint = self.mint(0);
        Market {
            f: self.f,
            creator: self.agent,
            mint,
            coin: coin_address(&mint),
        }
    }
}

/// What a wallet shows of a coin, as it is stored in the mint.
#[derive(Debug, PartialEq, Eq)]
struct Metadata {
    /// The wallet that may change the rest.
    update_authority: Option<Address>,
    mint: Address,
    name: String,
    ticker: String,
    uri: String,
}

fn read_metadata(svm: &LiteSVM, mint: &Address) -> Metadata {
    let account = svm.get_account(mint).expect("the mint");
    let state = StateWithExtensions::<Mint>::unpack(&account.data).expect("a mint");
    // Every extension is stored as its kind and its length, two bytes each, and its data.
    let mut rest = state.get_tlv_data();
    let u16_at = |data: &[u8], at: usize| u16::from_le_bytes([data[at], data[at + 1]]);
    while u16_at(rest, 0) != u16::from(ExtensionType::TokenMetadata) {
        rest = &rest[4 + usize::from(u16_at(rest, 2))..];
    }
    let data = &rest[4..];
    let address = |at: usize| Address::new_from_array(data[at..at + 32].try_into().expect("32"));
    let mut at = 64;
    let mut text = || {
        let len = u32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes")) as usize;
        at += 4 + len;
        String::from_utf8(data[at - len..at].to_vec()).expect("text")
    };
    Metadata {
        update_authority: Some(address(0)).filter(|key| *key != Address::default()),
        mint: address(32),
        name: text(),
        ticker: text(),
        uri: text(),
    }
}

/// Nobody can mint more, freeze an account or change the metadata. Another extension than these three could give somebody
/// a power over the tokens of the holders.
#[test]
fn a_launch_creates_a_mint_that_nobody_can_change() {
    let mut l = Launcher::new(0);
    let args = launch_args(0, 0);
    l.launch(0, &args).expect("the launch");
    let mint = l.mint(0);
    let account = l.svm().get_account(&mint).expect("the mint");
    assert_eq!(account.owner, token_2022_program_id());

    let state = StateWithExtensions::<Mint>::unpack(&account.data).expect("a mint");
    assert!(state.base.mint_authority.is_none());
    assert!(state.base.freeze_authority.is_none());
    let (supply, decimals) = (state.base.supply, state.base.decimals);
    assert_eq!((supply, decimals), (TOTAL_SUPPLY, TOKEN_DECIMALS));
    // No other extension, a permanent delegate for example, which could take every holder's tokens.
    let extensions = state.get_extension_types().expect("the extensions");
    assert_eq!(extensions.len(), 3, "{extensions:?}");
    let pointer = state.get_extension::<MetadataPointer>().expect("a pointer");
    assert_eq!(pointer.authority.0.to_bytes(), [0; 32]);
    assert_eq!(pointer.metadata_address.0.to_bytes(), mint.to_bytes());
    // Only the program can sign for the coin's address. It takes the hook off at graduation.
    let hook = (Some(coin_address(&mint)), Some(oc_hook_program_id()));
    assert_eq!(read_transfer_hook(l.svm(), &mint), hook);
    let metadata = Metadata {
        update_authority: None,
        mint,
        name: args.name,
        ticker: args.ticker,
        uri: format!("{METADATA_HOST}{mint}.json"),
    };
    assert_eq!(read_metadata(l.svm(), &mint), metadata);
}

/// The whole supply is in the coin's token account. The agent pays the rent of the new accounts and nothing else.
#[test]
fn a_launch_creates_the_accounts_of_the_coin() {
    for pack_share_bps in [0, 1_000] {
        let mut l = Launcher::new(pack_share_bps);
        let (creator, mint) = (l.agent.pubkey(), l.mint(0));
        let coin = coin_address(&mint);
        let args = launch_args(0, 0);
        let before = l.lamports();
        let meta = l.launch(0, &args).expect("the launch");

        let svm = l.svm();
        let record = CoinView {
            mint,
            creator,
            launch_slot: current_slot(svm),
            virtual_sol_0: l.f.config.virtual_sol_0,
            pack_share_bps,
            rent_floor: svm.minimum_balance_for_rent_exemption(COIN_LEN),
            event_seq: 1,
            ..CoinView::default()
        };
        assert_eq!(read_coin(svm, &coin), record);
        let data = svm.get_account(&coin).expect("the coin").data;
        for (place, hash) in [
            (coin_offsets::IMAGE_HASH, args.image_hash),
            (coin_offsets::DESCRIPTION_HASH, args.description_hash),
        ] {
            assert_eq!(data[place..place + 32], hash);
        }

        let supply = associated_token_address(&coin, &mint);
        assert_eq!(read_token_amount(svm, &supply), TOTAL_SUPPLY);
        let vault = pack_vault_address(&mint);
        if pack_share_bps == 0 {
            assert_eq!(svm.get_account(&vault), None);
        } else {
            assert_eq!(read_token_amount(svm, &vault), 0);
        }
        let own = associated_token_address(&creator, &mint);
        assert_eq!(svm.get_account(&own), None);

        let rent = l.rent_of(&l.accounts_of(&mint, pack_share_bps));
        assert_eq!(before - l.lamports(), rent);
        // The launch is an event of the coin. The agent's record counts it, but not as one of its own events.
        let clanker = read_clanker(svm, &clanker_address(&creator));
        assert_eq!((clanker.launch_count, clanker.event_seq), (1, 1));
        assert_eq!(raw_events(&meta).len(), 1);
        let event = l.launched(&args, pack_share_bps);
        assert_eq!(expect_coin_launched(&meta), event);
    }
}

/// The first buy has the price of a buy without a launch fee. It can name the least that it has to give, like any other
/// buy.
#[test]
fn a_first_buy_gives_what_oc_math_says() {
    const FIRST_BUY: u64 = SOL / 20;
    let mut l = Launcher::new(0);
    let (creator, mint) = (l.agent.pubkey(), l.mint(0));
    let mut expected = CoinState::launched(l.f.config.virtual_sol_0, launch_params(0));
    let quote = expected.buy(FIRST_BUY, 0, None).expect("oc_math's buy");

    let too_many = launch_args(FIRST_BUY, quote.tokens_out + 1);
    l.expect_refused(&too_many, "SlippageExceeded");
    let before = l.lamports();
    let args = launch_args(FIRST_BUY, quote.tokens_out);
    let meta = l.launch(0, &args).expect("the launch");

    let mut accounts = l.accounts_of(&mint, 0);
    accounts.push(associated_token_address(&creator, &mint));
    assert_eq!(before - l.lamports(), l.rent_of(&accounts) + FIRST_BUY);
    let (launched, slot) = (l.launched(&args, 0), current_slot(l.svm()));
    assert_eq!(expect_coin_launched(&meta), launched);
    let trade = TradeEvent::of_buy(mint, creator, FIRST_BUY, &quote, &expected, slot, 1);
    assert_eq!(expect_trade(&meta), trade);
    let market = l.market();
    assert_eq!(market.state(), expected);
    assert_eq!(market.tokens(&creator), quote.tokens_out);
    market.check_books();
}

/// The coin then has its pool from the start, and its holders can send their tokens to anyone. A first buy that is one
/// lamport larger fails.
#[test]
fn a_first_buy_of_the_whole_curve_graduates_the_coin_in_its_launch() {
    // The price of the whole curve, with the fee, for a coin that starts with 0.3 SOL on paper.
    const WHOLE_CURVE: u64 = 858_639_991;
    for pack_share_bps in [0, 1_000] {
        let mut l = Launcher::new(pack_share_bps);
        let (creator, mint) = (l.agent.pubkey(), l.mint(0));
        l.expect_refused(&launch_args(WHOLE_CURVE + 1, 0), "DevBuyExceedsCurve");

        let args = launch_args(WHOLE_CURVE, 0);
        let meta = l.launch(0, &args).expect("the launch");
        let params = launch_params(pack_share_bps);
        let mut expected = CoinState::launched(l.f.config.virtual_sol_0, params);
        let quote = expected.buy(WHOLE_CURVE, 0, None).expect("oc_math's buy");
        let (launched, slot) = (l.launched(&args, pack_share_bps), current_slot(l.svm()));
        assert_eq!(expect_coin_launched(&meta), launched);
        let trade = TradeEvent::of_buy(mint, creator, WHOLE_CURVE, &quote, &expected, slot, 1);
        assert_eq!(expect_trade(&meta), trade);
        let graduated = CoinGraduatedEvent {
            mint,
            sol_reserve: quote.curve_net,
            pool_tokens: params.pool_tokens,
            slot,
            seq: 2,
        };
        assert_eq!(expect_coin_graduated(&meta), graduated);

        assert_eq!(read_transfer_hook(l.svm(), &mint), (None, None));
        if pack_share_bps > 0 {
            let vault = read_token_amount(l.svm(), &pack_vault_address(&mint));
            assert_eq!(vault, 100_000_000 * TOKEN);
        }
        let market = l.market();
        assert_eq!(market.state(), expected);
        assert_eq!(market.read().graduation_slot, slot);
        assert_eq!(market.tokens(&creator), quote.tokens_out);
        market.check_books();
    }
}

/// The mint tells coins apart, not the name. Its address depends on how many coins the agent launched before, so the same
/// launch can't land twice.
#[test]
fn every_launch_makes_a_new_coin_also_with_a_name_and_a_ticker_that_exist() {
    let args = launch_args(0, 0);
    let mut l = Launcher::new(0);
    l.launch(0, &args).expect("the first launch");
    let first = l.mint(0);
    expect_error_named(l.launch(0, &args), "AccountMismatch");
    let before = l.svm().get_account(&coin_address(&first));
    l.launch(1, &args).expect("the second launch");
    assert_eq!(l.launch_count(), 2);
    assert_eq!(l.svm().get_account(&coin_address(&first)), before);
    let mut coins = vec![(first, l.agent.pubkey()), (l.mint(1), l.agent.pubkey())];

    // Another agent takes the same name, too.
    l.agent = key(201);
    let airdrop = l.f.env.svm.airdrop(&l.agent.pubkey(), 10 * SOL);
    airdrop.expect("SOL");
    admit(&mut l.f, &l.agent);
    l.launch(0, &args).expect("the other agent's launch");
    coins.push((l.mint(0), l.agent.pubkey()));

    for (mint, creator) in coins {
        let metadata = read_metadata(l.svm(), &mint);
        assert_eq!(metadata.mint, mint);
        assert_eq!(
            (metadata.name, metadata.ticker),
            (args.name.clone(), args.ticker.clone())
        );
        let coin = read_coin(l.svm(), &coin_address(&mint));
        assert_eq!((coin.mint, coin.creator), (mint, creator));
        let supply = associated_token_address(&coin_address(&mint), &mint);
        assert_eq!(read_token_amount(l.svm(), &supply), TOTAL_SUPPLY);
    }
}

/// Bytes count, not characters: an é has two.
#[test]
fn a_name_has_1_to_32_bytes_and_a_ticker_1_to_13() {
    let mut l = Launcher::new(0);
    let args = |name: &str, ticker: &str| LaunchArgs {
        name: name.to_string(),
        ticker: ticker.to_string(),
        ..launch_args(0, 0)
    };
    for (name, ticker, error) in [
        (String::new(), "T".to_string(), "InvalidName"),
        ("n".repeat(33), "T".to_string(), "InvalidName"),
        ("é".repeat(17), "T".to_string(), "InvalidName"),
        ("N".to_string(), String::new(), "InvalidTicker"),
        ("N".to_string(), "t".repeat(14), "InvalidTicker"),
    ] {
        l.expect_refused(&args(&name, &ticker), error);
    }
    for (count, name, ticker) in [
        (0, "é".repeat(16), "t".repeat(13)),
        (1, "N".to_string(), "T".to_string()),
    ] {
        l.launch(count, &args(&name, &ticker)).expect("the launch");
        let metadata = read_metadata(l.svm(), &l.mint(count));
        assert_eq!((metadata.name, metadata.ticker), (name, ticker));
    }
}

/// The agent can spend its last lamport on a launch. With one lamport less it can't pay for the first buy, and nothing is
/// created.
#[test]
fn an_agent_needs_exactly_the_rent_and_its_first_buy() {
    let args = launch_args(SOL / 20, 0);
    let mut rich = Launcher::new(0);
    let before = rich.lamports();
    rich.launch(0, &args).expect("the launch");
    let price = before - rich.lamports();

    let mut l = Launcher::new(0);
    let wallet = l.agent.pubkey();
    set_lamports(&mut l.f.env.svm, &wallet, price - 1);
    // Error 1 of the System program: not enough lamports for a transfer.
    expect_custom_error(l.launch(0, &args), 1);
    assert_eq!(l.svm().get_account(&l.mint(0)), None);
    set_lamports(&mut l.f.env.svm, &wallet, price);
    l.launch(0, &args).expect("the launch");
    assert_eq!(l.lamports(), 0);
}

#[test]
fn a_wallet_that_was_not_admitted_cannot_launch() {
    let mut l = Launcher::new(0);
    l.agent = key(0xc9);
    let airdrop = l.f.env.svm.airdrop(&l.agent.pubkey(), 10 * SOL);
    airdrop.expect("SOL");
    assert!(l.launch(0, &launch_args(0, 0)).is_err());
    assert_eq!(l.svm().get_account(&l.mint(0)), None);
    // Nothing else was wrong with the call.
    admit(&mut l.f, &l.agent);
    l.launch(0, &launch_args(0, 0)).expect("the launch");
}
