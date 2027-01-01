//! Metaplex Core's instructions and assets, by hand: `mpl-core` 0.12.1 doesn't support Anchor 1.
//!
//! Burning a card asks the coin's oracle account, which rejects it except during
//! `public_redeem_card_nft`. That instruction needs the holder's signature, so a burn delegate that
//! a holder has set can't burn a card alone. The collection has no permanent delegate.

use anchor_lang::prelude::*;
use anchor_lang::solana_program::instruction::{AccountMeta, Instruction};

pub const MPL_CORE_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("CoREENxT6tW1HoK8ypY1SxRMZTcVPm7R94rH4PZNhX7d");

const ASSET_V1_KEY: u8 = 1;
const UPDATE_AUTHORITY_COLLECTION: u8 = 2;

fn push_str(out: &mut Vec<u8>, s: &str) {
    out.extend_from_slice(&(s.len() as u32).to_le_bytes());
    out.extend_from_slice(s.as_bytes());
}

fn push_u32(out: &mut Vec<u8>, n: u32) {
    out.extend_from_slice(&n.to_le_bytes());
}

fn push_key(out: &mut Vec<u8>, k: &Pubkey) {
    out.extend_from_slice(k.as_ref());
}

/// Creates a collection. Its royalties of 0% are stated in the plugin that marketplaces read.
pub fn create_collection_v1(
    collection: &Pubkey,
    update_authority: &Pubkey,
    payer: &Pubkey,
    name: &str,
    uri: &str,
) -> Instruction {
    let mut args = Vec::with_capacity(64 + name.len() + uri.len());
    args.push(1); // CreateCollectionV1
    push_str(&mut args, name);
    push_str(&mut args, uri);
    args.push(1); // plugins: Some
    push_u32(&mut args, 1); // one plugin
    args.push(0); // Royalties
    args.extend_from_slice(&0u16.to_le_bytes()); // 0%
    push_u32(&mut args, 1); // one creator
    push_key(&mut args, update_authority);
    args.push(100); // with 100% of the royalties
    args.push(0); // rule set: None
    args.push(0); // plugin authority: None

    Instruction::new_with_bytes(
        MPL_CORE_PROGRAM_ID,
        &args,
        vec![
            AccountMeta::new(*collection, true),
            AccountMeta::new_readonly(*update_authority, true),
            AccountMeta::new(*payer, true),
            AccountMeta::new_readonly(anchor_lang::solana_program::system_program::id(), false),
        ],
    )
}

/// Makes Metaplex Core ask `oracle` before any card of the collection is burned.
pub fn add_collection_external_plugin_adapter_v1(
    collection: &Pubkey,
    authority: &Pubkey,
    payer: &Pubkey,
    oracle: &Pubkey,
) -> Instruction {
    let mut args = Vec::with_capacity(48);
    args.push(23); // AddCollectionExternalPluginAdapterV1
    args.push(1); // Oracle
    push_key(&mut args, oracle);
    args.push(0); // plugin authority: None
    push_u32(&mut args, 1); // one lifecycle check
    args.push(2); // on burn
    push_u32(&mut args, 0x4); // the oracle can reject
    args.push(0); // base address config: None
    args.push(0); // offset of the answer: None

    Instruction::new_with_bytes(
        MPL_CORE_PROGRAM_ID,
        &args,
        vec![
            AccountMeta::new(*collection, false),
            AccountMeta::new(*payer, true),
            AccountMeta::new_readonly(*authority, true),
            AccountMeta::new_readonly(anchor_lang::solana_program::system_program::id(), false),
            AccountMeta::new_readonly(MPL_CORE_PROGRAM_ID, false), // log wrapper: None
        ],
    )
}

/// Mints an asset into the collection with a list of attributes.
#[allow(clippy::too_many_arguments)]
pub fn create_v1(
    asset: &Pubkey,
    collection: &Pubkey,
    authority: &Pubkey,
    payer: &Pubkey,
    owner: &Pubkey,
    name: &str,
    uri: &str,
    attributes: &[(&str, String)],
) -> Instruction {
    let attrs_bytes: usize = attributes.iter().map(|(k, v)| 8 + k.len() + v.len()).sum();
    let mut args = Vec::with_capacity(32 + name.len() + uri.len() + attrs_bytes);
    args.push(0); // CreateV1
    args.push(0); // stored in an account
    push_str(&mut args, name);
    push_str(&mut args, uri);
    args.push(1); // plugins: Some
    push_u32(&mut args, 1); // one plugin
    args.push(6); // Attributes
    push_u32(&mut args, attributes.len() as u32);
    for (key, value) in attributes {
        push_str(&mut args, key);
        push_str(&mut args, value);
    }
    args.push(0); // plugin authority: None

    Instruction::new_with_bytes(
        MPL_CORE_PROGRAM_ID,
        &args,
        vec![
            AccountMeta::new(*asset, true),
            AccountMeta::new(*collection, false),
            AccountMeta::new_readonly(*authority, true),
            AccountMeta::new(*payer, true),
            AccountMeta::new_readonly(*owner, false),
            AccountMeta::new_readonly(MPL_CORE_PROGRAM_ID, false), // update authority: None
            AccountMeta::new_readonly(anchor_lang::solana_program::system_program::id(), false),
            AccountMeta::new_readonly(MPL_CORE_PROGRAM_ID, false), // log wrapper: None
        ],
    )
}

