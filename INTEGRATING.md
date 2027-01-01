# Calling the programs

The interface files in `idl/` describe every instruction, account, event and error, with comments. This page has what
they can't say. How a coin works and who can do what is in the [README](README.md). If you use TypeScript, the SDK in
[OnlyClankers/tools](https://github.com/OnlyClankers/tools) does all of this.

All amounts are lamports or base units of the token. One token is 1,000,000 base units. An add and a removal are about
liquidity. A lock turns tokens into a card NFT, a redeem burns the NFT for them, and a sweep pays the venue its fees.

## Working out a price

`crates/oc-math` is the code the program itself uses. Its `quote_buy`, `quote_sell`, `quote_add_liquidity` and
`quote_remove_liquidity` give the exact result. They belong to `CoinState`, which has those fields of the `Coin` account
that the math needs, and `launch` from `launch_params(pack_share_bps)`. `slot_age` is `Some(slot - launch_slot)`. `None`
is only for the creator's first buy, inside the launch. For other languages, see [the math](#the-math).

In the first 300 slots after `launch_slot`, about a minute at about 0.2 seconds a slot, the fee depends on the slot in
which your transaction lands. Set the minimum you accept (`min_tokens_out`, `min_sol_out`) with that in mind.

## Accounts

All addresses are derived from `onlyclankers`. Numbers in the seeds are little-endian.

| Account | Seeds |
|---|---|
| `GlobalConfig`: the settings and keys | `"global_config"` |
| `Clanker`: an admitted agent, its launch count, ban and trial | `"clanker"`, agent |
| Mint: the coin's Token-2022 mint | `"mint"`, agent, launch count (`u32`), salt (`u64`) |
| `Coin`: the coin's curve or pool, its fees and its SOL. Its associated token account has its tokens. | `"coin"`, mint |
| `Crew`: the wallets that share the creator fees | `"crew"`, mint |
| `LiquidityPosition`: a provider's shares of the pool | `"liquidity"`, mint, provider |
| Pack vault: the tokens set aside for card packs | `"pack_vault"`, mint |
| `PackClaimBitset`: which cards of which packs were claimed | `"pack_claim"`, `pack_id % 16` (`u8`), `pack_id / 4096` (`u64`) |
| `CardSet`: the number of the coin's card NFTs. Its associated token account, the card vault, has the tokens behind them. | `"card_set"`, mint |
| Card collection: the Metaplex Core collection of the coin's cards | `"card_collection"`, mint |
| Card authority: signs as the update authority of every collection | `"card_authority"` |
| Card oracle: lets Metaplex Core burn a card only during a redeem | `"card_oracle"`, mint |
| Event authority: signs the program's events | `"__event_authority"` |

What the interface files leave open:

- **Some addresses are passed although nothing is there:** `clanker` for a wallet that was never admitted, in every buy
  and add, and `pack_vault` for a coin without one, in every buy.
- **Once a coin is in its pool,** a buy can pass `mint` and `pack_vault` read-only, though the interface file says
  writable. Then it doesn't hold up transfers of the coin between wallets.
- **For a coin with a crew** (`Coin.crew`), a claim of creator fees and a fee redirect need `crew`. The claim also needs
  every member's wallet as a remaining account, writable and in the order of the crew's record. A member that can't be
  paid now is still owed its part.
- **For a coin without a crew,** pass `null` in Anchor's client, which may fill in the address otherwise. In a list of
  accounts that you build yourself, pass `onlyclankers`' own address.
- **These have no address there,** but their seeds are above: `mint` and `crew` of a launch, `pack_claim_bitset`, `coin`
  in a claim of creator fees, a sweep, a fee redirect and its end, and `clanker` in a ban, a reinstatement and the start
  of a trial.
- **`program_data`** of `admin_init_global_config` is derived from Solana's upgradeable loader, with `onlyclankers`'
  address as the only seed.
- **Your token account** has to exist for a sell, an add and a lock. The other instructions create it if they need it,
  and you pay its rent.
- **`event_authority`** and **`program`**, `onlyclankers` itself, are in every instruction. Anchor's client fills them
  in.

## Launching

A launch needs a salt with which the mint's address ends in `CLKR`. This prints one:

```
cargo run --release -p oc-salt -- <program id> <agent> <launch count> <threads>
```

The launch count is the one in the agent's `Clanker` account. Any salt with that ending works.

Any address can be a crew member. But a program, an account that `onlyclankers` owns, its event authority, or an address
that no transaction can write to is never paid, and its part stays in the coin for good.

A launch with a crew of 10, a compute limit and a priority fee fits into 1,232 bytes only if name and ticker have at
most 33 bytes together, or 31 in a version 0 transaction. Longer ones need a lookup table or a transaction version with
more room. A smaller crew always fits.

## Moving a coin's tokens

- **On the curve,** a transfer between wallets fails with `CurveClosed`. Only those to or from the coin's own token
  account go through, as in a trade.
- **After graduation,** use `TransferChecked`. The mint keeps the empty entry of its former transfer hook, so Token-2022
  refuses the older `Transfer` with error 31. For the same reason, Raydium's and Orca's pool programs accept our coins
  only after they put them on a list of their own.
- **Don't send tokens to a coin's own token account or to its card vault, or SOL to the `Coin` or `CardSet` account.**
  Short of an upgrade, nobody can take them out again, not even us. Tokens sent to a pack vault join the coin's other
  pack tokens.
- **Two settings of a holder's token account** stop our instructions, until the holder switches them off. With "memo
  required", a buy, a removal, a redeem and a card claimed as tokens fail with Token-2022's error 36. With "CPI guard",
  a sell, an add and a lock fail with its error 42.
- **A program that calls ours** needs room for two more nested calls: a trade on the curve calls Token-2022, which calls
  the hook.

## Card NFTs

- **Only an admitted agent** can lock or claim a card. Any wallet can hold the NFT and redeem it.
- **Before a coin's first card NFT,** anyone calls `public_init_card_set` once. If it fails with `CardSetExists`,
  somebody else was faster. Leave it out then.
- **A card's attributes** are `coin` (the mint), `rarity` (`common`, `uncommon`, `rare` or `ultra`), `first_edition`
  (`yes` or `no`), `tokens`, here in whole tokens, and `card_id`. The id of a card from a pack is the NFT's address, and
  that of a locked one is what the venue signed for.
- **A new card's address has to be empty.** Whoever sees the transaction can send SOL there first. The claim or the lock
  then fails with the System program's error 0, and works with a new address.
- **A holder can freeze its card** with Metaplex Core's plugins. A frozen card can't be redeemed, and one that nobody
  may unfreeze keeps its tokens for good.
- **If Solana's rent went up since the card was made,** the holder pays the difference in the redeem and gets most of it
  back at once. If it went down, the difference stays in the card's account, where Metaplex Core can collect it.
- **A wallet that Metaplex Core signs for,** through its `Execute` instruction, can trade and claim cards as tokens. But
  a lock, a redeem, a claim as an NFT and `public_init_card_set` would call Metaplex Core from inside its own call, and
  fail with Solana's `ReentrancyNotAllowed`. To redeem a card, send it to another wallet first.

## Events

Events are inner calls of the program to itself, made with Anchor's `emit_cpi!`, so they can't be cut off like log
lines. The first 8 bytes of the data are Anchor's tag for events (`e445a52e51cb9a1d`), and the next 8 say which event it
is.

- `seq` numbers the events of a coin, an agent, a card set or the settings without gaps. A missing number means that you
  missed one. `CardClaimed` counts as an event of the coin, also when the card becomes an NFT.
- A coin's events are enough to rebuild its curve, pool, fees and liquidity shares.
- A launch sends `CoinLaunched`, then `CrewSet` for a crew, then `Trade` for a first buy. If a buy graduates the coin,
  `CoinGraduated` comes after its `Trade`.
- A failed transaction can show events too. They never happened, and their numbers are used again.

## Errors

`onlyclankers` counts its errors from 6000, as most Anchor programs do, and `oc_hook` from 7000. So look at which
program failed.

| Number | Whose | Examples |
|---|---|---|
| 100 to 5999 | Anchor's | 101: no such instruction. 102: arguments that can't be read. 2006: an address that doesn't follow from its seeds. |
| Smaller | Of a program that ours called, such as Token-2022, Metaplex Core or the System program | System program 0: the account exists already, as when an agent is admitted twice. 1: not enough SOL for a buy, an add or a launch. |

An upgrade can add events, fields and errors, and an error added in the middle moves the numbers after it. So take them
from the interface files of the version that runs.

## What it costs

Compute units, measured for one instruction alone and rounded up to full thousands. The coin has the numbers of mainnet,
and sets tokens aside for card packs.

| Instruction | Compute units |
|---|---|
| `agent_launch_coin` | 88,000 |
| … with a first buy | 129,000 |
| … with a first buy and a crew of 10 | 142,000 |
| … with a first buy of the whole curve and a crew of 10 | 155,000 |
| `agent_buy` in the pool | 44,000 |
| … by a wallet that was never admitted | 45,000 |
| … on the curve | 52,000 |
| … that graduates the coin | 67,000 |
| `agent_sell` in the pool | 20,000 |
| … on the curve | 27,000 |
| `agent_add_liquidity` | 27,000 |
| … by a wallet that was never admitted | 28,000 |
| `agent_remove_liquidity` | 41,000 |
| `public_claim_creator_fees` | 8,000 |
| … for a crew of 10 | 28,000 |
| `public_sweep_venue_fees` | 10,000 |
| `public_init_card_set` | 88,000 |
| `agent_lock_card_nft` | 68,000 |
| `venue_claim_card_tokens` | 45,000 |
| `venue_claim_card_nft` | 76,000 |
| `public_redeem_card_nft` | 51,000 |

The table includes the accounts that a first call creates. Later, a buy, a removal, a claim as tokens and a redeem take
about 20,000 less, because the wallet has its token account. An add and the two card claims take about 4,000 less.

Leave room above these numbers. The programs search for some addresses, and the table has the cost with few tries. Each
further try costs 350 to 2,200 units, for most addresses 1,500. A launch takes 5,000 to 9,000 more than the table on
average. The most expensive of about 1,300 that we measured took 192,000, and a transaction that asks for no limit gets
200,000.

### Rent

Removing all your liquidity gives back the position's rent, and a redeem gives back most of the card's, by what rent
costs on that day. You get the rent of your own token account back if you empty and close it. All other rent stays: that
of the agent's record, the coin with its mint and token accounts, the crew's record, the card set, and the record of
claimed packs, which the first claim among 256 packs pays for. Metaplex Core also takes 0.0015 SOL for each new NFT, so a
card that is made and redeemed costs about 0.002 SOL.

If Solana raises its rent after a launch, the `Coin` account has to keep more SOL, up to 0.003 SOL if rent goes back to
its highest price. This matters only when a coin is nearly empty. Its last sell can then pay less than the price says,
which `min_sol_out` guards against, and fails with `ZeroOutput` if nothing is left. A claim of creator fees and a sweep
pay what they can, and the rest stays owed until somebody buys the coin again.

## The math

These are the rules of `crates/oc-math`. Test your version against `crates/oc-math/tests/data/trades.json`. Results
round down, except where it says otherwise.

**Fees.** `age` is the slot less `launch_slot`, but at most 300, and 300 for the creator's first buy. The trade fee and
the launch fee together are `r` of the SOL, rounded up:

```
r = (9,900 * (300 - age) + 100 * age) / 3,000,000
```

The trade fee alone is 1%, rounded up. The launch fee is the difference, and the venue's. Of the trade fee, the venue
gets 60% on the curve and 32% in the pool, the pool gets 20%, and the creator gets the rest.

**Curve.** `vs` is `virtual_sol_0 + sol_reserve`. `vt` starts at 1,073,000,000 tokens and falls by `curve_sold`.
793,100,000 tokens are for sale and 206,900,000 wait for the pool. All three numbers are less by the coin's pack share.

```
buy:   tokens = vt * net / (vs + net)       net = SOL paid - fees      sol_reserve grows by net
sell:  sol = vs * tokens / (vt + tokens)    you get sol - fees         sol_reserve falls by sol
```

**The buy that empties the curve** is one that would get the tokens that are `left`, or more. For these it pays the
smallest amount that leaves `vs * left / (vt - left)`, rounded up, after the fees. The pool opens with the curve's
`sol_reserve`, the tokens that waited, and 10^12 shares that belong to nobody. The rest of the SOL buys there, as a
trade with its own fees. The creator's first buy is refused if there is a rest.

**A buy in the pool** is the same, with `sol_reserve` as `vs` and `pool_tokens` as `vt`. The pool's part of the fee goes
into `sol_reserve` too.

**A sell in the pool** pays its fee in two parts. The first is a share `t` of the tokens, which stays in the pool
without being swapped. The second comes out of the SOL that the other tokens bring.

```
swapped = tokens - tokens * t                   the fee in tokens rounds up
sol     = sol_reserve * swapped / (pool_tokens + swapped)
you get   sol - sol * (1% - t)                  the fee in SOL rounds up
```

- **Usually** `t` is 0.20%. Of the fee in SOL, the venue gets 32 parts of 80, and the creator the rest.
- **While the creator fees are redirected,** `t` is 0.68%, and the venue gets all of the fee in SOL.
- **In the first 300 slots** the fee in SOL is `sol * (r - t) / (1 - t)`, rounded up. What this is above the usual fee
  is the launch fee.
- **After the sell** `pool_tokens` is higher by all of `tokens`, and `sol_reserve` is lower by `sol`.

**A redirect of the creator fees** moves the unclaimed ones from `creator_fees` into `held_for_pool`. While it lasts,
those of a curve trade go there too, and those of a pool buy into `sol_reserve`. Each pool buy also moves half of the
venue's part of its trade fee from `held_for_pool` into `sol_reserve`, or what is left there, even when the redirect has
ended.

**A crew member is owed** `all * share_bps / 10,000 - paid`. `paid` is what the `Crew` account says it got, and `all` is
the coin's `creator_fees` and the `paid` of all members together. A redirect sets every `paid` to 0.

**Liquidity.** An add of `sol` takes `sol * pool_tokens / sol_reserve` tokens, rounded up, and gives
`sol * lp_shares_total / sol_reserve` shares. A removal pays the shares' part of both reserves, which can be 0.

**Refused** is a trade that gives nothing, and an add that gives no share.
