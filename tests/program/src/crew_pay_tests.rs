//! Claims of creator fees for a crew. Each member gets its part on its own: one that can't be paid stays owed and
//! never holds up the others.

use crate::card_tests::{
    card_authority_address, card_set_address, card_vault_address, init_card_set,
};
use crate::events::{expect_crew_fees_claimed, CrewFeesClaimedEvent};
use crate::harness::{
    advance_slots, current_slot, event_authority_address, expect_error_named,
    global_config_address, mpl_core_id, program_id, send, send_all,
};
use crate::hook_setup::oc_hook_program_id;
use crate::ix::{
    admin_restore_creator_fees, buy, crew_address, public_claim_creator_fees,
    venue_redirect_creator_fees, LaunchArgs,
};
use crate::launch_tests::{launch_ix, launch_mint};
use crate::setup::{
    admit, associated_token_address, associated_token_program_id, card_collection_address,
    card_oracle_address, coin_address, coin_offsets, fixture, lamports_of, pack_vault_address,
    patch_account_data, read_coin, read_crew, set_lamports, token_2022_program_id, COIN_LEN,
};
use crate::substitution_tests::expect_wrong_account;
use litesvm::types::TransactionResult;
use litesvm::LiteSVM;
use oc_math::{LAUNCH_FEE_SLOTS, SOL};
use solana_address::Address;
use solana_instruction::Instruction;
use solana_keypair::{Keypair, Signer};

pub(crate) struct CrewLaunch {
    pub(crate) svm: LiteSVM,
    pub(crate) launch_auth: Keypair,
    /// The agent that launches the coin.
    pub(crate) lead: Keypair,
    admin: Keypair,
    fee_redirect_key: Keypair,
}

pub(crate) fn launch_fixture() -> CrewLaunch {
    let mut f = fixture();
    let lead = crate::launch_vectors::key(0xc9);
    f.env.svm.airdrop(&lead.pubkey(), 30 * SOL).expect("SOL");
    admit(&mut f, &lead);
    CrewLaunch {
        svm: f.env.svm,
        launch_auth: f.launch_key,
        lead,
        admin: f.env.admin,
        fee_redirect_key: f.fee_redirect_key,
    }
}

/// A new wallet with SOL in it, which can be paid any amount.
pub(crate) fn member(f: &mut CrewLaunch) -> Keypair {
    let member = Keypair::new();
    f.svm.airdrop(&member.pubkey(), SOL).expect("SOL");
    member
}

pub(crate) fn send_launch(f: &mut CrewLaunch, args: &LaunchArgs) -> TransactionResult {
    let instruction = launch_ix(&f.lead.pubkey(), &f.launch_auth.pubkey(), 0, args);
    send(&mut f.svm, &f.lead, instruction, &[&f.launch_auth])
}

/// A launch without a crew.
pub(crate) fn plain_args() -> LaunchArgs {
    LaunchArgs {
        name: "Crew Pay".to_string(),
        ticker: "CPAY".to_string(),
        image_hash: [3u8; 32],
        description_hash: [5u8; 32],
        dev_buy_lamports: 0,
        min_dev_tokens_out: 0,
        crew: None,
    }
}

pub(crate) fn crew_args(members: &[(Address, u16)]) -> LaunchArgs {
    LaunchArgs {
        crew: Some(members.to_vec()),
        ..plain_args()
    }
}

/// Launches the lead's first coin with a crew and returns its mint.
pub(crate) fn launch_crew(f: &mut CrewLaunch, members: &[(Address, u16)]) -> Address {
    send_launch(f, &crew_args(members)).expect("the launch");
    launch_mint(&f.lead.pubkey(), 0)
}

/// Gives the coin creator fees, as trades would.
pub(crate) fn accrue_creator_fees(svm: &mut LiteSVM, coin: &Address, fees: u64) {
    let creator_fees = read_coin(svm, coin).creator_fees + fees;
    let lamports = lamports_of(svm, coin) + fees;
    patch_account_data(
        svm,
        coin,
        coin_offsets::CREATOR_FEES,
        &creator_fees.to_le_bytes(),
    );
    set_lamports(svm, coin, lamports);
}

/// A coin with a crew, whose members are named in every claim.
struct Crew {
    f: CrewLaunch,
    mint: Address,
    coin: Address,
    wallets: Vec<Address>,
}

