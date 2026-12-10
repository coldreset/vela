//! AES-256-GCM（FIPS-197 分组密码 + SP 800-38D 认证加密模式）。
//!
//! 用途单一：解开 vold 的 metadata 加密块（`sealed = 密文 || 16 字节 tag`）。
//! 因此这里只实现加密方向的分组密码 —— GCM 的计数器模式和 GHASH 都只用
//! `E_K(...)`，逆密码轮一次也不会被调用，写它只是多一份可能写错、却永远
//! 测不到的表。
//!
//! 三个刻意的取舍：
//! 1. GHASH 用 4 位查表（32 个半字节位置 × 16 项），表本身由 SP 800-38D
//!    算法 1 的逐位乘法构造，测试再用逐位路径交叉验证一遍。逐位乘法写得
//!    清楚但慢 20 倍左右，metadata 一次要啃几十 KiB，值得上表。
//! 2. tag 比较是 xor 累加，循环里没有提前 return —— 长度是公开信息，内容
//!    不是，提前 return 会把"前几字节对不对"泄漏给调用方之外的观察者。
//! 3. 非 12 字节 nonce 走标准派生路径（GHASH 补齐 + 长度块），不是拒绝。
//!    Android 侧目前都发 12 字节，但 metadata 解包的输入来自磁盘，长度是
//!    不可信的，这里必须两种都能算。

/// AES 分组长度，字节。
const BLOCK: usize = 16;

/// GCM 认证标签长度，字节。这里固定 16，短 tag 会削弱认证强度。
const TAG: usize = 16;

/// 明文长度上限：2^39 - 256 比特，即 2^36 - 32 字节（SP 800-38D 5.2.1.1）。
const MAX_TEXT: usize = (1usize << 36) - 32;

/// AES 的 S 盒，由 GF(2^8) 上求逆再仿射变换得到，这里直接列常量。
const SBOX: [u8; 256] = [
    0x63, 0x7c, 0x77, 0x7b, 0xf2, 0x6b, 0x6f, 0xc5, 0x30, 0x01, 0x67, 0x2b, 0xfe, 0xd7, 0xab, 0x76,
    0xca, 0x82, 0xc9, 0x7d, 0xfa, 0x59, 0x47, 0xf0, 0xad, 0xd4, 0xa2, 0xaf, 0x9c, 0xa4, 0x72, 0xc0,
    0xb7, 0xfd, 0x93, 0x26, 0x36, 0x3f, 0xf7, 0xcc, 0x34, 0xa5, 0xe5, 0xf1, 0x71, 0xd8, 0x31, 0x15,
    0x04, 0xc7, 0x23, 0xc3, 0x18, 0x96, 0x05, 0x9a, 0x07, 0x12, 0x80, 0xe2, 0xeb, 0x27, 0xb2, 0x75,
    0x09, 0x83, 0x2c, 0x1a, 0x1b, 0x6e, 0x5a, 0xa0, 0x52, 0x3b, 0xd6, 0xb3, 0x29, 0xe3, 0x2f, 0x84,
    0x53, 0xd1, 0x00, 0xed, 0x20, 0xfc, 0xb1, 0x5b, 0x6a, 0xcb, 0xbe, 0x39, 0x4a, 0x4c, 0x58, 0xcf,
    0xd0, 0xef, 0xaa, 0xfb, 0x43, 0x4d, 0x33, 0x85, 0x45, 0xf9, 0x02, 0x7f, 0x50, 0x3c, 0x9f, 0xa8,
    0x51, 0xa3, 0x40, 0x8f, 0x92, 0x9d, 0x38, 0xf5, 0xbc, 0xb6, 0xda, 0x21, 0x10, 0xff, 0xf3, 0xd2,
    0xcd, 0x0c, 0x13, 0xec, 0x5f, 0x97, 0x44, 0x17, 0xc4, 0xa7, 0x7e, 0x3d, 0x64, 0x5d, 0x19, 0x73,
    0x60, 0x81, 0x4f, 0xdc, 0x22, 0x2a, 0x90, 0x88, 0x46, 0xee, 0xb8, 0x14, 0xde, 0x5e, 0x0b, 0xdb,
    0xe0, 0x32, 0x3a, 0x0a, 0x49, 0x06, 0x24, 0x5c, 0xc2, 0xd3, 0xac, 0x62, 0x91, 0x95, 0xe4, 0x79,
    0xe7, 0xc8, 0x37, 0x6d, 0x8d, 0xd5, 0x4e, 0xa9, 0x6c, 0x56, 0xf4, 0xea, 0x65, 0x7a, 0xae, 0x08,
    0xba, 0x78, 0x25, 0x2e, 0x1c, 0xa6, 0xb4, 0xc6, 0xe8, 0xdd, 0x74, 0x1f, 0x4b, 0xbd, 0x8b, 0x8a,
    0x70, 0x3e, 0xb5, 0x66, 0x48, 0x03, 0xf6, 0x0e, 0x61, 0x35, 0x57, 0xb9, 0x86, 0xc1, 0x1d, 0x9e,
    0xe1, 0xf8, 0x98, 0x11, 0x69, 0xd9, 0x8e, 0x94, 0x9b, 0x1e, 0x87, 0xe9, 0xce, 0x55, 0x28, 0xdf,
    0x8c, 0xa1, 0x89, 0x0d, 0xbf, 0xe6, 0x42, 0x68, 0x41, 0x99, 0x2d, 0x0f, 0xb0, 0x54, 0xbb, 0x16,
];

