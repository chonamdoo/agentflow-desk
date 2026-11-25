use std::io::Read;
use std::path::Path;

use crate::error::{ExecError, ExecResult};
use crate::lock;

const INITIAL_STATE: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

const ROUND_CONSTANTS: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

#[derive(Debug, Clone)]
pub struct Sha256 {
    state: [u32; 8],
    block: [u8; 64],
    block_len: usize,
    total_len: u64,
}

impl Default for Sha256 {
    fn default() -> Self {
        Self::new()
    }
}

impl Sha256 {
    pub fn new() -> Self {
        Self {
            state: INITIAL_STATE,
            block: [0u8; 64],
            block_len: 0,
            total_len: 0,
        }
    }

    #[inline]
    pub fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.block_len > 0 {
            let needed = 64 - self.block_len;
            if data.len() < needed {
                self.block[self.block_len..self.block_len + data.len()].copy_from_slice(data);
                self.block_len += data.len();
                return;
            }
            self.block[self.block_len..64].copy_from_slice(&data[..needed]);
            let completed = self.block;
            self.compress(&completed);
            self.block_len = 0;
            data = &data[needed..];
        }
        let (blocks, remainder) = data.as_chunks::<64>();
        for block in blocks {
            self.compress(block);
        }
        if !remainder.is_empty() {
            self.block[..remainder.len()].copy_from_slice(remainder);
            self.block_len = remainder.len();
        }
    }

    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.block[self.block_len] = 0x80;
        self.block_len += 1;
        if self.block_len > 56 {
            self.block[self.block_len..64].fill(0);
            let completed = self.block;
            self.compress(&completed);
            self.block_len = 0;
        }
        self.block[self.block_len..56].fill(0);
        self.block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let final_block = self.block;
        self.compress(&final_block);

        let mut digest = [0u8; 32];
        for (index, word) in self.state.iter().enumerate() {
            digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }

    fn compress(&mut self, chunk: &[u8; 64]) {
        let mut w0 = u32::from_be_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        let mut w1 = u32::from_be_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
        let mut w2 = u32::from_be_bytes([chunk[8], chunk[9], chunk[10], chunk[11]]);
        let mut w3 = u32::from_be_bytes([chunk[12], chunk[13], chunk[14], chunk[15]]);
        let mut w4 = u32::from_be_bytes([chunk[16], chunk[17], chunk[18], chunk[19]]);
        let mut w5 = u32::from_be_bytes([chunk[20], chunk[21], chunk[22], chunk[23]]);
        let mut w6 = u32::from_be_bytes([chunk[24], chunk[25], chunk[26], chunk[27]]);
        let mut w7 = u32::from_be_bytes([chunk[28], chunk[29], chunk[30], chunk[31]]);
        let mut w8 = u32::from_be_bytes([chunk[32], chunk[33], chunk[34], chunk[35]]);
        let mut w9 = u32::from_be_bytes([chunk[36], chunk[37], chunk[38], chunk[39]]);
        let mut w10 = u32::from_be_bytes([chunk[40], chunk[41], chunk[42], chunk[43]]);
        let mut w11 = u32::from_be_bytes([chunk[44], chunk[45], chunk[46], chunk[47]]);
        let mut w12 = u32::from_be_bytes([chunk[48], chunk[49], chunk[50], chunk[51]]);
        let mut w13 = u32::from_be_bytes([chunk[52], chunk[53], chunk[54], chunk[55]]);
        let mut w14 = u32::from_be_bytes([chunk[56], chunk[57], chunk[58], chunk[59]]);
        let mut w15 = u32::from_be_bytes([chunk[60], chunk[61], chunk[62], chunk[63]]);

        macro_rules! r {
            ($a:ident, $b:ident, $c:ident, $d:ident, $e:ident, $f:ident, $g:ident, $h:ident, $k:expr, $wt:expr) => {{
                let hkw = $h.wrapping_add($k).wrapping_add($wt);
                let s1 = $e.rotate_right(6) ^ $e.rotate_right(11) ^ $e.rotate_right(25);
                let ch = $g ^ ($e & ($f ^ $g));
                let temp1 = hkw.wrapping_add(s1.wrapping_add(ch));
                let s0 = $a.rotate_right(2) ^ $a.rotate_right(13) ^ $a.rotate_right(22);
                let maj = ($a & $b) ^ ($c & ($a ^ $b));
                let temp2 = s0.wrapping_add(maj);
                $d = $d.wrapping_add(temp1);
                $h = temp1.wrapping_add(temp2);
            }};
        }

        macro_rules! step_sched {
            ($dst:ident, $s0src:ident, $s7src:ident, $s1src:ident) => {{
                let s0 = $s0src.rotate_right(7) ^ $s0src.rotate_right(18) ^ ($s0src >> 3);
                let s1 = $s1src.rotate_right(17) ^ $s1src.rotate_right(19) ^ ($s1src >> 10);
                $dst = $dst.wrapping_add(s0).wrapping_add($s7src).wrapping_add(s1);
            }};
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = self.state;

        r!(a, b, c, d, e, f, g, h, ROUND_CONSTANTS[0], w0);
        r!(h, a, b, c, d, e, f, g, ROUND_CONSTANTS[1], w1);
        r!(g, h, a, b, c, d, e, f, ROUND_CONSTANTS[2], w2);
        r!(f, g, h, a, b, c, d, e, ROUND_CONSTANTS[3], w3);
        r!(e, f, g, h, a, b, c, d, ROUND_CONSTANTS[4], w4);
        r!(d, e, f, g, h, a, b, c, ROUND_CONSTANTS[5], w5);
        r!(c, d, e, f, g, h, a, b, ROUND_CONSTANTS[6], w6);
        r!(b, c, d, e, f, g, h, a, ROUND_CONSTANTS[7], w7);
        r!(a, b, c, d, e, f, g, h, ROUND_CONSTANTS[8], w8);
        r!(h, a, b, c, d, e, f, g, ROUND_CONSTANTS[9], w9);
        r!(g, h, a, b, c, d, e, f, ROUND_CONSTANTS[10], w10);
        r!(f, g, h, a, b, c, d, e, ROUND_CONSTANTS[11], w11);
        r!(e, f, g, h, a, b, c, d, ROUND_CONSTANTS[12], w12);
        r!(d, e, f, g, h, a, b, c, ROUND_CONSTANTS[13], w13);
        r!(c, d, e, f, g, h, a, b, ROUND_CONSTANTS[14], w14);
        r!(b, c, d, e, f, g, h, a, ROUND_CONSTANTS[15], w15);

        macro_rules! round16 {
            ($base:expr) => {
                step_sched!(w0, w1, w9, w14);
                r!(a, b, c, d, e, f, g, h, ROUND_CONSTANTS[$base], w0);
                step_sched!(w1, w2, w10, w15);
                r!(h, a, b, c, d, e, f, g, ROUND_CONSTANTS[$base + 1], w1);
                step_sched!(w2, w3, w11, w0);
                r!(g, h, a, b, c, d, e, f, ROUND_CONSTANTS[$base + 2], w2);
                step_sched!(w3, w4, w12, w1);
                r!(f, g, h, a, b, c, d, e, ROUND_CONSTANTS[$base + 3], w3);
                step_sched!(w4, w5, w13, w2);
                r!(e, f, g, h, a, b, c, d, ROUND_CONSTANTS[$base + 4], w4);
                step_sched!(w5, w6, w14, w3);
                r!(d, e, f, g, h, a, b, c, ROUND_CONSTANTS[$base + 5], w5);
                step_sched!(w6, w7, w15, w4);
                r!(c, d, e, f, g, h, a, b, ROUND_CONSTANTS[$base + 6], w6);
                step_sched!(w7, w8, w0, w5);
                r!(b, c, d, e, f, g, h, a, ROUND_CONSTANTS[$base + 7], w7);
                step_sched!(w8, w9, w1, w6);
                r!(a, b, c, d, e, f, g, h, ROUND_CONSTANTS[$base + 8], w8);
                step_sched!(w9, w10, w2, w7);
                r!(h, a, b, c, d, e, f, g, ROUND_CONSTANTS[$base + 9], w9);
                step_sched!(w10, w11, w3, w8);
                r!(g, h, a, b, c, d, e, f, ROUND_CONSTANTS[$base + 10], w10);
                step_sched!(w11, w12, w4, w9);
                r!(f, g, h, a, b, c, d, e, ROUND_CONSTANTS[$base + 11], w11);
                step_sched!(w12, w13, w5, w10);
                r!(e, f, g, h, a, b, c, d, ROUND_CONSTANTS[$base + 12], w12);
                step_sched!(w13, w14, w6, w11);
                r!(d, e, f, g, h, a, b, c, ROUND_CONSTANTS[$base + 13], w13);
                step_sched!(w14, w15, w7, w12);
                r!(c, d, e, f, g, h, a, b, ROUND_CONSTANTS[$base + 14], w14);
                step_sched!(w15, w0, w8, w13);
                r!(b, c, d, e, f, g, h, a, ROUND_CONSTANTS[$base + 15], w15);
            };
        }

        round16!(16);
        round16!(32);
        round16!(48);

        self.state[0] = self.state[0].wrapping_add(a);
        self.state[1] = self.state[1].wrapping_add(b);
        self.state[2] = self.state[2].wrapping_add(c);
        self.state[3] = self.state[3].wrapping_add(d);
        self.state[4] = self.state[4].wrapping_add(e);
        self.state[5] = self.state[5].wrapping_add(f);
        self.state[6] = self.state[6].wrapping_add(g);
        self.state[7] = self.state[7].wrapping_add(h);
    }
}

