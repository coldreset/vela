//! SHA-512（FIPS 180-4），用来校验 recovery 包自带的清单和 metadata 摘要。
//!
//! 这里只暴露一次性接口：调用方的输入都是已经读进内存的清单或镜像块，
//! 不需要 [`crate::sha256`] 那样的流式状态机，少一个可被误用的中间状态，
//! 就少一类"忘了 finish"的 bug。
//!
//! 两个实现细节值得写下来：
//! 1. 输入按 128 字节分块（SHA-512 的块是 SHA-256 的两倍，轮常量也翻倍）。
//! 2. 尾部填充写的是 128 位大端比特长度，不是 64 位。截断成 64 位在
//!    2^61 字节以上的输入上会算出错误摘要，而这种量级在磁盘镜像上并不遥远。

/// 80 个轮常量：前 80 个素数立方根小数部分的高 64 位。
const K: [u64; 80] = [
    0x428a2f98d728ae22,
    0x7137449123ef65cd,
    0xb5c0fbcfec4d3b2f,
    0xe9b5dba58189dbbc,
    0x3956c25bf348b538,
    0x59f111f1b605d019,
    0x923f82a4af194f9b,
    0xab1c5ed5da6d8118,
    0xd807aa98a3030242,
    0x12835b0145706fbe,
    0x243185be4ee4b28c,
    0x550c7dc3d5ffb4e2,
    0x72be5d74f27b896f,
    0x80deb1fe3b1696b1,
    0x9bdc06a725c71235,
    0xc19bf174cf692694,
    0xe49b69c19ef14ad2,
    0xefbe4786384f25e3,
    0x0fc19dc68b8cd5b5,
    0x240ca1cc77ac9c65,
    0x2de92c6f592b0275,
    0x4a7484aa6ea6e483,
    0x5cb0a9dcbd41fbd4,
    0x76f988da831153b5,
    0x983e5152ee66dfab,
    0xa831c66d2db43210,
    0xb00327c898fb213f,
    0xbf597fc7beef0ee4,
    0xc6e00bf33da88fc2,
    0xd5a79147930aa725,
    0x06ca6351e003826f,
    0x142929670a0e6e70,
    0x27b70a8546d22ffc,
    0x2e1b21385c26c926,
    0x4d2c6dfc5ac42aed,
    0x53380d139d95b3df,
    0x650a73548baf63de,
    0x766a0abb3c77b2a8,
    0x81c2c92e47edaee6,
    0x92722c851482353b,
    0xa2bfe8a14cf10364,
    0xa81a664bbc423001,
    0xc24b8b70d0f89791,
    0xc76c51a30654be30,
    0xd192e819d6ef5218,
    0xd69906245565a910,
    0xf40e35855771202a,
    0x106aa07032bbd1b8,
    0x19a4c116b8d2d0c8,
    0x1e376c085141ab53,
    0x2748774cdf8eeb99,
    0x34b0bcb5e19b48a8,
    0x391c0cb3c5c95a63,
    0x4ed8aa4ae3418acb,
    0x5b9cca4f7763e373,
    0x682e6ff3d6b2b8a3,
    0x748f82ee5defb2fc,
    0x78a5636f43172f60,
    0x84c87814a1f0ab72,
    0x8cc702081a6439ec,
    0x90befffa23631e28,
    0xa4506cebde82bde9,
    0xbef9a3f7b2c67915,
    0xc67178f2e372532b,
    0xca273eceea26619c,
    0xd186b8c721c0c207,
    0xeada7dd6cde0eb1e,
    0xf57d4f7fee6ed178,
    0x06f067aa72176fba,
    0x0a637dc5a2c898a6,
    0x113f9804bef90dae,
    0x1b710b35131c471b,
    0x28db77f523047d84,
    0x32caab7b40c72493,
    0x3c9ebe0a15c9bebc,
    0x431d67c49c100d4c,
    0x4cc5d4becb3e42b6,
    0x597f299cfc657e2a,
    0x5fcb6fab3ad6faec,
    0x6c44198c4a475817,
];

