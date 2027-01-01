//! Metaplex Core's own instructions, for what a wallet or a marketplace does with a card NFT without the
//! OnlyClankers program, and a reader for Core's accounts.
//!
//! An instruction is one byte for its number, then its arguments in Borsh. An optional account that is left out is
//! Core's own address. They are written by hand because the `mpl-core` crate needs older versions of the Solana
//! crates than LiteSVM.

use crate::harness::mpl_core_id;
use litesvm::LiteSVM;
use solana_address::Address;
use solana_instruction::{AccountMeta, Instruction};
use solana_sdk_ids::system_program;

/// `MplCoreError::InvalidAuthority`: what Core answers when a plugin disapproves.
pub(crate) const INVALID_AUTHORITY: u32 = 9;

/// `MplCoreError::NoApprovals`: nobody with a right to the action signed.
pub(crate) const NO_APPROVALS: u32 = 26;

/// `MplCoreError::MissingExternalPluginAdapterAccount`: the oracle isn't among the accounts.
pub(crate) const MISSING_EXTERNAL_PLUGIN_ADAPTER_ACCOUNT: u32 = 34;

/// The flat fee that Core adds to a new asset's rent. A burn leaves one byte, its rent and this fee in the account.
/// Later, anybody can have the fee paid to Metaplex with Core's `CollectV1`.
pub(crate) const CREATE_FEE: u64 = 1_500_000;

// The numbers of Core's instructions.
const CREATE_V1: u8 = 0;
const CREATE_COLLECTION_V1: u8 = 1;
const ADD_PLUGIN_V1: u8 = 2;
const UPDATE_PLUGIN_V1: u8 = 6;
const BURN_V1: u8 = 12;
const TRANSFER_V1: u8 = 14;
const UPDATE_V2: u8 = 30;
const EXECUTE_V1: u8 = 31;

// The numbers of Core's plugins.
pub(crate) const ROYALTIES_PLUGIN: u8 = 0;
pub(crate) const FREEZE_DELEGATE_PLUGIN: u8 = 1;
pub(crate) const BURN_DELEGATE_PLUGIN: u8 = 2;
pub(crate) const TRANSFER_DELEGATE_PLUGIN: u8 = 3;
pub(crate) const PERMANENT_BURN_DELEGATE_PLUGIN: u8 = 8;

/// The authority of a plugin is a fixed address.
pub(crate) const AUTHORITY_ADDRESS: u8 = 3;

// The options of an asset's update authority.
const UPDATE_AUTHORITY_ADDRESS: u8 = 1;
const UPDATE_AUTHORITY_COLLECTION: u8 = 2;

/// A Borsh string: its length as a little-endian u32, then its bytes.
pub(crate) fn borsh_string(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + s.len());
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
    out
}

/// The account, or Core's own address, which stands for none.
fn optional(address: Option<&Address>) -> AccountMeta {
    match address {
        Some(address) => AccountMeta::new(*address, false),
        None => AccountMeta::new_readonly(mpl_core_id(), false),
    }
}

/// A collection whose update authority is the payer. `burn_delegate` can burn every asset in it.
pub(crate) fn create_collection_v1(
    collection: &Address,
    payer: &Address,
    burn_delegate: Option<&Address>,
) -> Instruction {
    let mut args = vec![CREATE_COLLECTION_V1];
    args.extend_from_slice(&borsh_string("cards"));
    args.extend_from_slice(&borsh_string("https://example.com/cards.json"));
    match burn_delegate {
        Some(delegate) => {
            args.push(1); // plugins: Some
            args.extend_from_slice(&1u32.to_le_bytes()); // one plugin
            args.push(PERMANENT_BURN_DELEGATE_PLUGIN);
            args.push(1); // plugin authority: Some
            args.push(AUTHORITY_ADDRESS);
            args.extend_from_slice(delegate.as_ref());
        }
        None => args.push(0), // plugins: None
    }
    Instruction::new_with_bytes(
        mpl_core_id(),
        &args,
        vec![
            AccountMeta::new(*collection, true),
            AccountMeta::new(*payer, true), // update authority
            AccountMeta::new(*payer, true),
            AccountMeta::new_readonly(system_program::id(), false),
        ],
    )
}