pub fn write_hex_lower(digest: &[u8; 32], out: &mut [u8; 64]) {
    for (index, &byte) in digest.iter().enumerate() {
        out[index * 2] = HEX_DIGITS[(byte >> 4) as usize];
        out[index * 2 + 1] = HEX_DIGITS[(byte & 0x0f) as usize];
    }
}

pub fn to_hex_lower(digest: &[u8; 32]) -> String {
    let mut out = vec![0u8; 64];
    let out_arr: &mut [u8; 64] = out.as_mut_slice().try_into().expect("64-byte slice");
    write_hex_lower(digest, out_arr);
    String::from_utf8(out).expect("ascii hex")
}

pub fn digest_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

pub fn digest_hex_into(data: &[u8], out: &mut [u8; 64]) {
    let digest = digest_bytes(data);
    write_hex_lower(&digest, out);
}

pub fn digest_hex(data: &[u8]) -> String {
    to_hex_lower(&digest_bytes(data))
}

pub fn digest_reader<R: Read>(mut reader: R) -> ExecResult<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 65_536];
    loop {
        let read = reader
            .read(&mut buffer)
            .map_err(|err| ExecError::io(format!("failed reading stream for sha256: {err}")))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex_lower(&hasher.finalize()))
}

pub fn digest_file(path: &Path) -> ExecResult<String> {
    let (mut file, identity, canonical, _) =
        lock::open_verified_regular_file(path, "path_not_found", "not_a_file")?;
    let digest = digest_reader(&mut file)?;
    lock::verify_open_file_identity(&file, &canonical, &identity)?;
    Ok(digest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_fips_180_4_test_vectors() {
        assert_eq!(
            digest_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            digest_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            digest_hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            digest_hex(b"abcdefghbcdefghicdefghijdefghijkefghijklfghijklmghijklmnhijklmnoijklmnopjklmnopqklmnopqrlmnopqrsmnopqrstnopqrstu"),
            "cf5b16a778af8380036ce59e7b0492370b249b11e8f07a51afac45037afee9d1"
        );
    }

    #[test]
    fn matches_block_padding_boundary_lengths() {
        assert_eq!(
            digest_hex(&[b'a'; 55]),
            "9f4390f8d30c2dd92ec9f095b65e2b9ae9b0a925a5258e241c9f1e910f734318"
        );
        assert_eq!(
            digest_hex(&[b'a'; 56]),
            "b35439a4ac6f0948b6d6f9e3c6af0f5f590ce20f1bde7090ef7970686ec6738a"
        );
        assert_eq!(
            digest_hex(&[b'a'; 63]),
            "7d3e74a05d7db15bce4ad9ec0658ea98e3f06eeecf16b4c6fff2da457ddc2f34"
        );
        assert_eq!(
            digest_hex(&[b'a'; 64]),
            "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
        );
    }

    #[test]
    fn streaming_updates_match_single_pass() {
        let payload = vec![b'a'; 1_000_000];
        let mut hasher = Sha256::new();
        for chunk in payload.chunks(137) {
            hasher.update(chunk);
        }
        assert_eq!(
            to_hex_lower(&hasher.finalize()),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn rejects_secret_and_non_regular_files() {
        let err_dir = digest_file(std::env::temp_dir().as_path()).expect_err("dir must fail");
        assert_eq!(err_dir.code, "not_a_file");

        #[cfg(unix)]
        {
            let err_zero = digest_file(Path::new("/dev/zero")).expect_err("/dev/zero must fail");
            assert_eq!(err_zero.code, "not_a_file");
        }
    }
}
