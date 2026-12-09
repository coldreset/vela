//! Detached signatures for recipe files.
//!
//! A recipe may only be executed when it carries a signature this build trusts.
//! The scheme is the plain one every tool already speaks — RSA PKCS#1 v1.5 over
//! SHA-256 — so a recipe can be signed with `openssl dgst -sha256 -sign` and
//! checked here without pulling a crypto dependency onto the phone.
//!
//! The signature is checked against the whole padded block, not just the digest:
//! a signature that decodes to something with the right hash but the wrong
//! padding is refused too.

use std::cmp::Ordering;

use crate::sha256::sha256;

/// Modulus of the key recipe signatures are trusted against, big-endian hex.
/// The matching private key is not in this repository.
pub const RECIPE_MODULUS_HEX: &str = "B95ED44A41851805317FD1FFE81AB89421C9AC680C3DF8AEF335719C760AE4F0DDAE5464049263FB947340F885701355D61C9AB6C82029CFE8DA9479D5B5FADEED6439EB2F2137810D935A7FEB34C3C4F503B772449C528090FB4F68D53FEA2C860FA716596191EDB6B8742300745DC8B5C6F53A8C0FFEA02E289D9B3C541A84D0AECDB2C1489869920F41C0C39DDF627F354E3C4D2D9C226AE01A1C2036EC7E4551D93E29A9D1D7AC23ACF9A72A854F0AC1D2EE885DA737FD4F5B957BC89F9BE3B9FDC044F5BDB3EABB1BFCB7FA5EE665C119AC992A5B1CA6952452ECE21C952CF0268EE8DDEFC16096D5A067647D6670FFEDEC0507372477A0B9911177B6A5";

pub const RECIPE_EXPONENT: u32 = 65537;

/// The ASN.1 `DigestInfo` prefix for SHA-256, as PKCS#1 v1.5 requires.
const DIGEST_INFO: [u8; 19] = [
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigError {
    /// The key itself is unusable (bad hex, or too small for SHA-256).
    Key,
    /// The signature is not as long as the modulus.
    Length,
    /// The signature is not a number below the modulus.
    Range,
    /// What the signature decodes to is not the fixed PKCS#1 v1.5 block.
    Padding,
    /// The block is well formed but names a different file.
    Digest,
}

impl std::fmt::Display for SigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            SigError::Key => "the trusted key cannot be used",
            SigError::Length => "the signature is the wrong length for this key",
            SigError::Range => "the signature is not a number below the modulus",
            SigError::Padding => "the signature does not decode to a SHA-256 signature block",
            SigError::Digest => "the signature was made for different content",
        };
        f.write_str(text)
    }
}

/// Check a recipe against the key this build trusts.
pub fn verify_recipe(message: &[u8], signature: &[u8]) -> Result<(), SigError> {
    verify_with(RECIPE_MODULUS_HEX, RECIPE_EXPONENT, message, signature)
}

/// Check `signature` over `message` against an explicit key.
pub fn verify_with(
    modulus_hex: &str,
    exponent: u32,
    message: &[u8],
    signature: &[u8],
) -> Result<(), SigError> {
    let modulus = parse_hex(modulus_hex).ok_or(SigError::Key)?;
    let k = modulus.len();
    if signature.len() != k {
        return Err(SigError::Length);
    }
    let n = from_be(&modulus);
    let s = from_be(signature);
    if cmp(&s, &n) != Ordering::Less {
        return Err(SigError::Range);
    }
    let decoded = to_be(&mod_pow(&s, exponent, &n), k);
    let expected = encoded_message(k, &sha256(message)).ok_or(SigError::Key)?;
    // padding first, then the digest: the two failures mean different things
    let digest_at = k - 32;
    if decoded[..digest_at] != expected[..digest_at] {
        return Err(SigError::Padding);
    }
    if decoded[digest_at..] != expected[digest_at..] {
        return Err(SigError::Digest);
    }
    Ok(())
}