/// 轮常量：x^(i-1) 在 GF(2^8) 里的值放在 32 位字的最高字节。
/// AES-256 每 8 个字才用一次，索引最多到 7。
const RCON: [u32; 8] = [
    0x0100_0000,
    0x0200_0000,
    0x0400_0000,
    0x0800_0000,
    0x1000_0000,
    0x2000_0000,
    0x4000_0000,
    0x8000_0000,
];

/// GF(2^128) 的约简常数，对应多项式 x^128 + x^7 + x^2 + x + 1。
const GF_R: u128 = 0xe100_0000_0000_0000_0000_0000_0000_0000;

/// 解密 AES-256-GCM；`sealed` = 密文 || 16 字节 tag。
///
/// tag 校验不通过返回 `Err("tag")`，此时不会返回任何明文（不泄露部分解密
/// 结果）；`nonce` 为空返回 `Err("nonce")`；密文超过 GCM 长度上限返回
/// `Err("length")`。
pub fn aes256_gcm_decrypt(
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    sealed: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if nonce.is_empty() {
        return Err("nonce");
    }
    if sealed.len() < TAG {
        return Err("tag");
    }
    let (ct, tag) = sealed.split_at(sealed.len() - TAG);
    if ct.len() > MAX_TEXT {
        return Err("length");
    }

    let cipher = Aes256::new(key);
    let ghash_key = GhashKey::new(cipher.hash_subkey());
    let j0 = counter_start(&ghash_key, nonce);

    let expected = cipher.tag(&ghash_key, j0, aad, ct);
    if !constant_time_eq(&expected, tag) {
        return Err("tag");
    }

    let mut out = ct.to_vec();
    cipher.apply_keystream(j0, &mut out);
    Ok(out)
}

/// 仅用于测试与自检：加密并返回 密文||tag。
pub fn aes256_gcm_encrypt(
    key: &[u8; 32],
    nonce: &[u8],
    aad: &[u8],
    plain: &[u8],
) -> Result<Vec<u8>, &'static str> {
    if nonce.is_empty() {
        return Err("nonce");
    }
    if plain.len() > MAX_TEXT {
        return Err("length");
    }

    let cipher = Aes256::new(key);
    let ghash_key = GhashKey::new(cipher.hash_subkey());
    let j0 = counter_start(&ghash_key, nonce);

    let mut sealed = plain.to_vec();
    cipher.apply_keystream(j0, &mut sealed);
    let tag = cipher.tag(&ghash_key, j0, aad, &sealed);
    sealed.extend_from_slice(&tag);
    Ok(sealed)
}