/// An asset without plugins that belongs to the payer.
pub(crate) fn create_v1(
    asset: &Address,
    collection: Option<&Address>,
    payer: &Address,
    update_authority: Option<&Address>,
    name: &str,
) -> Instruction {
    let mut args = vec![CREATE_V1];
    args.push(0); // data_state: AccountState
    args.extend_from_slice(&borsh_string(name));
    args.extend_from_slice(&borsh_string("https://example.com/card.json"));
    args.push(0); // plugins: None
    Instruction::new_with_bytes(
        mpl_core_id(),
        &args,
        vec![
            AccountMeta::new(*asset, true),
            optional(collection),
            optional(None), // authority: the payer
            AccountMeta::new(*payer, true),
            AccountMeta::new(*payer, false), // owner
            optional(update_authority),
            AccountMeta::new_readonly(system_program::id(), false),
            optional(None), // log wrapper
        ],
    )
}

/// Moves an asset of the payer that is in no collection into `new_collection`.
pub(crate) fn move_into_collection(
    asset: &Address,
    payer: &Address,
    new_collection: &Address,
) -> Instruction {
    let mut args = vec![UPDATE_V2];
    args.push(0); // new name: None
    args.push(0); // new uri: None
    args.push(1); // new update authority: Some
    args.push(UPDATE_AUTHORITY_COLLECTION);
    args.extend_from_slice(new_collection.as_ref());
    Instruction::new_with_bytes(
        mpl_core_id(),
        &args,
        vec![
            AccountMeta::new(*asset, false),
            optional(None), // the collection that it is in
            AccountMeta::new(*payer, true),
            optional(None), // authority: the payer
            AccountMeta::new(*new_collection, false),
            AccountMeta::new_readonly(system_program::id(), false),
            optional(None), // log wrapper
        ],
    )
}

/// A burn that `signer` signs and pays for. `extra` follows the other accounts: Core looks for the oracle there.
pub(crate) fn burn_v1(
    asset: &Address,
    collection: &Address,
    signer: &Address,
    extra: &[Address],
) -> Instruction {
    let mut accounts = vec![
        AccountMeta::new(*asset, false),
        AccountMeta::new(*collection, false),
        AccountMeta::new(*signer, true),
        AccountMeta::new_readonly(*signer, true),
        AccountMeta::new_readonly(system_program::id(), false),
        optional(None), // log wrapper
    ];
    for address in extra {
        accounts.push(AccountMeta::new_readonly(*address, false));
    }

    let args = vec![BURN_V1, 0]; // compression proof: None
    Instruction::new_with_bytes(mpl_core_id(), &args, accounts)
}

/// `extra` follows the other accounts: Core looks for the oracle there.
pub(crate) fn transfer_v1(
    asset: &Address,
    collection: &Address,
    payer: &Address,
    authority: &Address,
    new_owner: &Address,
    extra: &[Address],
) -> Instruction {
    let mut accounts = vec![
        AccountMeta::new(*asset, false),
        AccountMeta::new_readonly(*collection, false),
        AccountMeta::new(*payer, true),
        AccountMeta::new_readonly(*authority, true),
        AccountMeta::new(*new_owner, false),
        AccountMeta::new_readonly(system_program::id(), false),
        optional(None), // log wrapper
    ];
    for address in extra {
        accounts.push(AccountMeta::new_readonly(*address, false));
    }

    let args = vec![TRANSFER_V1, 0]; // compression proof: None
    Instruction::new_with_bytes(mpl_core_id(), &args, accounts)
}

/// The accounts of an instruction that adds or changes a plugin of an asset.
fn plugin_accounts(asset: &Address, collection: &Address, signer: &Address) -> Vec<AccountMeta> {
    vec![
        AccountMeta::new(*asset, false),
        AccountMeta::new(*collection, false),
        AccountMeta::new(*signer, true),
        optional(None), // authority: the signer
        AccountMeta::new_readonly(system_program::id(), false),
        optional(None), // log wrapper
    ]
}