/// 初始状态：前 8 个素数平方根小数部分的高 64 位。
const H0: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

/// SHA-512 块长。
const BLOCK: usize = 128;

/// 尾部填充缓冲区：最多一个整块（128 字节）+ 一个长度块，共 256 字节。
const TAIL: usize = 2 * BLOCK;

/// 计算 SHA-512，返回 64 字节摘要。
pub fn sha512(data: &[u8]) -> [u8; 64] {
    let mut state = H0;

    // 整块走迭代器，剩下的尾巴单独处理，避免再拷一份完整输入。
    let mut blocks = data.chunks_exact(BLOCK);
    for block in blocks.by_ref() {
        compress(&mut state, block);
    }
    let rest = blocks.remainder();

    // 填充规则：先写 0x80，补 0 到 112 mod 128，最后 16 字节放比特长度。
    // 剩余不足 112 字节时长度能塞进当前块；否则必须再吃一整块。
    let mut tail = [0u8; TAIL];
    tail[..rest.len()].copy_from_slice(rest);
    tail[rest.len()] = 0x80;
    let tail_len = if rest.len() < BLOCK - 16 { BLOCK } else { TAIL };

    // 128 位长度字段：先左移再写大端，不用 u64 是为了避开进位丢失。
    let bits = (data.len() as u128) * 8;
    tail[tail_len - 16..tail_len].copy_from_slice(&bits.to_be_bytes());

    for block in tail[..tail_len].chunks_exact(BLOCK) {
        compress(&mut state, block);
    }

    let mut out = [0u8; 64];
    for (slot, word) in out.chunks_exact_mut(8).zip(state.iter()) {
        slot.copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// 计算 SHA-512，返回小写十六进制文本。
pub fn sha512_hex(data: &[u8]) -> String {
    fn hex(bytes: &[u8]) -> String {
        const DIGITS: &[u8; 16] = b"0123456789abcdef";
        let mut s = String::with_capacity(bytes.len() * 2);
        for byte in bytes {
            s.push(DIGITS[(byte >> 4) as usize] as char);
            s.push(DIGITS[(byte & 0x0f) as usize] as char);
        }
        s
    }
    hex(&sha512(data))
}

/// 压缩函数：把 128 字节的块混进 8 个 64 位状态字。
fn compress(state: &mut [u64; 8], block: &[u8]) {
    debug_assert_eq!(block.len(), BLOCK);

    let mut w = [0u64; 80];
    for i in 0..16 {
        let mut word = [0u8; 8];
        word.copy_from_slice(&block[i * 8..i * 8 + 8]);
        w[i] = u64::from_be_bytes(word);
    }
    for i in 16..80 {
        let s0 = w[i - 15].rotate_right(1) ^ w[i - 15].rotate_right(8) ^ (w[i - 15] >> 7);
        let s1 = w[i - 2].rotate_right(19) ^ w[i - 2].rotate_right(61) ^ (w[i - 2] >> 6);
        w[i] = w[i - 16]
            .wrapping_add(s0)
            .wrapping_add(w[i - 7])
            .wrapping_add(s1);
    }

    let mut a = state[0];
    let mut b = state[1];
    let mut c = state[2];
    let mut d = state[3];
    let mut e = state[4];
    let mut f = state[5];
    let mut g = state[6];
    let mut h = state[7];

    for i in 0..80 {
        let s1 = e.rotate_right(14) ^ e.rotate_right(18) ^ e.rotate_right(41);
        let ch = (e & f) ^ ((!e) & g);
        let t1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(K[i])
            .wrapping_add(w[i]);
        let s0 = a.rotate_right(28) ^ a.rotate_right(34) ^ a.rotate_right(39);
        let maj = (a & b) ^ (a & c) ^ (b & c);
        let t2 = s0.wrapping_add(maj);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(t1);
        d = c;
        c = b;
        b = a;
        a = t1.wrapping_add(t2);
    }

    state[0] = state[0].wrapping_add(a);
    state[1] = state[1].wrapping_add(b);
    state[2] = state[2].wrapping_add(c);
    state[3] = state[3].wrapping_add(d);
    state[4] = state[4].wrapping_add(e);
    state[5] = state[5].wrapping_add(f);
    state[6] = state[6].wrapping_add(g);
    state[7] = state[7].wrapping_add(h);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_vector() {
        assert_eq!(
            sha512_hex(b""),
            "cf83e1357eefb8bdf1542850d66d8007d620e4050b5715dc83f4a921d36ce9ce\
             47d0d13c5d85f2b0ff8318d2877eec2f63b931bd47417a81a538327af927da3e"
        );
    }

    #[test]
    fn abc_vector() {
        assert_eq!(
            sha512_hex(b"abc"),
            "ddaf35a193617abacc417349ae20413112e6fa4e89a97ea20a9eeee64b55d39a\
             2192992a274fc1a836ba3c23a3feebbd454d4423643ce80e2a9ac94fa54ca49f"
        );
    }

    #[test]
    fn two_block_vector() {
        // FIPS 180-4 的 896 比特示例：正好 7 个整块，也覆盖了 "块数 > 1" 的路径。
        let data = b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmn\
                     hijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu";
        assert_eq!(data.len(), 112);
        assert_eq!(
            sha512_hex(data),
            "8e959b75dae313da8cf4f72814fc143f8f7779c6eb9f7fa17299aeadb6889018\
             501d289e4900f7e4331b99dec4b5433ac7d329eeb6dd26545e96e55b874be909"
        );
    }

    #[test]
    fn million_a_vector() {
        let data = vec![b'a'; 1_000_000];
        assert_eq!(
            sha512_hex(&data),
            "e718483d0ce769644e2e42c7bc15b4638e1f98b13b2044285632a803afa973eb\
             de0ff244877ea60a4cb0432ce577c31beb009c5c2c49aa2e4eadb217ad8cc09b"
        );
    }

    #[test]
    fn padding_boundary_111_and_112() {
        // 111 字节时 0x80 落在第 112 个位置，长度字段还能留在同一块；
        // 112 字节时 0x80 正好落在块尾，必须追加一整块再写长度。
        // 这两种情况是手写填充最容易写错的地方，所以都钉死。
        assert_eq!(
            sha512_hex(&vec![b'x'; 111]),
            "9a2a120825c2319867758ec277924f6faa254968bf752046dacdd948d8ad299b\
             10359fd04bfd7d3810b5fa1b16a294236138baff981cbb85248478053ac4d3dd"
        );
        assert_eq!(
            sha512_hex(&vec![b'x'; 112]),
            "a3722b515ef40c910f2419f6e0da8ca51d410114ce6272faae64045f9e9f630e\
             7fa8dd5a3243c9860b899d148c3da4bc0f9e07454542604d030bb55531fe0d5b"
        );
    }

    #[test]
    fn exact_block_multiple_needs_a_full_extra_block() {
        // 128 字节是整块边界，填充后必须再吃两块（0x80 块 + 长度块）。
        assert_eq!(
            sha512_hex(&vec![b'x'; 128]),
            "e2e22f8422b54b06e35c3ea30a383d1de7a8fbc27992923074103117020d8dd7\
             024c3ecf7d6d1a15a6de5a75ff32fb486b9e8ced4c02ffe05822bf2cb734d0e0"
        );
    }

    #[test]
    fn hex_matches_bytes() {
        let digest = sha512(b"abc");
        assert_eq!(digest.len(), 64);
        assert_eq!(sha512_hex(b"abc"), {
            const DIGITS: &[u8; 16] = b"0123456789abcdef";
            let mut s = String::new();
            for byte in digest {
                s.push(DIGITS[(byte >> 4) as usize] as char);
                s.push(DIGITS[(byte & 0x0f) as usize] as char);
            }
            s
        });
    }
}