/// AES-256 加密方向：只要 60 个轮密钥字，不需要逆密码轮。
struct Aes256 {
    /// 15 组轮密钥，每组 4 个字。
    rk: [u32; 60],
}

impl Aes256 {
    /// FIPS-197 5.2 的密钥扩展。Nk = 8、Nr = 14，共 60 个字。
    fn new(key: &[u8; 32]) -> Self {
        let mut rk = [0u32; 60];
        for (i, slot) in rk.iter_mut().take(8).enumerate() {
            let mut word = [0u8; 4];
            word.copy_from_slice(&key[i * 4..i * 4 + 4]);
            *slot = u32::from_be_bytes(word);
        }
        for i in 8..60 {
            let mut temp = rk[i - 1];
            if i % 8 == 0 {
                // 每 8 个字：字节循环左移、过 S 盒、再异或轮常量。
                temp = sub_word(temp.rotate_left(8)) ^ RCON[i / 8 - 1];
            } else if i % 8 == 4 {
                // AES-256 特有：中间那次只过 S 盒，不加轮常量。
                temp = sub_word(temp);
            }
            rk[i] = rk[i - 8] ^ temp;
        }
        Self { rk }
    }

    /// GHASH 的子密钥 H = E_K(0^128)。
    fn hash_subkey(&self) -> u128 {
        let mut block = [0u8; BLOCK];
        self.encrypt_block(&mut block);
        u128::from_be_bytes(block)
    }

    /// 加密一个 16 字节块。状态按 FIPS-197 的列优先布局：`s[4c + r]`。
    fn encrypt_block(&self, block: &mut [u8; BLOCK]) {
        let mut s = *block;
        add_round_key(&mut s, &self.rk[0..4]);
        for round in 1..14 {
            sub_bytes(&mut s);
            shift_rows(&mut s);
            mix_columns(&mut s);
            add_round_key(&mut s, &self.rk[4 * round..4 * round + 4]);
        }
        // 末轮不做列混淆。
        sub_bytes(&mut s);
        shift_rows(&mut s);
        add_round_key(&mut s, &self.rk[56..60]);
        *block = s;
    }

    /// GCM 的计数器模式：从 J0 开始 inc32，逐块异或。
    fn apply_keystream(&self, j0: u128, data: &mut [u8]) {
        let mut counter = j0;
        for chunk in data.chunks_mut(BLOCK) {
            counter = inc32(counter);
            let mut block = counter.to_be_bytes();
            self.encrypt_block(&mut block);
            for (byte, key) in chunk.iter_mut().zip(block.iter()) {
                *byte ^= key;
            }
        }
    }

    /// 计算认证标签：GHASH 之后再和 E_K(J0) 异或。
    fn tag(&self, ghash_key: &GhashKey, j0: u128, aad: &[u8], ct: &[u8]) -> [u8; TAG] {
        let s = ghash(ghash_key, aad, ct);
        let mut mask = j0.to_be_bytes();
        self.encrypt_block(&mut mask);
        for (slot, byte) in mask.iter_mut().zip(s.to_be_bytes().iter()) {
            *slot ^= byte;
        }
        mask
    }
}

/// S 盒替换，作用在状态的全部 16 字节上。
fn sub_bytes(s: &mut [u8; BLOCK]) {
    for byte in s.iter_mut() {
        *byte = SBOX[*byte as usize];
    }
}

/// 行移位：第 r 行循环左移 r 个位置。
fn shift_rows(s: &mut [u8; BLOCK]) {
    let old = *s;
    for c in 0..4 {
        for r in 0..4 {
            s[4 * c + r] = old[4 * ((c + r) % 4) + r];
        }
    }
}

