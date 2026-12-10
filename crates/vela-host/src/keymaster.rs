//! Unwrapping the key that protects `/data`.
//!
//! `/data` cannot be mounted until the volume key is back in the clear, and
//! that key is not on disk in the clear: `/metadata/vold/metadata_encryption/key`
//! keeps it sealed in `encrypted_key`, bound to the random `secdiscardable`
//! file next to it.
//!
//! The seal is not a hardware secret. From `system/vold/KeyStorage.cpp`:
//!
//! ```text
//! secdiscardable_hash = SHA512(prefix_secdiscardable || secdiscardable)
//! appId               = secdiscardable_hash || stretched_secret
//! wrapping_key        = SHA512(prefix_keygen || appId)[..32]
//! encrypted_key       = nonce(12) || AES-256-GCM(wrapping_key, plaintext) || tag(16)
//! ```
//!
//! Both prefixes are NUL-padded to one SHA-512 block (128 bytes) before hashing,
//! which is how `hashWithPrefix` personalises them. With no lock screen
//! password the stretching file says `nopassword`, the stretched secret is
//! empty, and the whole chain is reproducible from the directory itself.
//!
//! What comes out is either the volume key itself or, on builds that seal it
//! through Keymaster, a key blob that the key service accepts as a key. This
//! module stops at the plaintext and says which shape it got, so the caller
//! never has to guess.

use std::path::{Path, PathBuf};

use crate::aes_gcm::aes256_gcm_decrypt;
use crate::sha512::sha512;

/// Bytes of GCM nonce in front of the sealed key.
pub const NONCE_BYTES: usize = 12;
/// Bytes of GCM tag behind the sealed key.
pub const TAG_BYTES: usize = 16;
/// Bytes of an AES-256 key.
pub const KEY_BYTES: usize = 32;

/// One SHA-512 block, the width the prefixes are padded to.
const BLOCK_BYTES: usize = 128;

/// Prefix for the secdiscardable hash.
const PREFIX_SECDISCARDABLE: &str = "Android secdiscardable SHA512";
/// Prefix for the key wrapping key derivation.
const PREFIX_KEYGEN: &str = "Android key wrapping key generation SHA512";

/// Stretching value written when the volume has no lock screen password.
pub const STRETCH_NOPASSWORD: &str = "nopassword";
/// Stretching value that passes the secret through unchanged.
pub const STRETCH_NONE: &str = "none";
/// The only key directory version this format knows.
pub const VERSION: &str = "1";

/// Where Android keeps the key directory of the metadata-encrypted volume.
pub const METADATA_KEY_DIR: &str = "/metadata/vold/metadata_encryption/key";

/// Everything that can go wrong between the key directory and a usable key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The directory is missing a file or cannot be read.
    Read(String, String),
    /// `version` is not the format this code implements.
    Version(String),
    /// The `stretching` value needs a secret this tool cannot supply.
    Stretching(String),
    /// `encrypted_key` is too short to hold a nonce and a tag.
    Short(usize),
    /// The GCM tag did not verify: the wrapping key is wrong.
    Tag,
    /// The plaintext is not a usable key.
    Empty,
}

impl Error {
    /// One line for the diagnosis screen.
    pub fn zh(&self) -> String {
        match self {
            Error::Read(name, why) => format!("读不到 {name}：{why}"),
            Error::Version(found) => format!("密钥目录版本是 {found}，这条链路只认 {VERSION}"),
            Error::Stretching(found) => format!("这项解锁方式需要密码（{found}），无密码读不了"),
            Error::Short(len) => format!("encrypted_key 只有 {len} 字节，装不下 nonce 和 tag"),
            Error::Tag => "解封失败：推导出的包装密钥不对（tag 校验不过）".to_string(),
            Error::Empty => "解封出来是空的".to_string(),
        }
    }

    /// The same line in English.
    pub fn en(&self) -> String {
        match self {
            Error::Read(name, why) => format!("cannot read {name}: {why}"),
            Error::Version(found) => {
                format!("key directory version {found}, this chain only knows {VERSION}")
            }
            Error::Stretching(found) => {
                format!("this unlock method needs the password ({found})")
            }
            Error::Short(len) => {
                format!("encrypted_key is {len} bytes, too short for nonce and tag")
            }
            Error::Tag => "unsealing failed: the derived wrapping key is wrong".to_string(),
            Error::Empty => "unsealing produced nothing".to_string(),
        }
    }
}

/// `hashWithPrefix` from `KeyStorage.cpp`: the prefix, NUL-padded to a SHA-512
/// block, hashed together with the data.
pub fn hashed_with_prefix(prefix: &str, data: &[u8]) -> [u8; 64] {
    let mut block = vec![0u8; BLOCK_BYTES];
    let bytes = prefix.as_bytes();
    let take = bytes.len().min(BLOCK_BYTES);
    block[..take].copy_from_slice(&bytes[..take]);
    block.extend_from_slice(data);
    sha512(&block)
}

