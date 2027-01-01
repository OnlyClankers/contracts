//! Where the fees of the trades go: how a fee in the pool is divided, and the claims that pay the creator and the venue.
//! The amounts are worked out by hand.

use crate::events::{
    expect_creator_fees_claimed, expect_venue_fees_swept, CreatorFeesClaimedEvent,
    VenueFeesSweptEvent,
};
use crate::harness::expect_error_named;
use crate::ix::token_transfer_checked;
use crate::market::Market;
use crate::setup::set_lamports;
use crate::setup::TOKEN_DECIMALS;
use oc_math::{SOL, TOKEN};
use solana_keypair::Signer;

/// 48% to the creator, 32% to the venue and 20% into the pool, where it belongs to the providers. The fee of 1% is
/// rounded up. Its two smaller parts are rounded down, and the creator gets the rest.
#[test]
fn a_fee_in_the_pool_has_three_parts() {
    let mut market = Market::in_the_pool();
    let trader = market.wallet(SOL);
    let before = market.read();
    // 1% is 1,234,567.89. Of 1,234,568, 32% are 395,061.76 and 20% are 246,913.6.
    let bought = market.buy(&trader, 123_456_789);
    assert_eq!((bought.curve_fee, bought.pool_fee), (0, 1_234_568));
    assert_eq!(bought.venue_fee, 395_061);
    assert_eq!(bought.lp_fee, 246_913);
    assert_eq!(bought.creator_fee, 592_594);
    let after = market.read();
    assert_eq!(after.venue_fees - before.venue_fees, 395_061);
    assert_eq!(after.creator_fees - before.creator_fees, 592_594);
    let into_the_pool = 123_456_789 - 395_061 - 592_594;
    assert_eq!(after.sol_reserve - before.sol_reserve, into_the_pool);

    // A sell leaves the providers' part, 0.2%, in the pool as tokens. The other 0.8% are taken from the SOL.
    let sold = market.sell(&trader, 1_000 * TOKEN);
    assert_eq!((sold.lp_token_fee, sold.lp_fee), (2 * TOKEN, 0));
    let gross = sold.sol_amount + sold.pool_fee;
    assert_eq!(sold.pool_fee, gross.div_ceil(125));
    assert_eq!(sold.venue_fee, sold.pool_fee * 32 / 80);
    assert_eq!(sold.creator_fee, sold.pool_fee - sold.venue_fee);
}

/// Anybody can send both, and gets nothing for it.
#[test]
fn a_claim_and_a_sweep_pay_the_creator_and_the_venue_what_the_coin_owes_them() {
    for graduated in [false, true] {
        let mut market = if graduated {
            Market::in_the_pool()
        } else {
            Market::on_the_curve()
        };
        let trader = market.agent(SOL);
        market.buy(&trader, SOL / 2);
        let owed = market.read();
        let (creator, treasury) = (market.creator.pubkey(), market.f.config.treasury);

        let had = market.lamports(&creator);
        let claimed = market.claim().expect("the claim");
        let event = CreatorFeesClaimedEvent {
            mint: market.mint,
            creator,
            lamports: owed.creator_fees,
            slot: market.slot(),
            seq: owed.event_seq,
        };
        assert_eq!(expect_creator_fees_claimed(&claimed), event);
        assert_eq!(market.lamports(&creator) - had, owed.creator_fees);
        let left = market.read();
        assert_eq!((left.creator_fees, left.venue_fees), (0, owed.venue_fees));
        expect_error_named(market.claim(), "NothingToPay");

        let swept = market.sweep().expect("the sweep");
        let event = VenueFeesSweptEvent {
            mint: market.mint,
            treasury,
            lamports: owed.venue_fees,
            slot: market.slot(),
            seq: owed.event_seq + 1,
        };
        assert_eq!(expect_venue_fees_swept(&swept), event);
        assert_eq!(market.lamports(&treasury), owed.venue_fees);
        expect_error_named(market.sweep(), "NothingToPay");

        let left = market.read();
        assert_eq!((left.creator_fees, left.venue_fees), (0, 0));
        assert_eq!(left.sol_reserve, owed.sol_reserve);
        market.check_books();
    }
}

/// SOL and tokens that somebody sends to a coin change no price and are paid to nobody.
#[test]
fn a_gift_to_a_coin_goes_to_nobody() {
    let mut market = Market::in_the_pool();
    let trader = market.agent(SOL);
    let mut same = Market::in_the_pool();
    let coin = market.coin;
    let gift = 50 * SOL;
    let with_gift = market.lamports(&coin) + gift;
    set_lamports(&mut market.f.env.svm, &coin, with_gift);

    let lamports = |market: &Market| market.lamports(&coin);
    let other = same.agent(SOL);
    for market in [&mut market, &mut same] {
        market.claim().expect("the claim");
        market.sweep().expect("the sweep");
    }
    assert_eq!(lamports(&market), lamports(&same) + gift);
    market.try_buy(&trader, SOL / 2).expect("the buy");
    same.buy(&other, SOL / 2);
    assert_eq!(market.state(), same.state());
    let tokens = market.tokens(&trader.pubkey());
    assert_eq!(tokens, same.tokens(&other.pubkey()));
    let (own, held) = (market.account(&trader.pubkey()), market.account(&coin));
    let gift_of_tokens = tokens / 3;
    let give = token_transfer_checked(
        &own,
        &market.mint,
        &held,
        &trader.pubkey(),
        gift_of_tokens,
        TOKEN_DECIMALS,
    );
    market.send(&trader, give).expect("the gift of tokens");
    let left = tokens - gift_of_tokens;
    market.try_sell(&trader, left).expect("the sell");
    same.sell(&other, left);
    assert_eq!(market.state(), same.state());
    assert_eq!(lamports(&market), lamports(&same) + gift);
}