/// 列混淆：每列乘固定多项式 3x^3 + x^2 + x + 2。
fn mix_columns(s: &mut [u8; BLOCK]) {
    for c in 0..4 {
        let a = [s[4 * c], s[4 * c + 1], s[4 * c + 2], s[4 * c + 3]];
        s[4 * c] = xtime(a[0]) ^ (xtime(a[1]) ^ a[1]) ^ a[2] ^ a[3];
        s[4 * c + 1] = a[0] ^ xtime(a[1]) ^ (xtime(a[2]) ^ a[2]) ^ a[3];
        s[4 * c + 2] = a[0] ^ a[1] ^ xtime(a[2]) ^ (xtime(a[3]) ^ a[3]);
        s[4 * c + 3] = (xtime(a[0]) ^ a[0]) ^ a[1] ^ a[2] ^ xtime(a[3]);
    }
}

/// 轮密钥加：第 c 列异或第 c 个字。
fn add_round_key(s: &mut [u8; BLOCK], round_key: &[u32]) {
    for (c, word) in round_key.iter().take(4).enumerate() {
        let bytes = word.to_be_bytes();
        for r in 0..4 {
            s[4 * c + r] ^= bytes[r];
        }
    }
}

/// 在 GF(2^8) 里乘 2（模 x^8 + x^4 + x^3 + x + 1）。
fn xtime(byte: u8) -> u8 {
    if byte & 0x80 != 0 {
        (byte << 1) ^ 0x1b
    } else {
        byte << 1
    }
}

/// 对 32 位字逐字节过 S 盒。
fn sub_word(word: u32) -> u32 {
    let bytes = word.to_be_bytes();
    let mut out = 0u32;
    for byte in bytes {
        out = (out << 8) | SBOX[byte as usize] as u32;
    }
    out
}

/// SP 800-38D 算法 1 的逐位乘法，同时充当查表实现的参考模型。
fn gf_mul_bitwise(x: u128, y: u128) -> u128 {
    let mut z = 0u128;
    let mut v = y;
    for i in 0..128 {
        if (x >> (127 - i)) & 1 == 1 {
            z ^= v;
        }
        // 乘 x 在 GCM 的位序里就是右移一位，低位溢出时补约简常数。
        let overflow = v & 1;
        v >>= 1;
        if overflow == 1 {
            v ^= GF_R;
        }
    }
    z
}

/// GHASH 的 4 位查表：`table[i][nibble]` 是 H 与"第 i 个半字节取值 nibble"的积。
///
/// 因为乘法对异或线性，任意块 `B` 的积等于 32 个半字节贡献的异或，
/// 于是每块只需 32 次查表加异或，而不是 128 轮移位。
struct GhashKey {
    table: [[u128; 16]; 32],
}

impl GhashKey {
    fn new(h: u128) -> Self {
        let mut table = [[0u128; 16]; 32];
        for (i, row) in table.iter_mut().enumerate() {
            for (value, slot) in row.iter_mut().enumerate().skip(1) {
                *slot = gf_mul_bitwise(h, (value as u128) << (4 * i));
            }
        }
        Self { table }
    }

    fn mul(&self, block: u128) -> u128 {
        let mut z = 0u128;
        for (i, row) in self.table.iter().enumerate() {
            z ^= row[((block >> (4 * i)) & 0xf) as usize];
        }
        z
    }
}

/// 把任意长度（含 0）的数据按 16 字节喂进 GHASH，末块补 0。
fn absorb(key: &GhashKey, y0: u128, data: &[u8]) -> u128 {
    let mut y = y0;
    for chunk in data.chunks(BLOCK) {
        let mut block = [0u8; BLOCK];
        block[..chunk.len()].copy_from_slice(chunk);
        y = key.mul(y ^ u128::from_be_bytes(block));
    }
    y
}