/// The secdiscardable hash: the first half of the app id.
pub fn secdiscardable_hash(secdiscardable: &[u8]) -> [u8; 64] {
    hashed_with_prefix(PREFIX_SECDISCARDABLE, secdiscardable)
}

/// The candidate app ids, in the order the field names say.
///
/// `hashWithPrefix` is a plain `SHA512(prefix || data)` in AOSP; the padded
/// variant is here because early work assumed the prefix occupied a whole
/// SHA-512 block. Which one the device actually used is decided by trying each
/// against `begin`, so the tool does not have to guess.
pub fn app_id_candidates(secdiscardable: &[u8]) -> Vec<(&'static str, Vec<u8>)> {
    let padded = hashed_with_prefix(PREFIX_SECDISCARDABLE, secdiscardable).to_vec();
    let mut flat = PREFIX_SECDISCARDABLE.as_bytes().to_vec();
    flat.extend_from_slice(secdiscardable);
    let raw = sha512(&flat).to_vec();
    let bare = sha512(secdiscardable).to_vec();
    vec![
        ("padded-128", padded),
        ("prefix-raw", raw),
        ("no-prefix", bare),
    ]
}

/// The secret as `stretchSecret` leaves it.
///
/// `nopassword` keeps it empty, `none` passes it through, anything else is a
/// stretching scheme (scrypt and friends) this tool does not implement.
fn stretched(stretching: &str, secret: &[u8]) -> Result<Vec<u8>, Error> {
    match stretching {
        STRETCH_NOPASSWORD => Ok(Vec::new()),
        STRETCH_NONE => Ok(secret.to_vec()),
        other => Err(Error::Stretching(other.to_string())),
    }
}

/// `appId`: the secdiscardable hash followed by the stretched secret.
pub fn app_id(secdiscardable: &[u8], stretching: &str, secret: &[u8]) -> Result<Vec<u8>, Error> {
    let mut app_id = secdiscardable_hash(secdiscardable).to_vec();
    app_id.extend_from_slice(&stretched(stretching, secret)?);
    Ok(app_id)
}

/// The AES-256 key the `encrypted_key` blob is sealed with.
pub fn wrapping_key(app_id: &[u8]) -> [u8; KEY_BYTES] {
    let digest = hashed_with_prefix(PREFIX_KEYGEN, app_id);
    let mut key = [0u8; KEY_BYTES];
    key.copy_from_slice(&digest[..KEY_BYTES]);
    key
}

/// Unseal `encrypted_key`: nonce, ciphertext, tag.
pub fn unseal(encrypted_key: &[u8], app_id: &[u8]) -> Result<Vec<u8>, Error> {
    if encrypted_key.len() < NONCE_BYTES + TAG_BYTES {
        return Err(Error::Short(encrypted_key.len()));
    }
    let key = wrapping_key(app_id);
    let nonce = &encrypted_key[..NONCE_BYTES];
    let sealed = &encrypted_key[NONCE_BYTES..];
    let plaintext = aes256_gcm_decrypt(&key, nonce, &[], sealed).map_err(|_| Error::Tag)?;
    if plaintext.is_empty() {
        return Err(Error::Empty);
    }
    Ok(plaintext)
}

/// The files of one key directory, as they sit on disk.
#[derive(Debug, Clone)]
pub struct KeySet {
    /// Directory the files came from.
    pub dir: PathBuf,
    /// `version`, trimmed.
    pub version: String,
    /// `stretching`, trimmed.
    pub stretching: String,
    /// `secdiscardable`, the full 16 KiB of randomness.
    pub secdiscardable: Vec<u8>,
    /// `encrypted_key`, sealed.
    pub encrypted_key: Vec<u8>,
    /// `keymaster_key_blob`, when the build wrote one.
    pub keymaster_key_blob: Option<Vec<u8>>,
}

fn read(dir: &Path, name: &str) -> Result<Vec<u8>, Error> {
    std::fs::read(dir.join(name))
        .map_err(|why| Error::Read(format!("{}/{name}", dir.display()), why.to_string()))
}

fn read_text(dir: &Path, name: &str) -> Result<String, Error> {
    let bytes = read(dir, name)?;
    Ok(String::from_utf8_lossy(&bytes).trim().to_string())
}

/// Read a key directory, refusing a version this code does not implement.
pub fn read_key_dir(dir: &Path) -> Result<KeySet, Error> {
    let version = read_text(dir, "version")?;
    if version != VERSION {
        return Err(Error::Version(version));
    }
    Ok(KeySet {
        dir: dir.to_path_buf(),
        version,
        stretching: read_text(dir, "stretching")?,
        secdiscardable: read(dir, "secdiscardable")?,
        encrypted_key: read(dir, "encrypted_key")?,
        keymaster_key_blob: std::fs::read(dir.join("keymaster_key_blob")).ok(),
    })
}