/// The owner adds one of the plugins that an owner may add. `delegate` gets the power over it, or else the owner.
pub(crate) fn add_plugin_v1(
    asset: &Address,
    collection: &Address,
    owner: &Address,
    plugin: u8,
    plugin_data: &[u8],
    delegate: Option<&Address>,
) -> Instruction {
    let mut args = vec![ADD_PLUGIN_V1, plugin];
    args.extend_from_slice(plugin_data);
    match delegate {
        Some(delegate) => {
            args.push(1); // plugin authority: Some
            args.push(AUTHORITY_ADDRESS);
            args.extend_from_slice(delegate.as_ref());
        }
        None => args.push(0),
    }
    Instruction::new_with_bytes(
        mpl_core_id(),
        &args,
        plugin_accounts(asset, collection, owner),
    )
}

/// Freezes or unfreezes an asset. `signer` has the power over its freeze plugin.
pub(crate) fn set_frozen(
    asset: &Address,
    collection: &Address,
    signer: &Address,
    frozen: bool,
) -> Instruction {
    Instruction::new_with_bytes(
        mpl_core_id(),
        &[UPDATE_PLUGIN_V1, FREEZE_DELEGATE_PLUGIN, u8::from(frozen)],
        plugin_accounts(asset, collection, signer),
    )
}

/// The wallet that Core gives an asset. Core signs for it in `execute_v1`.
pub(crate) fn wallet_of_asset(asset: &Address) -> Address {
    Address::find_program_address(&[b"mpl-core-execute", asset.as_ref()], &mpl_core_id()).0
}

/// The owner of an asset without a collection has the asset's wallet sign `inner`.
pub(crate) fn execute_v1(asset: &Address, owner: &Address, inner: &Instruction) -> Instruction {
    let wallet = wallet_of_asset(asset);
    let mut accounts = vec![
        AccountMeta::new(*asset, false),
        optional(None), // collection
        AccountMeta::new_readonly(wallet, false),
        AccountMeta::new(*owner, true),
        optional(None), // authority: the owner, who pays
        AccountMeta::new_readonly(system_program::id(), false),
        AccountMeta::new_readonly(inner.program_id, false),
    ];
    accounts.extend(inner.accounts.iter().map(|meta| AccountMeta {
        is_signer: meta.is_signer && meta.pubkey != wallet,
        ..meta.clone()
    }));
    let mut args = vec![EXECUTE_V1];
    args.extend_from_slice(&(inner.data.len() as u32).to_le_bytes());
    args.extend_from_slice(&inner.data);
    Instruction::new_with_bytes(mpl_core_id(), &args, accounts)
}

/// Who can change an asset.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum UpdateAuthority {
    Address(Address),
    Collection(Address),
}

/// The start of an asset or of a collection as Core stores it. The plugins follow behind it.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct CoreAccount {
    /// None for a collection, which has no owner.
    pub(crate) owner: Option<Address>,
    pub(crate) update_authority: UpdateAuthority,
    pub(crate) name: String,
    pub(crate) uri: String,
}

/// Reads the asset or the collection at `address`, and returns the account's bytes too.
pub(crate) fn read_core_account(svm: &LiteSVM, address: &Address) -> (CoreAccount, Vec<u8>) {
    let account = svm.get_account(address).expect("the account of Core");
    assert_eq!(account.owner, mpl_core_id(), "it belongs to Core");
    let data = account.data;
    let address_at =
        |at: usize| Address::new_from_array(data[at..at + 32].try_into().expect("32 bytes"));
    let string_at = |at: usize| {
        let len = u32::from_le_bytes(data[at..at + 4].try_into().expect("4 bytes")) as usize;
        let text = String::from_utf8(data[at + 4..at + 4 + len].to_vec()).expect("UTF-8");
        (text, at + 4 + len)
    };
    let (owner, update_authority, name_at) = match data[0] {
        1 => {
            let update_authority = match data[33] {
                UPDATE_AUTHORITY_ADDRESS => UpdateAuthority::Address(address_at(34)),
                UPDATE_AUTHORITY_COLLECTION => UpdateAuthority::Collection(address_at(34)),
                other => panic!("update authority of kind {other}"),
            };
            (Some(address_at(1)), update_authority, 66)
        }
        5 => (None, UpdateAuthority::Address(address_at(1)), 33),
        other => panic!("neither an asset nor a collection: kind {other}"),
    };
    let (name, uri_at) = string_at(name_at);
    let (uri, _) = string_at(uri_at);
    let start = CoreAccount {
        owner,
        update_authority,
        name,
        uri,
    };
    (start, data)
}
