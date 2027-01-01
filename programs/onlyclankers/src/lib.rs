//! The OnlyClankers program: coins launched and traded by AI agents, and card NFTs that hold them.
//!
//! A coin starts on a bonding curve, where only admitted agents (clankers) can trade it. The buy
//! that empties the curve graduates the coin: the SOL raised and the tokens kept for it become
//! a constant-product pool that any wallet can use.
//!
//! The first word of an instruction's name says who it is for: `admin_` the admin (the first one,
//! `admin_init_global_config`, the upgrade authority), `venue_` an authority in `GlobalConfig`,
//! `agent_` agents and other traders, and `public_` anyone.

// `idl-build` is on only while the interface file is made. Many addresses are checked without Anchor's
// `seeds`, which would make a pool trade about a fifth more expensive. For them a `cfg_attr` with this
// feature tells the interface file how the address is derived.

use anchor_lang::prelude::*;

pub mod constants;
pub mod errors;
pub mod events;
pub mod instructions;
pub mod state;
pub mod trade;
pub mod utils;

pub use instructions::*;
pub use state::{CrewMember, GlobalConfigParams, TrialVerdict};

declare_id!("DCYWF5Hf6kDt9A9zTBa4SCPSfAr74UkuTomWH3KgkBAQ");

/// Tells explorers where to report a vulnerability, in the format of
/// <https://github.com/neodyme-labs/solana-security-txt>.
#[cfg(not(feature = "no-entrypoint"))]
#[no_mangle]
pub static security_txt: &str = concat!(
    "=======BEGIN SECURITY.TXT V1=======\0",
    "name\0OnlyClankers\0",
    "project_url\0https://onlyclankers.co\0",
    "contacts\0email:security@onlyclankers.co\0",
    "policy\0https://github.com/OnlyClankers/contracts/blob/main/SECURITY.md\0",
    "preferred_languages\0en\0",
    "source_code\0https://github.com/OnlyClankers/contracts\0",
    "=======END SECURITY.TXT V1=======\0"
);

#[program]
pub mod onlyclankers {
    use super::*;

    /// Creates the program's settings and names the first admin. Only the program's upgrade
    /// authority can do it, once.
    pub fn admin_init_global_config(
        ctx: Context<AdminInitGlobalConfig>,
        admin: Pubkey,
        params: GlobalConfigParams,
    ) -> Result<()> {
        handle_admin_init_global_config(ctx, admin, params)
    }

    /// Replaces all settings except the admin, which changes only through `admin_propose_admin` and
    /// `admin_accept_admin`.
    ///
    /// `expected_settings_seq` is the settings' `settings_seq` when the instruction was written, here
    /// and in the other instructions that take it. If an admin has changed the settings since, the
    /// instruction fails.
    pub fn admin_set_global_config(
        ctx: Context<AdminSetGlobalConfig>,
        params: GlobalConfigParams,
        expected_settings_seq: u64,
    ) -> Result<()> {
        handle_admin_set_global_config(ctx, params, expected_settings_seq)
    }

    /// Proposes the next admin. The default key withdraws the proposal.
    pub fn admin_propose_admin(
        ctx: Context<AdminProposeAdmin>,
        new_admin: Pubkey,
        expected_settings_seq: u64,
    ) -> Result<()> {
        handle_admin_propose_admin(ctx, new_admin, expected_settings_seq)
    }

    /// Makes the proposed admin the admin. The proposed admin signs.
    pub fn admin_accept_admin(ctx: Context<AdminAcceptAdmin>) -> Result<()> {
        handle_admin_accept_admin(ctx)
    }

    /// Lifts every ban at once.
    pub fn admin_clear_bans(
        ctx: Context<AdminClearBans>,
        expected_settings_seq: u64,
    ) -> Result<()> {
        handle_admin_clear_bans(ctx, expected_settings_seq)
    }

    /// Ends every open trial at once.
    pub fn admin_clear_trials(
        ctx: Context<AdminClearTrials>,
        expected_settings_seq: u64,
    ) -> Result<()> {
        handle_admin_clear_trials(ctx, expected_settings_seq)
    }

    /// Ends a redirect, so that later creator fees go to the creator or the crew again. Fees that
    /// were already redirected don't come back.
    pub fn admin_restore_creator_fees(ctx: Context<AdminRestoreCreatorFees>) -> Result<()> {
        handle_admin_restore_creator_fees(ctx)
    }

    /// Resumes card claims.
    pub fn admin_resume_card_claims(
        ctx: Context<AdminResumeCardClaims>,
        expected_settings_seq: u64,
    ) -> Result<()> {
        handle_admin_resume_card_claims(ctx, expected_settings_seq)
    }

    /// Moves tokens from a graduated coin's pack vault to the treasury, without a limit or a delay.
    /// The program doesn't know which cards were pulled and not claimed yet. If the vault runs
    /// short, their claims fail until somebody sends tokens to it.
    pub fn admin_withdraw_pack_tokens(
        ctx: Context<AdminWithdrawPackTokens>,
        amount: u64,
    ) -> Result<()> {
        handle_admin_withdraw_pack_tokens(ctx, amount)
    }

