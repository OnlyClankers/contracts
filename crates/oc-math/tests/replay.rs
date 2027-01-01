//! Replays `data/trades.json`, which a separate implementation of the same rules produced, and
//! compares every result, every refusal and the whole state after every step.

use std::collections::BTreeMap;

use oc_math::*;
use serde_json::{Map, Value};

/// Builds a JSON object from fields of a struct. The file holds every number as a string.
macro_rules! fields {
    ($from:expr, $($name:ident)+) => {{
        let mut object = Map::new();
        $(object.insert(stringify!($name).into(), text(u64::from($from.$name)));)+
        object
    }};
}

fn text(number: u64) -> Value {
    Value::String(number.to_string())
}

fn number(object: &Value, key: &str) -> u64 {
    object[key].as_str().unwrap().parse().unwrap()
}

fn numbers(object: &Value, key: &str) -> Vec<u64> {
    let list = object[key].as_array().unwrap();
    list.iter()
        .map(|item| item.as_str().unwrap().parse().unwrap())
        .collect()
}

fn texts(numbers: &[u64]) -> Value {
    numbers.iter().map(|&number| text(number)).collect()
}

/// The file has the names of the crate's errors.
fn error_name(error: MathError) -> String {
    format!("{error:?}")
}

fn name<'a>(object: &'a Value, key: &str) -> &'a str {
    object[key].as_str().unwrap()
}

/// The members that share a coin's creator fees.
struct Crew {
    shares_bps: Vec<u16>,
    /// What each member has received since the launch or the last redirect.
    paid: Vec<u64>,
}

impl Crew {
    fn new(shares_bps: Vec<u16>) -> Self {
        let paid = vec![0; shares_bps.len()];
        Self { shares_bps, paid }
    }

    /// What each member is owed: its share of all fees so far, less what it has received.
    fn owed(&self, creator_fees: u64) -> Vec<u64> {
        let fees = creator_fees + self.paid.iter().sum::<u64>();
        let members = self.shares_bps.iter().zip(&self.paid);
        members
            .map(|(&share_bps, paid)| crew_payment(fees, share_bps).unwrap() - paid)
            .collect()
    }

    /// Pays every member that can be paid all that it is owed.
    fn claim(&mut self, coin: &mut CoinState, can_receive: &[bool]) -> Result<Vec<u64>, String> {
        let mut payments = self.owed(coin.creator_fees);
        for (payment, can) in payments.iter_mut().zip(can_receive) {
            *payment *= u64::from(*can);
        }
        let total = payments.iter().sum();
        if total == 0 {
            return Err("NothingToPay".into());
        }
        coin.claim_creator_fees(total).map_err(error_name)?;
        for (paid, payment) in self.paid.iter_mut().zip(&payments) {
            *paid += payment;
        }
        Ok(payments)
    }
}

/// One coin and the wallets that trade it. The keys are the file's: agents from "0", and "-1" for
/// any other wallet.
struct Case {
    coin: CoinState,
    crew: Option<Crew>,
    balances: BTreeMap<String, u64>,
    positions: BTreeMap<String, u64>,
}

impl Case {
    fn new(case: &Value) -> Self {
        let params = &case["params"];
        let pack_share_bps = match params.get("pack_share_bps") {
            Some(_) => number(params, "pack_share_bps") as u16,
            None => 0,
        };
        let launch = launch_params(pack_share_bps).unwrap();
        let crew = params.get("crew_shares_bps").map(|_| {
            let shares = numbers(params, "crew_shares_bps");
            Crew::new(shares.into_iter().map(|share| share as u16).collect())
        });
        let mut coin = CoinState::launched(number(params, "virtual_sol_0"), launch);
        // A launch with a crew has one event more.
        coin.event_seq += u64::from(crew.is_some());
        let agents = 0..number(case, "agents");
        Self {
            coin,
            crew,
            balances: agents.map(|agent| (agent.to_string(), 0)).collect(),
            positions: BTreeMap::new(),
        }
    }

