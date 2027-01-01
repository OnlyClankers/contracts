//! Every coin's mint address ends in `CLKR`.

use oc_math::mint_ends_in_clkr;

/// Decodes a base58 address that doesn't begin with `1`.
fn decode(address: &str) -> [u8; 32] {
    const ALPHABET: &[u8] = b"123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
    let mut bytes = [0u8; 32];
    for letter in address.bytes() {
        let mut carry = ALPHABET.iter().position(|&a| a == letter).unwrap();
        for byte in bytes.iter_mut().rev() {
            carry += 58 * usize::from(*byte);
            *byte = carry as u8;
            carry >>= 8;
        }
        assert_eq!(carry, 0, "more than 32 bytes");
    }
    bytes
}

#[test]
fn an_address_that_ends_in_clkr_is_accepted() {
    for address in [
        "7DYa348MV4aV6Zm4NAuzvUsEHbX2uUuN69fGP844CLKR",
        "5kUGB69ieyzk7G4238Ee9jqrP7kdQ5hNgFCwXrSyCLKR",
        "HB3JE7NXvDLaJaJmC2vHXFhmwKMoYMjLUpc5NRZPCLKR",
        "64or77LNgePDtZEEWfNaChJFvcS8kxPeufZdhxWCLKR",
        "GKhSKP184U2b72P5P5bgGiVXsbxTJ6KC8VmkWaZtCLKR",
    ] {
        assert!(mint_ends_in_clkr(&decode(address)), "{address}");
    }
}

#[test]
fn any_other_ending_is_refused() {
    for address in [
        "7DYa348MV4aV6Zm4NAuzvUsEHbX2uUuN69fGP844CLKQ",
        "7DYa348MV4aV6Zm4NAuzvUsEHbX2uUuN69fGP844CLKS",
        "7DYa348MV4aV6Zm4NAuzvUsEHbX2uUuN69fGP844DLKR",
        "7DYa348MV4aV6Zm4NAuzvUsEHbX2uUuN69fGP844CLkr",
        "7DYa348MV4aV6Zm4NAuzvUsEHbX2uUuN69fGP84CLANK",
    ] {
        assert!(!mint_ends_in_clkr(&decode(address)), "{address}");
    }
    assert!(!mint_ends_in_clkr(&[0; 32]));
}