/// Burns an asset. `authority` is its holder.
pub fn burn_v1(
    asset: &Pubkey,
    collection: &Pubkey,
    payer: &Pubkey,
    authority: &Pubkey,
    oracle: &Pubkey,
) -> Instruction {
    let args = [12u8, 0]; // BurnV1, compression proof: None

    Instruction::new_with_bytes(
        MPL_CORE_PROGRAM_ID,
        &args,
        vec![
            AccountMeta::new(*asset, false),
            AccountMeta::new(*collection, false),
            AccountMeta::new(*payer, true),
            AccountMeta::new_readonly(*authority, true),
            AccountMeta::new_readonly(anchor_lang::solana_program::system_program::id(), false),
            AccountMeta::new_readonly(MPL_CORE_PROGRAM_ID, false), // log wrapper: None
            AccountMeta::new_readonly(*oracle, false),             // asked before the burn
        ],
    )
}

/// What a redeem needs to know about an asset.
pub(crate) struct AssetView<'a> {
    pub owner: Pubkey,
    pub collection: Pubkey,
    pub name: &'a str,
}

/// Reads the start of an asset: its kind, the owner, the kind of update authority and its address,
/// then the name. `None` unless it belongs to a collection.
pub(crate) fn parse_asset(data: &[u8]) -> Option<AssetView<'_>> {
    if data.len() < 70 || data[0] != ASSET_V1_KEY || data[33] != UPDATE_AUTHORITY_COLLECTION {
        return None;
    }
    let owner = Pubkey::new_from_array(data[1..33].try_into().ok()?);
    let collection = Pubkey::new_from_array(data[34..66].try_into().ok()?);
    let len = u32::from_le_bytes(data[66..70].try_into().ok()?) as usize;
    let end = 70usize.checked_add(len)?;
    let name = std::str::from_utf8(data.get(70..end)?).ok()?;
    Some(AssetView {
        owner,
        collection,
        name,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instructions_and_assets_match_metaplex_core() {
        let json: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/data/mpl-core.json"))
                .expect("the test data is valid JSON");
        let key = |name: &str| -> Pubkey { json["keys"][name].as_str().unwrap().parse().unwrap() };
        let bytes_of = |s: &str| -> Vec<u8> {
            (0..s.len() / 2)
                .map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap())
                .collect()
        };
        let metas = |name: &str| -> Vec<(Pubkey, bool, bool)> {
            json["instructions"][name]["accounts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|a| {
                    (
                        a["pubkey"].as_str().unwrap().parse().unwrap(),
                        a["signer"].as_bool().unwrap(),
                        a["writable"].as_bool().unwrap(),
                    )
                })
                .collect()
        };
        let compare = |got: &[AccountMeta], expected: &[(Pubkey, bool, bool)]| {
            assert_eq!(got.len(), expected.len(), "account count");
            for (got, want) in got.iter().zip(expected) {
                assert_eq!(&got.pubkey, &want.0, "pubkey");
                assert_eq!(got.is_signer, want.1, "signer");
                assert_eq!(got.is_writable, want.2, "writable");
            }
        };
        let data = |name: &str| -> Vec<u8> {
            bytes_of(json["instructions"][name]["data_hex"].as_str().unwrap())
        };

        let args = &json["instructions"]["create_collection_v1"]["args"];
        let name = args["name"].as_str().unwrap();
        let uri = args["uri"].as_str().unwrap();
        let ix = create_collection_v1(
            &key("collection"),
            &key("card_authority"),
            &key("payer"),
            name,
            uri,
        );
        assert_eq!(ix.data, data("create_collection_v1"));
        compare(&ix.accounts, &metas("create_collection_v1"));

        let ix = add_collection_external_plugin_adapter_v1(
            &key("collection"),
            &key("card_authority"),
            &key("payer"),
            &key("card_oracle"),
        );
        assert_eq!(ix.data, data("add_collection_oracle"));
        compare(&ix.accounts, &metas("add_collection_oracle"));

        let args = &json["instructions"]["create_v1"]["args"];
        let attributes: Vec<(&str, String)> = args["plugins"][0]["attributes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| {
                (
                    a["key"].as_str().unwrap(),
                    a["value"].as_str().unwrap().to_string(),
                )
            })
            .collect();
        let ix = create_v1(
            &key("asset"),
            &key("collection"),
            &key("card_authority"),
            &key("payer"),
            &key("owner"),
            args["name"].as_str().unwrap(),
            args["uri"].as_str().unwrap(),
            &attributes,
        );
        assert_eq!(ix.data, data("create_v1"));
        compare(&ix.accounts, &metas("create_v1"));

        let ix = burn_v1(
            &key("asset"),
            &key("collection"),
            &key("payer"),
            &key("owner"),
            &key("card_oracle"),
        );
        assert_eq!(ix.data, data("burn_v1"));
        compare(&ix.accounts, &metas("burn_v1"));

        let sample = bytes_of(json["sample_asset"]["account_hex"].as_str().unwrap());
        let view = parse_asset(&sample).expect("a real asset parses");
        assert_eq!(view.owner, key("owner"));
        assert_eq!(view.collection, key("collection"));
        assert_eq!(view.name, json["sample_asset"]["name"].as_str().unwrap());
        assert!(parse_asset(&sample[..69]).is_none());
        assert!(parse_asset(&[]).is_none());
        let mut wrong_key = sample.clone();
        wrong_key[0] = 9;
        assert!(parse_asset(&wrong_key).is_none());
        let mut without_collection = sample.clone();
        without_collection[33] = 1; // the update authority is an address
        assert!(parse_asset(&without_collection).is_none());
    }
}