impl Crew {
    /// The first member is the lead. The others are the wallets given here.
    fn new(lead_share_bps: u16, others: &[(Address, u16)]) -> Self {
        let mut f = launch_fixture();
        let mut members = vec![(f.lead.pubkey(), lead_share_bps)];
        members.extend_from_slice(others);
        let mint = launch_crew(&mut f, &members);
        Self {
            coin: coin_address(&mint),
            mint,
            wallets: members.into_iter().map(|(wallet, _)| wallet).collect(),
            f,
        }
    }

    fn earn(&mut self, fees: u64) {
        accrue_creator_fees(&mut self.f.svm, &self.coin, fees);
    }

    fn claim_for(&self, wallets: &[Address]) -> Instruction {
        let record = crew_address(&self.mint);
        public_claim_creator_fees(&self.coin, &self.f.lead.pubkey(), Some(&record), wallets)
    }

    /// Anybody can send a claim, so a stranger does.
    fn send(&mut self, instructions: &[Instruction]) -> TransactionResult {
        let stranger = Keypair::new();
        self.f.svm.airdrop(&stranger.pubkey(), SOL).expect("SOL");
        send_all(&mut self.f.svm, &stranger, instructions, &[])
    }

    fn claim(&mut self) -> TransactionResult {
        let claim = self.claim_for(&self.wallets);
        self.send(&[claim])
    }

    /// Claims and checks what each member receives and is still owed, in the event, the wallets and the record.
    #[track_caller]
    fn expect_claim(&mut self, paid: &[u64], owed: &[u64], left: u64) {
        let before: Vec<u64> = self.lamports();
        let seq = read_coin(&self.f.svm, &self.coin).event_seq;
        let meta = self.claim().expect("the claim");
        let payments = self.wallets.iter().zip(paid).zip(owed);
        let wanted = CrewFeesClaimedEvent {
            mint: self.mint,
            payments: payments
                .map(|((w, paid), owed)| (*w, *paid, *owed))
                .collect(),
            creator_fees_after: left,
            slot: current_slot(&self.f.svm),
            seq,
        };
        assert_eq!(expect_crew_fees_claimed(&meta), wanted);
        let received: Vec<u64> = self
            .lamports()
            .iter()
            .zip(before)
            .map(|(a, b)| a - b)
            .collect();
        assert_eq!(received, paid);
        assert_eq!(self.owed(), owed);
        assert_eq!(read_coin(&self.f.svm, &self.coin).creator_fees, left);
        let rent = self.f.svm.minimum_balance_for_rent_exemption(COIN_LEN);
        let held = read_coin(&self.f.svm, &self.coin).held_for_pool;
        assert_eq!(lamports_of(&self.f.svm, &self.coin), rent + left + held);
    }

    /// What each member is owed, by the records of the crew and of the coin.
    fn owed(&self) -> Vec<u64> {
        let creator_fees = read_coin(&self.f.svm, &self.coin).creator_fees;
        read_crew(&self.f.svm, &self.mint).owed(creator_fees)
    }

    /// The claim fails with this error and moves nothing.
    #[track_caller]
    fn expect_refused(&mut self, instructions: &[Instruction], error: &str) {
        let before = (self.lamports(), self.f.svm.get_account(&self.coin));
        expect_error_named(self.send(instructions), error);
        assert!((self.lamports(), self.f.svm.get_account(&self.coin)) == before);
    }

    fn lamports(&self) -> Vec<u64> {
        self.wallets
            .iter()
            .map(|wallet| lamports_of(&self.f.svm, wallet))
            .collect()
    }

    fn redirect(&mut self) {
        let key = self.f.fee_redirect_key.pubkey();
        let record = crew_address(&self.mint);
        let redirect = venue_redirect_creator_fees(&key, &self.coin, Some(&record));
        let signers = [&self.f.fee_redirect_key];
        send(&mut self.f.svm, &self.f.lead, redirect, &signers).expect("the redirect");
    }

    fn end_redirect(&mut self) {
        let restore = admin_restore_creator_fees(&self.f.admin.pubkey(), &self.coin);
        let signers = [&self.f.admin];
        send(&mut self.f.svm, &self.f.lead, restore, &signers).expect("the end");
    }
}

/// A wallet that can be paid any amount.
fn funded(crew: &mut Crew, wallet: &Address) {
    crew.f.svm.airdrop(wallet, SOL).expect("SOL");
}