/// `00 01 FF…FF 00 DigestInfo || digest`, or `None` when the key is too small.
fn encoded_message(k: usize, digest: &[u8; 32]) -> Option<Vec<u8>> {
    let fill = k.checked_sub(3 + DIGEST_INFO.len() + digest.len())?;
    let mut out = Vec::with_capacity(k);
    out.push(0x00);
    out.push(0x01);
    out.extend(std::iter::repeat_n(0xffu8, fill));
    out.push(0x00);
    out.extend_from_slice(&DIGEST_INFO);
    out.extend_from_slice(digest);
    Some(out)
}

fn parse_hex(text: &str) -> Option<Vec<u8>> {
    if text.is_empty() || !text.len().is_multiple_of(2) {
        return None;
    }
    let digits: Vec<u8> = text.bytes().collect();
    let mut out = Vec::with_capacity(text.len() / 2);
    for pair in digits.chunks(2) {
        let hi = (pair[0] as char).to_digit(16)? as u8;
        let lo = (pair[1] as char).to_digit(16)? as u8;
        out.push(hi << 4 | lo);
    }
    Some(out)
}

/// Big-endian bytes into little-endian 64-bit limbs.
fn from_be(bytes: &[u8]) -> Vec<u64> {
    let mut limbs = vec![0u64; bytes.len().div_ceil(8)];
    for (i, byte) in bytes.iter().rev().enumerate() {
        limbs[i / 8] |= (*byte as u64) << ((i % 8) * 8);
    }
    limbs
}

/// Little-endian limbs back into `len` big-endian bytes.
fn to_be(limbs: &[u64], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    for (i, slot) in out.iter_mut().rev().enumerate() {
        let limb = limbs.get(i / 8).copied().unwrap_or(0);
        *slot = (limb >> ((i % 8) * 8)) as u8;
    }
    out
}

fn cmp(a: &[u64], b: &[u64]) -> Ordering {
    let len = a.len().max(b.len());
    for i in (0..len).rev() {
        let x = a.get(i).copied().unwrap_or(0);
        let y = b.get(i).copied().unwrap_or(0);
        if x != y {
            return x.cmp(&y);
        }
    }
    Ordering::Equal
}

/// `a -= b`, assuming `a >= b` and equal lengths.
fn sub_assign(a: &mut [u64], b: &[u64]) {
    let mut borrow = 0u64;
    for (i, limb) in a.iter_mut().enumerate() {
        let rhs = b.get(i).copied().unwrap_or(0);
        let (d1, o1) = limb.overflowing_sub(rhs);
        let (d2, o2) = d1.overflowing_sub(borrow);
        *limb = d2;
        borrow = (o1 | o2) as u64;
    }
}

fn mul(a: &[u64], b: &[u64]) -> Vec<u64> {
    let mut out = vec![0u64; a.len() + b.len()];
    for (i, x) in a.iter().enumerate() {
        let mut carry = 0u128;
        for (j, y) in b.iter().enumerate() {
            let cur = out[i + j] as u128 + (*x as u128) * (*y as u128) + carry;
            out[i + j] = cur as u64;
            carry = cur >> 64;
        }
        out[i + b.len()] = carry as u64;
    }
    out
}

/// `v mod n` by shift-and-subtract: slow, obvious, and only ever run on
/// signature-sized numbers.
fn rem(v: &[u64], n: &[u64]) -> Vec<u64> {
    let mut r = vec![0u64; n.len() + 1];
    for bit in (0..v.len() * 64).rev() {
        let carry = (v[bit / 64] >> (bit % 64)) & 1;
        let mut top = carry;
        for limb in r.iter_mut() {
            let next = *limb >> 63;
            *limb = (*limb << 1) | top;
            top = next;
        }
        if cmp(&r, n) != Ordering::Less {
            sub_assign(&mut r, n);
        }
    }
    r.truncate(n.len());
    r
}

fn mod_mul(a: &[u64], b: &[u64], n: &[u64]) -> Vec<u64> {
    rem(&mul(a, b), n)
}