/// What came out of the seal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Unsealed {
    /// A bare key, ready for the `dm-default-key` target.
    Key(Vec<u8>),
    /// A key service blob: the key service has to unwrap this one further.
    KeyBlob(Vec<u8>),
}

impl Unsealed {
    /// The bytes, whichever shape they are.
    pub fn bytes(&self) -> &[u8] {
        match self {
            Unsealed::Key(bytes) | Unsealed::KeyBlob(bytes) => bytes,
        }
    }

    /// One line for the diagnosis screen.
    pub fn zh(&self) -> String {
        match self {
            Unsealed::Key(bytes) => format!("拿到卷密钥本身（{} 字节）", bytes.len()),
            Unsealed::KeyBlob(bytes) => {
                format!(
                    "解封出 {} 字节的密钥服务 blob，还要再交给 Keymaster 一次",
                    bytes.len()
                )
            }
        }
    }
}

/// Everything the volume key needs, straight from a key directory.
pub fn volume_key(keys: &KeySet, secret: &[u8]) -> Result<Unsealed, Error> {
    let app_id = app_id(&keys.secdiscardable, &keys.stretching, secret)?;
    let plaintext = unseal(&keys.encrypted_key, &app_id)?;
    // A bare AES key is the shape that can go into the mapping right away; the
    // longer blob is what Keymaster-produced seals leave behind.
    let shape = if plaintext.len() == KEY_BYTES {
        Unsealed::Key(plaintext)
    } else {
        Unsealed::KeyBlob(plaintext)
    };
    Ok(shape)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aes_gcm::aes256_gcm_encrypt;

    fn seal(app_id: &[u8], plaintext: &[u8]) -> Vec<u8> {
        let key = wrapping_key(app_id);
        let nonce = [7u8; NONCE_BYTES];
        let mut sealed = nonce.to_vec();
        sealed.extend_from_slice(&aes256_gcm_encrypt(&key, &nonce, &[], plaintext).unwrap());
        sealed
    }

    #[test]
    fn the_prefix_is_padded_to_one_sha512_block() {
        let short = hashed_with_prefix(PREFIX_KEYGEN, &[]);
        let mut manual = vec![0u8; BLOCK_BYTES];
        manual[..PREFIX_KEYGEN.len()].copy_from_slice(PREFIX_KEYGEN.as_bytes());
        assert_eq!(short, sha512(&manual));
    }

    #[test]
    fn a_sealed_key_comes_back_out() {
        let app_id = app_id(&[3u8; 16], STRETCH_NOPASSWORD, &[]).unwrap();
        assert_eq!(app_id.len(), 64);
        let sealed = seal(&app_id, &[0x5au8; KEY_BYTES]);
        assert_eq!(unseal(&sealed, &app_id).unwrap(), vec![0x5au8; KEY_BYTES]);
    }

    #[test]
    fn a_wrong_app_id_fails_the_tag_instead_of_returning_bytes() {
        let sealed = seal(&[0u8; 64], &[1u8; KEY_BYTES]);
        assert_eq!(unseal(&sealed, &[9u8; 64]), Err(Error::Tag));
    }

    #[test]
    fn a_short_blob_is_reported_before_any_crypto() {
        assert_eq!(unseal(&[0u8; 8], &[0u8; 64]), Err(Error::Short(8)));
    }

    #[test]
    fn a_password_protected_volume_is_named_not_guessed() {
        assert_eq!(
            app_id(&[0u8; 8], "scrypt", b"hunter2"),
            Err(Error::Stretching("scrypt".to_string()))
        );
        assert!(Error::Stretching("scrypt".to_string())
            .zh()
            .contains("密码"));
    }

    #[test]
    fn stretch_none_appends_the_secret() {
        let with = app_id(&[0u8; 8], STRETCH_NONE, b"abc").unwrap();
        let without = app_id(&[0u8; 8], STRETCH_NOPASSWORD, &[]).unwrap();
        assert_eq!(with.len(), without.len() + 3);
        assert_eq!(&with[64..], b"abc");
    }

    #[test]
    fn a_volume_key_and_a_key_blob_are_told_apart() {
        let keys = KeySet {
            dir: PathBuf::from("/nonexistent"),
            version: VERSION.to_string(),
            stretching: STRETCH_NOPASSWORD.to_string(),
            secdiscardable: vec![1u8; 32],
            encrypted_key: Vec::new(),
            keymaster_key_blob: None,
        };
        let app = app_id(&keys.secdiscardable, &keys.stretching, &[]).unwrap();
        let mut keyed = keys.clone();
        keyed.encrypted_key = seal(&app, &[2u8; KEY_BYTES]);
        assert!(matches!(volume_key(&keyed, &[]).unwrap(), Unsealed::Key(_)));

        let mut blobbed = keys;
        blobbed.encrypted_key = seal(&app, &[2u8; 238]);
        assert!(matches!(
            volume_key(&blobbed, &[]).unwrap(),
            Unsealed::KeyBlob(_)
        ));
    }
}
