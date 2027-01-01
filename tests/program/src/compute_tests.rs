//! What the instructions cost in compute units, and how large a launch is.

use crate::card_tests::init_card_set;
use crate::gift_tests::{after_closing_the_token_account, first_claim_of_an_agent};
use crate::harness::send;
use crate::ix::{self, LaunchArgs};
use crate::launch_tests::{launch_args, launch_ix, launch_mint};
use crate::launch_vectors::{first_launchers, key};
use crate::market::{Market, MAINNET_VIRTUAL_SOL};
use crate::pack_tests::set_card_config;
use crate::setup::{admit, coin_address, fixture, Fixture};
use crate::valid_calls::{valid_call_of, Call};
use litesvm::types::TransactionResult;
use oc_math::{LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};
use solana_message::{v0, Hash, Message, VersionedMessage};

/// The table "What it costs" of `INTEGRATING.md`.
const COSTS: [(&str, u64); 21] = [
    ("a launch", 88_000),
    ("a launch with a first buy", 129_000),
    ("a launch with a first buy and a crew of 10", 142_000),
    ("a launch with the whole curve and a crew of 10", 155_000),
    ("a first buy in the pool", 44_000),
    (
        "a first pool buy by a wallet that was never admitted",
        45_000,
    ),
    ("a first buy on the curve", 52_000),
    ("a first buy that graduates the coin", 67_000),
    ("a sell in the pool", 20_000),
    ("a sell on the curve", 27_000),
    ("a first add", 27_000),
    ("a first add by a wallet that was never admitted", 28_000),
    ("a remove to a new token account", 41_000),
    ("public_claim_creator_fees", 8_000),
    ("a claim for a crew of 10", 28_000),
    ("public_sweep_venue_fees", 10_000),
    ("public_init_card_set", 88_000),
    ("agent_lock_card_nft", 68_000),
    ("a first claim of a card as tokens", 45_000),
    ("venue_claim_card_nft", 76_000),
    ("a redeem to a new token account", 51_000),
];

/// The first buy that takes the whole curve of a mainnet coin.
const WHOLE_CURVE: u64 = 85_863_999_048;

/// A venue whose coins cost what they do on mainnet. It sets 10% of every coin aside for card packs.
fn venue() -> Fixture {
    let mut f = fixture();
    f.config.virtual_sol_0 = MAINNET_VIRTUAL_SOL;
    set_card_config(&mut f, 1_000, &Keypair::new(), &Keypair::new());
    f
}

/// The agent's first launch.
fn launch(f: &mut Fixture, agent: &Keypair, args: &LaunchArgs) -> TransactionResult {
    let airdrop = f.env.svm.airdrop(&agent.pubkey(), 100 * SOL);
    airdrop.expect("SOL");
    admit(f, agent);
    let launch = launch_ix(&agent.pubkey(), &f.launch_key.pubkey(), 0, args);
    send(&mut f.env.svm, agent, launch, &[&f.launch_key])
}

/// The wallets of a crew of ten.
fn crew_of_ten(lead: &Address) -> Vec<Address> {
    let others = (91..100).map(|seed| key(seed).pubkey());
    [*lead].into_iter().chain(others).collect()
}

fn with_crew(args: LaunchArgs, lead: &Address) -> LaunchArgs {
    let wallets = crew_of_ten(lead).into_iter();
    LaunchArgs {
        crew: Some(wallets.map(|wallet| (wallet, 1_000)).collect()),
        ..args
    }
}

/// The agent's first coin after its launch window, on the curve or in its pool, with mainnet's numbers.
fn market(creator: Keypair, in_the_pool: bool) -> Market {
    let mut f = venue();
    launch(&mut f, &creator, &launch_args(0, 0)).expect("the launch");
    let mint = launch_mint(&creator.pubkey(), 0);
    let coin = coin_address(&mint);
    let mut market = Market {
        f,
        creator,
        mint,
        coin,
    };
    market.wait(LAUNCH_FEE_SLOTS);
    if in_the_pool {
        market.graduate(90 * SOL);
    }
    market
}

fn first_buy(mut market: Market, lamports: u64) -> TransactionResult {
    let buyer = market.agent(200 * SOL);
    market.try_buy(&buyer, lamports)
}

fn sell(mut market: Market) -> TransactionResult {
    let holder = market.agent(2 * SOL);
    let tokens = market.buy(&holder, SOL).tokens;
    market.try_sell(&holder, tokens)
}

fn first_add(mut market: Market, admitted: bool) -> TransactionResult {
    let provider = if admitted {
        market.agent(2 * SOL)
    } else {
        market.wallet(2 * SOL)
    };
    market.buy(&provider, SOL);
    market.try_add(&provider, SOL / 10)
}

fn claim_for_a_crew_of_ten(lead: &Keypair) -> TransactionResult {
    let mut f = venue();
    let args = with_crew(launch_args(SOL, 0), &lead.pubkey());
    launch(&mut f, lead, &args).expect("the launch");
    let wallets = crew_of_ten(&lead.pubkey());
    for wallet in &wallets {
        f.env.svm.airdrop(wallet, SOL).expect("SOL");
    }
    let mint = launch_mint(&lead.pubkey(), 0);
    let (coin, record) = (coin_address(&mint), ix::crew_address(&mint));
    let claim = ix::public_claim_creator_fees(&coin, &lead.pubkey(), Some(&record), &wallets);
    send(&mut f.env.svm, &f.env.payer, claim, &[])
}

