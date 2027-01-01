//! Anybody can launch a coin that costs little and own nearly all of its tokens and of its pool. Here a thief does that, and
//! passes the record of a coin that is worth far more together with them.

use crate::harness::{advance_slots, global_config_address, program_id, send};
use crate::ix::{
    add_liquidity, agent_add_liquidity, agent_buy, agent_remove_liquidity, agent_sell,
    open_token_account, token_transfer_checked, TradeArgs,
};
use crate::launch_vectors::two_launchers;
use crate::market::{buy, launch_and_graduate};
use crate::setup::{
    associated_token_address, associated_token_program_id, clanker_address, coin_address, fixture,
    liquidity_position_address, read_coin, read_position_shares, read_token_amount,
    token_2022_program_id, Fixture, LP_MIN_HOLD_SLOTS,
};
use oc_math::{SOL, TOKEN};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

struct TwoCoins {
    f: Fixture,
    thief: Keypair,
    /// The mint of the thief's own coin.
    cheap: Address,
    /// The thief's account for its own coin.
    own: Address,
    /// The mint of a coin with more than 50 SOL in its pool.
    dear: Address,
    /// The dear coin's record.
    dear_coin: Address,
    /// An account of the dear coin's record for cheap tokens. The thief opened it, and sent it more tokens than the dear
    /// coin owes, so the dear coin's books would balance with it.
    crossed: Address,
}

/// The seed bytes of a thief and a provider. The dear coin's record has the bumps that the thief's mint needs there.
fn thief_and_provider() -> (u8, u8) {
    let bumps = |dear: &Address, mint: &Address| {
        let (coin, token_program) = (coin_address(dear), token_2022_program_id());
        let account = [coin.as_ref(), token_program.as_ref(), mint.as_ref()];
        let account = Address::find_program_address(&account, &associated_token_program_id());
        let vault = Address::find_program_address(&[b"pack_vault", mint.as_ref()], &program_id());
        (account.1, vault.1)
    };
    two_launchers(|cheap, dear| bumps(dear, cheap) == bumps(dear, dear))
}

impl TwoCoins {
    fn new() -> Self {
        let mut f = fixture();
        let (thief, provider) = thief_and_provider();
        let (thief, cheap) = launch_and_graduate(&mut f, thief);
        let (provider, dear) = launch_and_graduate(&mut f, provider);
        // The locked shares can't be removed, so the dear pool needs shares that can.
        let add = add_liquidity(&provider.pubkey(), &dear, SOL, u64::MAX, 0);
        send(&mut f.env.svm, &provider, add, &[]).expect("the provider's add");
        buy(&mut f, &provider, &dear, 50 * SOL).expect("a buy in the dear pool");

        let wallet = thief.pubkey();
        let own = associated_token_address(&wallet, &cheap);
        let dear_coin = coin_address(&dear);
        let crossed = associated_token_address(&dear_coin, &cheap);
        let open = open_token_account(&wallet, &crossed, &dear_coin, &cheap);
        send(&mut f.env.svm, &thief, open, &[]).expect("an account for the dear coin's record");
        let fill = token_transfer_checked(&own, &cheap, &crossed, &wallet, 500_000_000 * TOKEN, 6);
        send(&mut f.env.svm, &thief, fill, &[]).expect("cheap tokens for it");
        let owed = read_coin(&f.env.svm, &dear_coin).pool_tokens;
        assert!(read_token_amount(&f.env.svm, &crossed) > 2 * owed);

        Self {
            f,
            thief,
            cheap,
            own,
            dear,
            dear_coin,
            crossed,
        }
    }

    /// Sends the thief's call, which has to be refused and to leave the dear coin's record as it is.
    #[track_caller]
    fn refused(&mut self, what: &str, call: Instruction) {
        let svm = &mut self.f.env.svm;
        let before = svm.get_account(&self.dear_coin).expect("the dear coin");
        assert!(send(svm, &self.thief, call, &[]).is_err(), "{what}");
        let after = svm.get_account(&self.dear_coin).expect("the dear coin");
        assert_eq!((after.lamports, after.data), (before.lamports, before.data));
    }

    #[track_caller]
    fn lands(&mut self, call: Instruction) {
        send(&mut self.f.env.svm, &self.thief, call, &[]).expect("the same call for one coin");
    }
}

#[test]
fn tokens_of_one_coin_are_not_traded_for_the_sol_of_another() {
    let mut w = TwoCoins::new();
    let (wallet, cheap, own) = (w.thief.pubkey(), w.cheap, w.own);
    let cheap_coin = coin_address(&cheap);
    let reserve = associated_token_address(&cheap_coin, &cheap);
    let sell = |coin: &Address, reserve: &Address| {
        let args = TradeArgs {
            amount: 100_000_000 * TOKEN,
            min_out: 0,
        };
        agent_sell(&wallet, coin, &cheap, reserve, &own, &args)
    };
    let buy = |coin: &Address, reserve: &Address| {
        let (clanker, settings) = (clanker_address(&wallet), global_config_address());
        let args = TradeArgs {
            amount: SOL,
            min_out: 0,
        };
        agent_buy(
            &wallet, &clanker, &settings, coin, &cheap, reserve, &own, &args,
        )
    };

    let (dear_coin, crossed) = (w.dear_coin, w.crossed);
    w.refused(
        "cheap tokens were sold for the dear pool's SOL",
        sell(&dear_coin, &crossed),
    );
    w.refused(
        "the dear coin's books counted a buy of cheap tokens",
        buy(&dear_coin, &crossed),
    );
    w.lands(sell(&cheap_coin, &reserve));
    w.lands(buy(&cheap_coin, &reserve));
}

#[test]
fn shares_of_one_pool_neither_enter_nor_leave_another() {
    let mut w = TwoCoins::new();
    let (wallet, cheap, own) = (w.thief.pubkey(), w.cheap, w.own);
    let cheap_coin = coin_address(&cheap);
    let reserve = associated_token_address(&cheap_coin, &cheap);
    let position = liquidity_position_address(&cheap, &wallet);
    let dear_position = liquidity_position_address(&w.dear, &wallet);
    let add = |coin: &Address, reserve: &Address, position: &Address| {
        let clanker = clanker_address(&wallet);
        agent_add_liquidity(
            &wallet,
            &clanker,
            coin,
            &cheap,
            reserve,
            &own,
            position,
            SOL / 10,
            u64::MAX,
            0,
        )
    };
    let remove = |coin: &Address, reserve: &Address, shares: u64| {
        agent_remove_liquidity(
            &wallet, coin, &cheap, reserve, &own, &position, shares, 0, 0,
        )
    };

    let (dear_coin, crossed) = (w.dear_coin, w.crossed);
    w.refused(
        "an add to the dear pool made a position in the cheap one",
        add(&dear_coin, &crossed, &position),
    );
    w.refused(
        "cheap tokens bought shares of the dear pool",
        add(&dear_coin, &crossed, &dear_position),
    );
    w.lands(add(&cheap_coin, &reserve, &position));
    let shares = read_position_shares(&w.f.env.svm, &position).expect("the position");
    advance_slots(&mut w.f.env.svm, LP_MIN_HOLD_SLOTS);
    w.refused(
        "shares of the cheap pool took SOL out of the dear one",
        remove(&dear_coin, &crossed, shares),
    );
    w.lands(remove(&cheap_coin, &reserve, shares));
}