/// Each part is rounded down. The lamport that is left stays in the coin and isn't enough for another claim.
#[test]
fn a_claim_pays_every_member_its_share() {
    let [a, b] = [(); 2].map(|_| Address::new_unique());
    let mut crew = Crew::new(3_333, &[(a, 3_333), (b, 3_334)]);
    funded(&mut crew, &a);
    funded(&mut crew, &b);
    crew.earn(1_000_001);
    crew.expect_claim(&[333_300, 333_300, 333_400], &[0, 0, 0], 1);
    let again = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[again], "NothingToPay");
}

/// Rounding each claim down on its own would leave a lamport of every hundred behind.
#[test]
fn many_small_claims_pay_a_crew_what_one_large_claim_would() {
    let [a, b] = [(); 2].map(|_| Address::new_unique());
    let mut crew = Crew::new(3_333, &[(a, 3_333), (b, 3_334)]);
    funded(&mut crew, &a);
    funded(&mut crew, &b);
    let before = crew.lamports();
    for _ in 0..100 {
        crew.earn(100);
        crew.claim().expect("a claim");
    }
    let received: Vec<u64> = crew
        .lamports()
        .iter()
        .zip(before)
        .map(|(a, b)| a - b)
        .collect();
    assert_eq!(received, [3_333, 3_333, 3_334]);
    assert_eq!(read_coin(&crew.f.svm, &crew.coin).creator_fees, 0);
}

/// One lamport can't be split in two. It stays, and the next one pays both members.
#[test]
fn a_claim_too_small_to_pay_anyone_is_refused_and_keeps_the_lamport() {
    let other = Address::new_unique();
    let mut crew = Crew::new(5_000, &[(other, 5_000)]);
    funded(&mut crew, &other);
    crew.earn(1);
    let claim = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[claim], "NothingToPay");
    crew.earn(1);
    crew.expect_claim(&[1, 1], &[0, 0], 0);
}

/// The second claim in a transaction finds nothing, and its refusal undoes the first.
#[test]
fn two_claims_in_one_transaction_pay_nothing_twice() {
    let other = Address::new_unique();
    let mut crew = Crew::new(5_000, &[(other, 5_000)]);
    funded(&mut crew, &other);
    crew.earn(10_000);
    let claim = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[claim.clone(), claim], "NothingToPay");
    crew.expect_claim(&[5_000, 5_000], &[0, 0], 0);
}

/// Otherwise anybody could have the members' parts paid to other wallets.
#[test]
fn a_claim_names_the_crews_record_and_every_member_in_its_order() {
    let [a, b] = [(); 2].map(|_| Address::new_unique());
    let mut crew = Crew::new(4_000, &[(a, 3_000), (b, 3_000)]);
    funded(&mut crew, &a);
    funded(&mut crew, &b);
    crew.earn(10_000);
    let lead = crew.f.lead.pubkey();
    let stranger = Address::new_unique();
    for wallets in [
        vec![],
        vec![lead, a],
        vec![lead, b, a],
        vec![lead, a, stranger],
        vec![lead, a, b, stranger],
    ] {
        let claim = crew.claim_for(&wallets);
        crew.expect_refused(&[claim], "CrewAccountsMismatch");
    }

    // The claim of a coin without a crew would pay the creator alone.
    let for_one = public_claim_creator_fees(&crew.coin, &lead, None, &[]);
    crew.expect_refused(&[for_one], "CrewAccountsMismatch");

    // The crew of the lead's next coin would pay the stranger.
    let args = crew_args(&[(lead, 1), (stranger, 9_999)]);
    let next = launch_ix(&lead, &crew.f.launch_auth.pubkey(), 1, &args);
    let signers = [&crew.f.launch_auth];
    send(&mut crew.f.svm, &crew.f.lead, next, &signers).expect("the next coin");
    let of_the_next = crew_address(&launch_mint(&lead, 1));
    let wallets = [lead, stranger];
    let claim = public_claim_creator_fees(&crew.coin, &lead, Some(&of_the_next), &wallets);
    let before = crew.lamports();
    expect_wrong_account(crew.send(&[claim]));
    assert_eq!(crew.lamports(), before);

    crew.expect_claim(&[4_000, 3_000, 3_000], &[0, 0, 0], 0);
}

/// Anybody can send a claim, also one that passes a member's wallet read-only, so that it can't be paid.
#[test]
fn a_member_passed_read_only_stays_owed_and_the_next_claim_pays_it() {
    let other = Address::new_unique();
    let mut crew = Crew::new(6_000, &[(other, 4_000)]);
    funded(&mut crew, &other);
    crew.earn(10_000);
    let before = crew.lamports();
    let mut claim = crew.claim_for(&crew.wallets);
    let last = claim.accounts.last_mut().expect("the last member");
    last.is_writable = false;
    crew.send(&[claim]).expect("a claim");
    assert_eq!(crew.lamports(), [before[0] + 6_000, before[1]]);
    assert_eq!(crew.owed(), [0, 4_000]);
    crew.expect_claim(&[0, 4_000], &[0, 0], 0);
}