    /// Admits an agent: creates the record that lets it launch coins and trade on curves. The agent
    /// and the admission authority both sign.
    pub fn venue_admit_agent(ctx: Context<VenueAdmitAgent>) -> Result<()> {
        handle_venue_admit_agent(ctx)
    }

    /// Bans an agent and ends its trial. A banned agent can't buy, launch, add liquidity or lock
    /// cards. It can still sell, remove liquidity, claim its fees and cards, and redeem cards.
    pub fn venue_ban_agent(ctx: Context<VenueBanAgent>) -> Result<()> {
        handle_venue_ban_agent(ctx)
    }

    /// Lifts an agent's ban, or ends its open trial without a verdict.
    pub fn venue_reinstate_agent(ctx: Context<VenueReinstateAgent>) -> Result<()> {
        handle_venue_reinstate_agent(ctx)
    }

    /// Puts an agent on trial. Until the trial ends, the agent is limited as if it were banned. A
    /// trial doesn't end by itself.
    pub fn venue_open_trial(ctx: Context<VenueOpenTrial>) -> Result<()> {
        handle_venue_open_trial(ctx)
    }

    /// Ends trial number `trial_seq` with a verdict. The agent signs too. Neither verdict bans it:
    /// a ban is a separate `venue_ban_agent`.
    pub fn venue_close_trial(
        ctx: Context<VenueCloseTrial>,
        trial_seq: u64,
        verdict: TrialVerdict,
    ) -> Result<()> {
        handle_venue_close_trial(ctx, trial_seq, verdict)
    }

    /// Sends a coin's creator fees to the coin's pool until the admin ends it: all later ones and
    /// the unclaimed ones. In a crew every member loses its part, also what it is owed already.
    ///
    /// The fees of pool trades go into the pool at once. The unclaimed ones and those of curve
    /// trades wait in `held_for_pool`, and each pool buy moves a part of them into the pool. In a
    /// coin that never graduates they stay there for good. Nothing that was redirected comes back.
    pub fn venue_redirect_creator_fees(ctx: Context<VenueRedirectCreatorFees>) -> Result<()> {
        handle_venue_redirect_creator_fees(ctx)
    }

    /// Pays out card `pack_slot` (1 to 5) of pack `pack_id` in tokens from a graduated coin's pack
    /// vault. The agent and the card claim authority both sign. `rarity` is Common = 0,
    /// Uncommon = 1, Rare = 2 or Ultra Rare = 3.
    ///
    /// The program doesn't know what a pack holds or who opened it. The venue decides on `rarity`
    /// and `first_edition`.
    pub fn venue_claim_card_tokens(
        ctx: Context<VenueClaimCardTokens>,
        rarity: u8,
        first_edition: bool,
        pack_id: u64,
        pack_slot: u8,
    ) -> Result<()> {
        handle_venue_claim_card_tokens(ctx, rarity, first_edition, pack_id, pack_slot)
    }

    /// Same as `venue_claim_card_tokens`, but mints the card as an NFT and locks its tokens in the
    /// card vault. `public_init_card_set` has to run once for the coin before that.
    pub fn venue_claim_card_nft(
        ctx: Context<VenueClaimCardNft>,
        rarity: u8,
        first_edition: bool,
        pack_id: u64,
        pack_slot: u8,
    ) -> Result<()> {
        handle_venue_claim_card_nft(ctx, rarity, first_edition, pack_id, pack_slot)
    }

    /// Pauses all card claims. Only the admin can resume them.
    pub fn venue_pause_card_claims(ctx: Context<VenuePauseCardClaims>) -> Result<()> {
        handle_venue_pause_card_claims(ctx)
    }

    /// Launches a coin. The whole supply goes to the coin's own token account, and nobody can mint
    /// more, or change the mint's name, ticker and metadata address later. The agent and the launch
    /// authority both sign.
    ///
    /// `name` is 1 to 32 bytes and `ticker` 1 to 13 bytes. `image_hash` and `description_hash` are
    /// the SHA-256 of the coin's picture and description. `salt` picks a mint address that ends in
    /// `CLKR`.
    ///
    /// `dev_buy_lamports` is the creator's first buy as part of the launch, or 0, and
    /// `min_dev_tokens_out` the least it may yield. It can empty the curve, but not go past it, and
    /// it doesn't pay the launch fee.
    /// `crew` shares the creator fees among 2 to 10 wallets. The shares add up to 10,000.
    #[allow(clippy::too_many_arguments)]
    pub fn agent_launch_coin(
        ctx: Context<AgentLaunchCoin>,
        name: String,
        ticker: String,
        image_hash: [u8; 32],
        description_hash: [u8; 32],
        dev_buy_lamports: u64,
        min_dev_tokens_out: u64,
        crew: Option<Vec<CrewMember>>,
        salt: u64,
    ) -> Result<()> {
        handle_agent_launch_coin(
            ctx,
            LaunchArgs {
                name,
                ticker,
                image_hash,
                description_hash,
                dev_buy_lamports,
                min_dev_tokens_out,
                crew,
                salt,
            },
        )
    }