fn new_card_set(creator: &Keypair) -> TransactionResult {
    let mut f = venue();
    launch(&mut f, creator, &launch_args(WHOLE_CURVE, 0)).expect("the launch");
    Ok(init_card_set(&mut f, &launch_mint(&creator.pubkey(), 0)))
}

/// A lock or a claim of an Uncommon with "1st Ed", which costs the most of all cards.
fn dearest_card(mut call: Call) -> TransactionResult {
    call.instruction.data[8..10].copy_from_slice(&[1, 1]); // the rarity and "1st Ed"
    call.run()
}

/// The units of the call that a row of the table names, for the first coin of the agent with this seed. Other wallets are new
/// ones each time, but for the rest of a crew.
fn cost_of(row: &str, seed: u8) -> u64 {
    let agent = key(seed);
    let coin = |in_the_pool| market(key(seed), in_the_pool);
    let call = |instruction| valid_call_of(seed, instruction);
    let launch_with = |args: LaunchArgs| launch(&mut venue(), &agent, &args);
    let crew_with = |lamports| launch_with(with_crew(launch_args(lamports, 0), &agent.pubkey()));
    let result = match row {
        "a launch" => launch_with(launch_args(0, 0)),
        "a launch with a first buy" => launch_with(launch_args(SOL, 0)),
        "a launch with a first buy and a crew of 10" => crew_with(SOL),
        "a launch with the whole curve and a crew of 10" => crew_with(WHOLE_CURVE),
        "a first buy in the pool" => first_buy(coin(true), SOL),
        "a first pool buy by a wallet that was never admitted" => {
            let mut market = coin(true);
            let buyer = market.wallet(2 * SOL);
            market.try_buy(&buyer, SOL)
        }
        "a first buy on the curve" => first_buy(coin(false), SOL),
        "a first buy that graduates the coin" => first_buy(coin(false), 90 * SOL),
        "a sell in the pool" => sell(coin(true)),
        "a sell on the curve" => sell(coin(false)),
        "a first add" => first_add(coin(true), true),
        "a first add by a wallet that was never admitted" => first_add(coin(true), false),
        "a remove to a new token account" => {
            after_closing_the_token_account(call("agent_remove_liquidity"), 2).run()
        }
        "a claim for a crew of 10" => claim_for_a_crew_of_ten(&agent),
        "public_init_card_set" => new_card_set(&agent),
        "a first claim of a card as tokens" => {
            first_claim_of_an_agent(call("venue_claim_card_tokens"), seed.into()).run()
        }
        "a redeem to a new token account" => {
            after_closing_the_token_account(call("public_redeem_card_nft"), 1).run()
        }
        "agent_lock_card_nft" | "venue_claim_card_nft" => dearest_card(call(row)),
        instruction => call(instruction).run(),
    };
    result.expect(row).compute_units_consumed
}

/// The page rounds up to full thousands and tells integrators to leave room, so a tenth more or less is no reason to change it.
/// It gives the cost for addresses that the programs find after few tries. A coin or a wallet can need many, so only the
/// cheapest of all agents counts.
#[test]
fn every_instruction_costs_about_what_the_page_for_integrators_says() {
    let mut wrong = Vec::new();
    for (row, says) in COSTS {
        let costs = first_launchers().map(|seed| cost_of(row, seed));
        let least = costs.min().expect("an agent");
        if least > says + says / 10 || least.next_multiple_of(1_000) < says - says / 10 {
            wrong.push(format!(
                "{row}: {least} for the cheapest agent, the page says {says}"
            ));
        }
    }
    assert!(
        wrong.is_empty(),
        "Even for the agent in launch_vectors.rs whose first coin is the cheapest, these don't cost what the page says. If you \
         have changed only the program's address, that is about the new address, not about the programs: make another one. \
         {wrong:#?}"
    );
}

/// A transaction has at most 1,232 bytes. With the instructions for the compute limit and the priority fee, a launch with a
/// crew of 10 fits if its name and ticker have at most 33 bytes together, or 31 in a version 0 transaction.
#[test]
fn a_launch_with_a_crew_of_ten_fits_into_a_transaction() {
    let compute_budget = |data: &[u8]| {
        let program = solana_sdk_ids::compute_budget::id();
        Instruction::new_with_bytes(program, data, vec![])
    };
    let limit = [&[2][..], &200_000u32.to_le_bytes()].concat();
    let price = [&[3][..], &1_000u64.to_le_bytes()].concat();
    let (lead, launch_key) = (key(200).pubkey(), Address::new_unique());
    let sizes = |name_and_ticker: usize| {
        let mut args = launch_args(SOL, 1);
        args.ticker = "T".to_string();
        args.name = "N".repeat(name_and_ticker - 1);
        let launch = launch_ix(&lead, &launch_key, 0, &with_crew(args, &lead));
        let instructions = [compute_budget(&limit), compute_budget(&price), launch];
        let legacy = Message::new(&instructions, Some(&lead));
        let v0 = v0::Message::try_compile(&lead, &instructions, &[], Hash::default());
        let messages = [
            VersionedMessage::Legacy(legacy),
            VersionedMessage::V0(v0.expect("a message")),
        ];
        // The lead and the launch key sign.
        messages.map(|message| 1 + 2 * 64 + message.serialize().len())
    };
    let fits = |name_and_ticker| sizes(name_and_ticker).map(|size| size <= 1_232);
    assert_eq!(fits(31), [true, true]);
    assert_eq!(fits(32), [true, false]);
    assert_eq!(fits(33), [true, false]);
    assert_eq!(fits(34), [false, false]);
}