    /// The step's result, or the name of the error.
    fn play(&mut self, step: &Value) -> Result<Map<String, Value>, String> {
        let amount = |key| number(step, key);
        let agent = || name(step, "agent").to_owned();
        let coin = &mut self.coin;
        match name(step, "op") {
            op @ ("buy" | "first_buy") => {
                // The creator's buy inside the launch pays no launch fee.
                let slot_age = (op == "buy").then(|| amount("slot_age"));
                let quote = coin
                    .buy(amount("sol_in"), amount("min_out"), slot_age)
                    .map_err(error_name)?;
                *self.balances.get_mut(&agent()).unwrap() += quote.tokens_out;
                Ok(
                    fields!(quote, curve_tokens curve_gross curve_fee curve_launch_fee curve_net
                    curve_venue_fee curve_creator_fee curve_redirected_fee
                    pool_tokens pool_gross pool_fee pool_launch_fee pool_net
                    pool_venue_fee pool_creator_fee pool_redirected_fee pool_lp_fee
                    tokens_out graduates graduation_sol_reserve drip_lamports),
                )
            }
            "sell" => {
                let tokens_in = amount("tokens_in");
                let balance = self.balances.get_mut(&agent()).unwrap();
                if tokens_in > *balance {
                    return Err("InsufficientTokens".into());
                }
                let quote = coin
                    .sell(tokens_in, amount("min_out"), Some(amount("slot_age")))
                    .map_err(error_name)?;
                *balance -= tokens_in;
                Ok(fields!(quote, sol_gross fee launch_fee sol_out
                    venue_fee creator_fee redirected_fee lp_token_fee))
            }
            "add_liquidity" => {
                let sol_in = amount("sol_in");
                let balance = self.balances.get_mut(&agent()).unwrap();
                let mut after = *coin;
                let quote = after
                    .add_liquidity(sol_in, amount("max_tokens_in"), amount("min_shares_out"))
                    .map_err(error_name)?;
                if quote.tokens_in > *balance {
                    return Err("InsufficientTokens".into());
                }
                *coin = after;
                *balance -= quote.tokens_in;
                *self.positions.entry(agent()).or_default() += quote.shares;
                let mut result = fields!(quote, tokens_in shares);
                result.insert("sol_in".into(), text(sol_in));
                Ok(result)
            }
            "remove_liquidity" => {
                let shares = amount("shares");
                let position = self.positions.entry(agent()).or_default();
                if shares > *position {
                    return Err("InsufficientShares".into());
                }
                let quote = coin
                    .remove_liquidity(shares, amount("min_sol_out"), amount("min_tokens_out"))
                    .map_err(error_name)?;
                *position -= shares;
                *self.balances.get_mut(&agent()).unwrap() += quote.tokens_out;
                let mut result = fields!(quote, sol_out tokens_out);
                result.insert("shares".into(), text(shares));
                Ok(result)
            }
            "claim_crew_fees" => {
                let crew = self.crew.as_mut().unwrap();
                let can_receive = match step.get("can_receive") {
                    Some(_) => numbers(step, "can_receive"),
                    None => vec![1; crew.paid.len()],
                };
                let can_receive: Vec<bool> = can_receive.iter().map(|&can| can == 1).collect();
                let paid = crew.claim(coin, &can_receive)?;
                Ok(Map::from_iter([("paid".into(), texts(&paid))]))
            }
            // The program refuses to start or to end a redirect twice. The math has no such rule.
            "redirect" if coin.fees_to_pool => Err("AlreadyRedirected".into()),
            "redirect" => {
                let moved = coin.redirect_creator_fees().map_err(error_name)?;
                if let Some(crew) = &mut self.crew {
                    *crew = Crew::new(crew.shares_bps.clone());
                }
                Ok(Map::from_iter([("amount".into(), text(moved))]))
            }
            "restore" if !coin.fees_to_pool => Err("NotRedirected".into()),
            "restore" => {
                coin.fees_to_pool = false;
                coin.event_seq += 1;
                let held = text(coin.held_for_pool);
                Ok(Map::from_iter([("held_for_pool".into(), held)]))
            }
            // Not an instruction of the program: the transfer hook refuses it on the curve.
            "transfer" => {
                if coin.phase == Phase::Curve {
                    return Err("CurveClosed".into());
                }
                let tokens = amount("tokens");
                *self.balances.get_mut(name(step, "src")).unwrap() -= tokens;
                *self.balances.entry(name(step, "dst").into()).or_default() += tokens;
                Ok(Map::new())
            }
            op => {
                let amount = match op {
                    "claim_creator_fees" => coin.creator_fees,
                    "sweep_venue_fees" => coin.venue_fees,
                    _ => panic!("unknown step {op}"),
                };
                if amount == 0 {
                    return Err("NothingToPay".into());
                }
                match op {
                    "claim_creator_fees" => coin.claim_creator_fees(amount),
                    _ => coin.sweep_venue_fees(amount),
                }
                .map_err(error_name)?;
                Ok(Map::from_iter([("amount".into(), text(amount))]))
            }
        }
    }

    fn state(&self) -> Value {
        let mut coin = fields!(self.coin, curve_sold sol_reserve pool_tokens creator_fees venue_fees
            held_for_pool fees_to_pool event_seq);
        let phase = match self.coin.phase {
            Phase::Curve => "curve",
            Phase::Pool => "pool",
        };
        coin.insert("phase".into(), phase.into());
        if self.coin.phase == Phase::Pool {
            coin.insert("lp_shares_total".into(), text(self.coin.lp_shares_total));
        }
        if let Some(crew) = &self.crew {
            let owed = crew.owed(self.coin.creator_fees);
            let record = [("paid", crew.paid.as_slice()), ("owed", &owed)];
            let record = record.map(|(key, numbers)| (key.to_owned(), texts(numbers)));
            coin.insert("crew".into(), Map::from_iter(record).into());
        }

        let amounts = |of: &BTreeMap<String, u64>| -> Map<String, Value> {
            of.iter().map(|(k, n)| (k.clone(), text(*n))).collect()
        };
        let mut balances = amounts(&self.balances);
        let outside = balances.remove("-1").unwrap_or_else(|| text(0));
        let mut state = Map::from_iter([
            ("coin".into(), coin.into()),
            ("balances".into(), balances.into()),
            ("outside".into(), outside),
        ]);
        let mut positions = amounts(&self.positions);
        positions.retain(|_, shares| *shares != text(0));
        if !positions.is_empty() {
            state.insert("positions".into(), positions.into());
        }
        state.into()
    }
}

#[test]
fn every_step_gives_the_recorded_result() {
    let file: Value = serde_json::from_str(include_str!("data/trades.json")).unwrap();
    assert_eq!(number(&file["constants"], "total_supply"), TOTAL_SUPPLY);
    assert_eq!(number(&file["constants"], "curve_tokens"), CURVE_TOKENS);
    assert_eq!(number(&file["constants"], "locked_shares"), LOCKED_SHARES);

    let cases = file["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for recorded in cases {
        let mut case = Case::new(recorded);
        for (i, step) in recorded["steps"].as_array().unwrap().iter().enumerate() {
            let at = format!("{}, step {i}", name(recorded, "name"));
            match case.play(step) {
                Ok(result) => assert_eq!(step.get("result"), Some(&result.into()), "{at}"),
                Err(error) => assert_eq!(step.get("error"), Some(&error.into()), "{at}"),
            }
            assert_eq!(step["state"], case.state(), "{at}");
        }
    }
}