/// Addresses that aren't anybody's wallet: the ones that Solana reserves for itself, programs, the address that destroys
/// what it receives, the ones our program signs with, its settings, and all accounts of the coin.
fn not_wallets(mint: &Address) -> Vec<Address> {
    let mut list: Vec<Address> = agave_reserved_account_keys::ReservedAccountKeys::all_keys_iter()
        .map(|key| Address::new_from_array(key.to_bytes()))
        .collect();
    let (coin, card_set) = (coin_address(mint), card_set_address(mint));
    list.extend([
        program_id(),
        global_config_address(),
        event_authority_address(),
        card_authority_address(),
        oc_hook_program_id(),
        token_2022_program_id(),
        associated_token_program_id(),
        mpl_core_id(),
        solana_sdk_ids::incinerator::id(),
        *mint,
        coin,
        crew_address(mint),
        associated_token_address(&coin, mint),
        pack_vault_address(mint),
        card_set,
        card_vault_address(&card_set, mint),
        card_collection_address(mint),
        card_oracle_address(mint),
    ]);
    list.sort_unstable();
    list.dedup();
    list
}

/// Not every address can be paid. The creator gets its part whoever else is in the crew, on the curve and in the pool.
#[test]
fn no_member_holds_up_the_creators_part() {
    let mut f = fixture();
    f.config.pack_share_bps = 1_000;
    let settings = f.config.clone();
    crate::admin_tests::change(&mut f.env, &settings).expect("a pack share");
    let creator = crate::launch_vectors::key(0xc9);
    let wallet = creator.pubkey();
    f.env.svm.airdrop(&wallet, 30 * SOL).expect("SOL");
    admit(&mut f, &creator);
    let mint = launch_mint(&wallet, 0);
    let coin = coin_address(&mint);
    let start = f.env.svm.clone();
    for member in not_wallets(&mint) {
        f.env.svm = start.clone();
        let args = crew_args(&[(wallet, 5_000), (member, 5_000)]);
        let launch = launch_ix(&wallet, &f.launch_key.pubkey(), 0, &args);
        let launched = send(&mut f.env.svm, &creator, launch, &[&f.launch_key]);
        assert!(
            launched.is_ok(),
            "a crew with {member}: {:?}",
            launched.err()
        );
        advance_slots(&mut f.env.svm, LAUNCH_FEE_SLOTS);

        let (mut earned, mut left, mut received) = (0, 0, 0);
        for (lamports, phase) in [(SOL / 2, 0), (SOL, 1)] {
            let buy = buy(&wallet, &mint, lamports, 0);
            send(&mut f.env.svm, &creator, buy, &[]).expect("the buy");
            if phase == 1 {
                init_card_set(&mut f, &mint);
            }
            let books = read_coin(&f.env.svm, &coin);
            assert_eq!(books.phase, phase);
            earned += books.creator_fees - left;
            let before = lamports_of(&f.env.svm, &wallet);
            let record = crew_address(&mint);
            let claim = public_claim_creator_fees(&coin, &wallet, Some(&record), &[wallet, member]);
            let claimed = send(&mut f.env.svm, &f.env.payer, claim, &[]);
            assert!(
                claimed.is_ok(),
                "a claim with {member}: {:?}",
                claimed.err()
            );
            received += lamports_of(&f.env.svm, &wallet) - before;
            assert_eq!(received, earned / 2, "with {member} in the crew");
            left = read_coin(&f.env.svm, &coin).creator_fees;
        }
    }
}

/// A shared wallet is often an address of a program, which signs for it. Nobody has its key, but it can be paid.
#[test]
fn a_member_can_be_the_wallet_of_another_program() {
    let wallet = crate::hook_setup::helper_address();
    let mut crew = Crew::new(5_000, &[(wallet, 5_000)]);
    funded(&mut crew, &wallet);
    crew.earn(10_000);
    crew.expect_claim(&[5_000, 5_000], &[0, 0], 0);
}

/// Nobody could take the lamports out of a program again. Its part stays owed.
#[test]
fn a_member_that_is_a_program_is_never_paid() {
    let program = crate::hook_setup::cpi_helper_program_id();
    let mut crew = Crew::new(5_000, &[(program, 5_000)]);
    crate::hook_setup::deploy_cpi_helper(&mut crew.f.svm);
    crew.earn(10_000);
    crew.expect_claim(&[5_000, 0], &[0, 5_000], 5_000);
    let again = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[again], "NothingToPay");
}