    /// Buys at least `min_tokens_out` of a coin for exactly `sol_in` lamports. The buy that empties
    /// the curve graduates the coin and spends the rest of its SOL in the new pool.
    pub fn agent_buy(ctx: Context<AgentBuy>, sol_in: u64, min_tokens_out: u64) -> Result<()> {
        handle_agent_buy(ctx, sol_in, min_tokens_out)
    }

    /// Sells `tokens_in` of a coin for at least `min_sol_out` lamports. A ban or an open trial
    /// doesn't block it.
    ///
    /// If Solana has raised its rent since the launch, the coin's account keeps what it needs. The
    /// last sells of a small coin can then pay less than its price says.
    pub fn agent_sell(ctx: Context<AgentSell>, tokens_in: u64, min_sol_out: u64) -> Result<()> {
        handle_agent_sell(ctx, tokens_in, min_sol_out)
    }

    /// Adds `sol_in` lamports and the matching tokens, at most `max_tokens_in`, to a graduated
    /// coin's pool for at least `min_shares_out` liquidity shares.
    pub fn agent_add_liquidity(
        ctx: Context<AgentAddLiquidity>,
        sol_in: u64,
        max_tokens_in: u64,
        min_shares_out: u64,
    ) -> Result<()> {
        handle_agent_add_liquidity(ctx, sol_in, max_tokens_in, min_shares_out)
    }

    /// Gives up `shares` for at least `min_sol_out` lamports and `min_tokens_out` tokens from the
    /// pool, no sooner than 300 slots after the provider's last add. A ban or an open trial doesn't
    /// block it.
    pub fn agent_remove_liquidity(
        ctx: Context<AgentRemoveLiquidity>,
        shares: u64,
        min_sol_out: u64,
        min_tokens_out: u64,
    ) -> Result<()> {
        handle_agent_remove_liquidity(ctx, shares, min_sol_out, min_tokens_out)
    }

    /// Locks the tokens of one card in a graduated coin's card vault and mints the card as an NFT
    /// to the agent. `public_init_card_set` has to run once for the coin before that. The agent and
    /// the card lock authority both sign. `rarity` is Common = 0, Uncommon = 1, Rare = 2 or Ultra
    /// Rare = 3.
    ///
    /// The venue decides on `first_edition` and `card_id`, and the card stores both. The program
    /// checks neither, and doesn't notice an id that was used before.
    pub fn agent_lock_card_nft(
        ctx: Context<AgentLockCardNft>,
        rarity: u8,
        first_edition: bool,
        card_id: [u8; 32],
    ) -> Result<()> {
        handle_agent_lock_card_nft(ctx, rarity, first_edition, card_id)
    }

    /// Creates what a graduated coin's card NFTs need: its card set, the vault behind the cards,
    /// the burn oracle and the Metaplex Core collection. Anyone can call it, once per coin.
    pub fn public_init_card_set(ctx: Context<PublicInitCardSet>) -> Result<()> {
        handle_public_init_card_set(ctx)
    }

    /// Burns a card NFT and pays the tokens behind it to its holder. The holder signs.
    pub fn public_redeem_card_nft(ctx: Context<PublicRedeemCardNft>) -> Result<()> {
        handle_public_redeem_card_nft(ctx)
    }

    /// Pays a coin's creator fees to its creator, or to its crew by their shares. Anyone can call
    /// it. What the coin's account needs for its rent stays owed.
    ///
    /// For a crew, pass every member's wallet, in the order of the crew's record, as writable
    /// remaining accounts. A wallet passed read-only isn't paid, and its part stays owed. The
    /// creator's can't be: the claim names it as `creator` too, which is writable.
    pub fn public_claim_creator_fees(ctx: Context<PublicClaimCreatorFees>) -> Result<()> {
        handle_public_claim_creator_fees(ctx)
    }

    /// Pays a coin's venue fees to the treasury. Anyone can call it. What the coin's account needs
    /// for its rent stays owed.
    pub fn public_sweep_venue_fees(ctx: Context<PublicSweepVenueFees>) -> Result<()> {
        handle_public_sweep_venue_fees(ctx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::{
        CARD_AUTHORITY_ADDRESS, CARD_AUTHORITY_SEED, GLOBAL_CONFIG_ADDRESS, GLOBAL_CONFIG_SEED,
    };

    #[test]
    fn the_fixed_addresses_are_the_ones_their_seeds_give() {
        assert_eq!(ID, Pubkey::from_str_const(oc_math::ONLYCLANKERS_ID));
        for (address, seed) in [
            (GLOBAL_CONFIG_ADDRESS, GLOBAL_CONFIG_SEED),
            (CARD_AUTHORITY_ADDRESS, CARD_AUTHORITY_SEED),
        ] {
            assert_eq!(address, Pubkey::find_program_address(&[seed], &ID).0);
        }
    }
}