/// GHASH(A || C || 长度块)，长度块是 64 位 AAD 比特数 + 64 位密文比特数。
fn ghash(key: &GhashKey, aad: &[u8], ct: &[u8]) -> u128 {
    let y = absorb(key, 0, aad);
    let y = absorb(key, y, ct);
    let mut lengths = [0u8; BLOCK];
    lengths[..8].copy_from_slice(&((aad.len() as u64) * 8).to_be_bytes());
    lengths[8..].copy_from_slice(&((ct.len() as u64) * 8).to_be_bytes());
    key.mul(y ^ u128::from_be_bytes(lengths))
}

/// 计数器初值 J0：12 字节 nonce 直接拼 0x00000001，其余长度走 GHASH 派生。
fn counter_start(key: &GhashKey, nonce: &[u8]) -> u128 {
    if nonce.len() == 12 {
        let mut block = [0u8; BLOCK];
        block[..12].copy_from_slice(nonce);
        block[15] = 1;
        return u128::from_be_bytes(block);
    }
    // 非 12 字节：J0 = GHASH(nonce || 填充 || 0^64 || [len(nonce)]_64)。
    let y = absorb(key, 0, nonce);
    let mut lengths = [0u8; BLOCK];
    lengths[8..].copy_from_slice(&((nonce.len() as u64) * 8).to_be_bytes());
    key.mul(y ^ u128::from_be_bytes(lengths))
}

/// 计数器递增只动最低 32 位，高 96 位是 nonce 派生的部分，必须保持不变。
fn inc32(block: u128) -> u128 {
    let low = (block & 0xffff_ffff) as u32;
    (block & !0xffff_ffffu128) | low.wrapping_add(1) as u128
}