fn mod_pow(base: &[u64], exponent: u32, n: &[u64]) -> Vec<u64> {
    let mut result = vec![0u64; n.len()];
    result[0] = 1;
    let mut acc = rem(base, n);
    let mut e = exponent;
    while e > 0 {
        if e & 1 == 1 {
            result = mod_mul(&result, &acc, n);
        }
        acc = mod_mul(&acc, &acc, n);
        e >>= 1;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "[recipe]\nname = \"selftest\"\n";

    /// `openssl dgst -sha256 -sign <the trusted key>` over `SAMPLE`.
    const SIGNED: &str = "63bf4f9a7c5d0ed55d7316ace5b143077ffac7286eb273d9d6a364acccfca18bf17fb98f54cb4bb025ee71d3f1c51e73f33777bc5e9bd0d47255f24759911de444e5855f4d02e5f659bc1c5fa4245698a16f40176e94898da8ab62f0269c3bdd8a2f505d84dfa3114dcb41c244ee9f548894ac5b97f9d508aa14c695dda7fd80327a9dae6c86a36eb4ccd112395957f0fdeebc07673addbb5f389a13904c3e31a97188183df97e69655ada84be66a48ef3ed476c5991f6b939d6f36af6c91ab41360732679ed692c6e479ef5b3438213d73a2e201461ad7c3163870c32718cb8cf82658cb6dee69186a258456f00c1678458c46cd04b77aad2cd5faa6641a707";

    /// The same file signed with a key this build does not trust.
    const OTHER_KEY: &str = "6c71240d13741fe5bae31504dcd22546bf21c5e71d8dc4336cbd14bc9126933a241b932f490ca724810d73010c964082ebdcd3a4677d44661ab849ac81b7616a60543da20bc5fbb40911d3b63169bb0022e675e93e3ca1e550256c4a687111de2bbc9be6d8f7759e16c202febefd215caf8c0889cd34c24218b71631795f924cfb1fe7b685820c371bf8b0c962aef3078373dd5bd18da6b1199de09a27a0d55cc6545a9298ab769ae3ca937902a622dd51237df0f0114e9b4d97e957473508ac23d3ebc171c081d12dd8dfdbe1b79f17e201c89ce6025d4b9b62695974312aa34e59ff25b936c0bc581fa4e9f12fd7f65fd930c80825deac88516aa1574f1283";

    fn bytes(hex: &str) -> Vec<u8> {
        parse_hex(hex).expect("fixture hex")
    }

    #[test]
    fn a_signature_from_the_trusted_key_verifies() {
        assert_eq!(verify_recipe(SAMPLE.as_bytes(), &bytes(SIGNED)), Ok(()));
    }

    #[test]
    fn one_changed_byte_in_the_file_fails_on_the_digest() {
        let tampered = "[recipe]\nname = \"selfiest\"\n";
        assert_eq!(
            verify_recipe(tampered.as_bytes(), &bytes(SIGNED)),
            Err(SigError::Digest)
        );
    }

    #[test]
    fn a_signature_from_another_key_is_refused() {
        assert!(verify_recipe(SAMPLE.as_bytes(), &bytes(OTHER_KEY)).is_err());
    }

    #[test]
    fn a_signature_of_the_wrong_length_is_refused() {
        let short = &bytes(SIGNED)[..255];
        assert_eq!(
            verify_recipe(SAMPLE.as_bytes(), short),
            Err(SigError::Length)
        );
    }

    #[test]
    fn a_signature_that_is_not_below_the_modulus_is_refused() {
        assert_eq!(
            verify_recipe(SAMPLE.as_bytes(), &vec![0xffu8; 256]),
            Err(SigError::Range)
        );
    }

    #[test]
    fn a_key_too_small_for_sha256_is_refused() {
        let tiny = "0000000000000000000000000000000000000000000000000000000000000001";
        let sig = vec![0u8; 32];
        assert_eq!(
            verify_with(tiny, RECIPE_EXPONENT, SAMPLE.as_bytes(), &sig),
            Err(SigError::Key)
        );
    }

    #[test]
    fn the_padded_block_is_built_the_way_pkcs1_says() {
        let block = encoded_message(64, &[0xab; 32]).expect("64 bytes is enough");
        assert_eq!(block.len(), 64);
        assert_eq!(&block[..3], &[0x00, 0x01, 0xff]);
        assert_eq!(block[64 - 32 - 19 - 1], 0x00);
        assert_eq!(&block[64 - 32..], &[0xab; 32]);
    }
}