/// A coin would pay itself, the crew's record and the settings would keep what they receive, and Solana stops a claim
/// that pays the program's event authority. The part of such a member stays owed, and a redirect still takes it.
#[test]
fn a_member_that_is_an_account_onlyclankers_owns_or_its_event_authority_is_never_paid() {
    let mint = launch_mint(&crate::launch_vectors::key(0xc9).pubkey(), 0);
    for address in [
        coin_address(&mint),
        crew_address(&mint),
        global_config_address(),
        event_authority_address(),
    ] {
        let mut crew = Crew::new(5_000, &[(address, 5_000)]);
        let lead = crew.f.lead.pubkey();
        assert_eq!(crew.mint, mint);
        let empty = lamports_of(&crew.f.svm, &crew.coin);
        crew.earn(SOL);
        let before = lamports_of(&crew.f.svm, &lead);

        let claimed = crew.claim();
        assert!(claimed.is_ok(), "with {address}: {:?}", claimed.err());
        let event = expect_crew_fees_claimed(&claimed.expect("the claim"));
        assert_eq!(
            event.payments,
            [(lead, SOL / 2, 0), (address, 0, SOL / 2)],
            "with {address}"
        );
        assert_eq!(lamports_of(&crew.f.svm, &lead), before + SOL / 2);
        assert_eq!(crew.owed(), [0, SOL / 2]);
        assert_eq!(read_coin(&crew.f.svm, &crew.coin).creator_fees, SOL / 2);
        assert_eq!(lamports_of(&crew.f.svm, &crew.coin), empty + SOL / 2);

        crew.redirect();
        let coin = read_coin(&crew.f.svm, &crew.coin);
        assert_eq!((coin.creator_fees, coin.held_for_pool), (0, SOL / 2));
    }
}

/// Solana lets no wallet hold less than the rent of an empty account. A wallet that doesn't exist yet is paid as soon
/// as its part covers that rent, and not with one lamport less.
#[test]
fn a_new_wallet_is_paid_from_the_rent_of_an_empty_account_on() {
    let mut crew = Crew::new(5_000, &[(Address::new_unique(), 5_000)]);
    let rent = crew.f.svm.minimum_balance_for_rent_exemption(0);
    crew.earn(2 * (rent - 1));
    crew.expect_claim(&[rent - 1, 0], &[0, rent - 1], rent - 1);
    crew.earn(2);
    crew.expect_claim(&[1, rent], &[0, 0], 0);
    let nothing = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[nothing], "NothingToPay");
}

/// Both wallets are empty, and neither part covers the rent of an empty account.
#[test]
fn a_claim_that_can_pay_nobody_is_refused_and_a_later_one_pays_everybody() {
    let other = Address::new_unique();
    let mut crew = Crew::new(6_000, &[(other, 4_000)]);
    let lead = crew.f.lead.pubkey();
    set_lamports(&mut crew.f.svm, &lead, 0);
    crew.earn(10_000);
    let claim = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[claim], "NothingToPay");
    funded(&mut crew, &lead);
    funded(&mut crew, &other);
    crew.expect_claim(&[6_000, 4_000], &[0, 0], 0);
}

/// A redirect takes the unclaimed fees, with what members are still owed of them. When it ends, the crew shares what
/// comes in from then on.
#[test]
fn a_redirect_takes_what_the_crew_is_owed_and_later_fees_are_shared_again() {
    let unpaid = Address::new_unique();
    let mut crew = Crew::new(7_000, &[(unpaid, 3_000)]);
    crew.earn(100_000);
    crew.expect_claim(&[70_000, 0], &[0, 30_000], 30_000);
    crew.earn(5_000);

    crew.redirect();
    let coin = read_coin(&crew.f.svm, &crew.coin);
    assert_eq!((coin.creator_fees, coin.held_for_pool), (0, 35_000));
    assert_eq!(crew.owed(), [0, 0]);
    let claim = crew.claim_for(&crew.wallets);
    crew.expect_refused(&[claim], "NothingToPay");

    crew.end_redirect();
    crew.earn(20_000);
    crew.expect_claim(&[14_000, 0], &[0, 6_000], 6_000);
    funded(&mut crew, &unpaid);
    crew.expect_claim(&[0, 6_000], &[0, 0], 0);
}