/// 常量时间比较：循环里不提前退出，差异只累积到一个字节里。
fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn unhex(text: &str) -> Vec<u8> {
        let clean: Vec<u8> = text
            .bytes()
            .filter(|byte| !byte.is_ascii_whitespace())
            .collect();
        assert!(clean.len().is_multiple_of(2), "十六进制长度必须是偶数");
        let mut out = Vec::with_capacity(clean.len() / 2);
        for pair in clean.chunks(2) {
            let hi = (pair[0] as char).to_digit(16).expect("十六进制数字") as u8;
            let lo = (pair[1] as char).to_digit(16).expect("十六进制数字") as u8;
            out.push((hi << 4) | lo);
        }
        out
    }

    fn hex(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut s = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            s.push(DIGITS[(byte >> 4) as usize] as char);
            s.push(DIGITS[(byte & 0x0f) as usize] as char);
        }
        s
    }

    fn key() -> [u8; 32] {
        let bytes = unhex("feffe9928665731c6d6a8f9467308308feffe9928665731c6d6a8f9467308308");
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes);
        key
    }

    const P64: &str = "d9313225f88406e5a55909c5aff5269a\
                       86a7a9531534f7da2e4c303d8a318a72\
                       1c3c0c95956809532fcf0e2449a6b525\
                       b16aedf5aa0de657ba637b391aafd255";

    const A20: &str = "feedfacedeadbeeffeedfacedeadbeefabaddad2";

    #[test]
    fn aes256_block_matches_fips197() {
        // FIPS-197 附录 C.3 的 AES-256 单块向量，先钉死分组密码本身。
        let bytes = unhex("000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f");
        let mut key = [0u8; 32];
        key.copy_from_slice(&bytes);
        let cipher = Aes256::new(&key);
        let mut buf = [0u8; BLOCK];
        buf.copy_from_slice(&unhex("00112233445566778899aabbccddeeff"));
        cipher.encrypt_block(&mut buf);
        assert_eq!(hex(&buf), "8ea2b7ca516745bfeafc49904b496089");
    }

    #[test]
    fn gf_mul_table_agrees_with_bitwise() {
        // 表由逐位构造，这里反向验证：结果必须和逐位乘法逐位相同。
        let h = 0x66e94bd4ef8a2c3b884cfa59ca342b2eu128;
        let table = GhashKey::new(h);
        for seed in 0u128..64 {
            let x = seed
                .wrapping_mul(0x9e37_79b9_7f4a_7c15_9e37_79b9_7f4a_7c15)
                .rotate_left(13);
            assert_eq!(table.mul(x), gf_mul_bitwise(h, x), "seed {seed}");
        }
        assert_eq!(table.mul(0), 0);
        assert_eq!(table.mul(1), gf_mul_bitwise(h, 1));
    }

    #[test]
    fn gcm_empty_plaintext_and_aad() {
        // NIST GCM 测试用例 13：全零密钥，空明文，空 AAD。
        let key = [0u8; 32];
        let sealed = aes256_gcm_encrypt(&key, &[0u8; 12], b"", b"").unwrap();
        assert_eq!(hex(&sealed), "530f8afbc74536b9a963b4f1c4cb738b");
        assert_eq!(
            aes256_gcm_decrypt(&key, &[0u8; 12], b"", &sealed).unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn gcm_one_block() {
        // 测试用例 14：单块全零明文。
        let key = [0u8; 32];
        let sealed = aes256_gcm_encrypt(&key, &[0u8; 12], b"", &[0u8; 16]).unwrap();
        assert_eq!(
            hex(&sealed),
            "cea7403d4d606b6e074ec5d3baf39d18d0d1c8a799996bf0265b98b5d48ab919"
        );
    }

    #[test]
    fn gcm_four_blocks_no_aad() {
        // 测试用例 15：4 个整块，覆盖多块计数器递进。
        let sealed =
            aes256_gcm_encrypt(&key(), &unhex("cafebabefacedbaddecaf888"), b"", &unhex(P64))
                .unwrap();
        assert_eq!(
            hex(&sealed),
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa\
             8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f662898015ad\
             b094dac5d93471bdec1a502270e3cc6c"
        );
    }

    #[test]
    fn gcm_partial_block_with_aad() {
        // 测试用例 16：60 字节明文（末块不满）+ 20 字节 AAD。
        let plain = &unhex(P64)[..60];
        let aad = unhex(A20);
        let nonce = unhex("cafebabefacedbaddecaf888");
        let sealed = aes256_gcm_encrypt(&key(), &nonce, &aad, plain).unwrap();
        assert_eq!(sealed.len(), 60 + TAG);
        assert_eq!(
            hex(&sealed),
            "522dc1f099567d07f47f37a32a84427d643a8cdcbfe5c0c97598a2bd2555d1aa\
             8cb08e48590dbb3da7b08b1056828838c5f61e6393ba7a0abcc9f66276fc6ece\
             0f4e1768cddf8853bb2d551b"
        );
        assert_eq!(
            aes256_gcm_decrypt(&key(), &nonce, &aad, &sealed).unwrap(),
            plain.to_vec()
        );
    }

    #[test]
    fn gcm_eight_byte_nonce() {
        // 测试用例 17：64 位 nonce，走 GHASH 派生 J0 的分支。
        let plain = &unhex(P64)[..60];
        let aad = unhex(A20);
        let nonce = unhex("cafebabefacedbad");
        let sealed = aes256_gcm_encrypt(&key(), &nonce, &aad, plain).unwrap();
        assert_eq!(
            hex(&sealed),
            "c3762df1ca787d32ae47c13bf19844cbaf1ae14d0b976afac52ff7d79bba9de0\
             feb582d33934a4f0954cc2363bc73f7862ac430e64abe499f47c9b1f3a337dbf\
             46a792c45e454913fe2ea8f2"
        );
        assert_eq!(
            aes256_gcm_decrypt(&key(), &nonce, &aad, &sealed).unwrap(),
            plain.to_vec()
        );
    }

    #[test]
    fn gcm_sixty_byte_nonce() {
        // 测试用例 18：nonce 正好是 4 个整块，覆盖"派生时长度块紧跟整块"的边界。
        let plain = &unhex(P64)[..60];
        let aad = unhex(A20);
        let nonce = unhex(
            "9313225df88406e555909c5aff5269aa6a7a9538534f7da1e4c303d2a318a72\
             8c3c0c95156809539fcf0e2429a6b525416aedbf5a0de6a57a637b39b",
        );
        assert_eq!(nonce.len(), 60);
        let sealed = aes256_gcm_encrypt(&key(), &nonce, &aad, plain).unwrap();
        assert_eq!(
            hex(&sealed),
            "5a8def2f0c9e53f1f75d7853659e2a20eeb2b22aafde6419a058ab4f6f746bf4\
             0fc0c3b780f244452da3ebf1c5d82cdea2418997200ef82e44ae7e3fa44a8266\
             ee1c8eb0c8b5d4cf5ae9f19a"
        );
    }

    #[test]
    fn tampered_tag_is_rejected() {
        let plain = &unhex(P64)[..60];
        let aad = unhex(A20);
        let nonce = unhex("cafebabefacedbaddecaf888");
        let mut sealed = aes256_gcm_encrypt(&key(), &nonce, &aad, plain).unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 0x01;
        assert_eq!(
            aes256_gcm_decrypt(&key(), &nonce, &aad, &sealed),
            Err("tag")
        );
    }

    #[test]
    fn tampered_ciphertext_is_rejected() {
        let plain = &unhex(P64)[..60];
        let aad = unhex(A20);
        let nonce = unhex("cafebabefacedbaddecaf888");
        let mut sealed = aes256_gcm_encrypt(&key(), &nonce, &aad, plain).unwrap();
        sealed[0] ^= 0x80;
        assert_eq!(
            aes256_gcm_decrypt(&key(), &nonce, &aad, &sealed),
            Err("tag")
        );
    }

    #[test]
    fn tampered_aad_is_rejected() {
        // AAD 不进密文，改动它只可能通过 tag 暴露，正好验证 AAD 真被喂进了 GHASH。
        let plain = &unhex(P64)[..60];
        let mut aad = unhex(A20);
        let nonce = unhex("cafebabefacedbaddecaf888");
        let sealed = aes256_gcm_encrypt(&key(), &nonce, &aad, plain).unwrap();
        aad[0] ^= 0x01;
        assert_eq!(
            aes256_gcm_decrypt(&key(), &nonce, &aad, &sealed),
            Err("tag")
        );
    }

    #[test]
    fn short_and_empty_inputs_are_rejected() {
        let key = key();
        let nonce = unhex("cafebabefacedbaddecaf888");
        assert_eq!(
            aes256_gcm_decrypt(&key, &nonce, b"", b"123456789012345"),
            Err("tag")
        );
        assert_eq!(
            aes256_gcm_decrypt(&key, b"", b"", &[0u8; TAG]),
            Err("nonce")
        );
        assert_eq!(aes256_gcm_encrypt(&key, b"", b"", b"x"), Err("nonce"));
    }

    #[test]
    fn roundtrip_odd_lengths_and_empty_nonce_derivation() {
        // 1..=40 字节逐个来回，覆盖各种末块长度；nonce 同时试 12/13/16/60 字节。
        for nonce_len in [12usize, 13, 16, 60] {
            let nonce: Vec<u8> = (0..nonce_len).map(|i| (i as u8) | 1).collect();
            for len in 0..=40usize {
                let plain: Vec<u8> = (0..len).map(|i| (i as u8).wrapping_mul(37)).collect();
                let aad = b"metadata";
                let sealed = aes256_gcm_encrypt(&key(), &nonce, aad, &plain).unwrap();
                assert_eq!(sealed.len(), len + TAG);
                assert_eq!(
                    aes256_gcm_decrypt(&key(), &nonce, aad, &sealed).unwrap(),
                    plain,
                    "nonce_len={nonce_len} len={len}"
                );
            }
        }
    }

    #[test]
    fn constant_time_eq_behaves_like_comparison() {
        assert!(constant_time_eq(b"abcd", b"abcd"));
        assert!(!constant_time_eq(b"abcd", b"abce"));
        assert!(!constant_time_eq(b"abcd", b"abc"));
        assert!(constant_time_eq(b"", b""));
    }
}
