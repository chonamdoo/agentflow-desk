use std::io::Read;
use std::path::Path;

use crate::error::{self, ExecError, ExecResult};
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
    #[inline]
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
            compress_block(&mut self.state, &self.block);
            self.block_len = 0;
            data = &data[needed..];
        }
        let (blocks, remainder) = data.as_chunks::<64>();
        for block in blocks {
            compress_block(&mut self.state, block);
        }
        if !remainder.is_empty() {
            self.block[..remainder.len()].copy_from_slice(remainder);
            self.block_len = remainder.len();
        }
    }

    #[inline]
    pub fn finalize(mut self) -> [u8; 32] {
        let bit_len = self.total_len.wrapping_mul(8);
        self.block[self.block_len] = 0x80;
        self.block_len += 1;
        if self.block_len > 56 {
            self.block[self.block_len..64].fill(0);
            compress_block(&mut self.state, &self.block);
            self.block_len = 0;
        }
        self.block[self.block_len..56].fill(0);
        self.block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        compress_block(&mut self.state, &self.block);

        let mut digest = [0u8; 32];
        for (index, word) in self.state.iter().enumerate() {
            digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
        }
        digest
    }
}

fn compress_block(state: &mut [u32; 8], chunk: &[u8; 64]) {
    let mut w = [0u32; 16];
    for (index, slot) in w.iter_mut().enumerate() {
        let offset = index * 4;
        *slot = u32::from_be_bytes([
            chunk[offset],
            chunk[offset + 1],
            chunk[offset + 2],
            chunk[offset + 3],
        ]);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;

    for (round, &k) in ROUND_CONSTANTS.iter().enumerate() {
        let idx = round & 15;
        let wt = if round < 16 {
            w[idx]
        } else {
            let s0src = w[(idx + 1) & 15];
            let s1src = w[(idx + 14) & 15];
            let s0 = s0src.rotate_right(7) ^ s0src.rotate_right(18) ^ (s0src >> 3);
            let s1 = s1src.rotate_right(17) ^ s1src.rotate_right(19) ^ (s1src >> 10);
            let next = w[idx]
                .wrapping_add(s0)
                .wrapping_add(w[(idx + 9) & 15])
                .wrapping_add(s1);
            w[idx] = next;
            next
        };

        let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let ch = g ^ (e & (f ^ g));
        let temp1 = h
            .wrapping_add(s1)
            .wrapping_add(ch)
            .wrapping_add(k)
            .wrapping_add(wt);
        let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let maj = (a & b) ^ (c & (a ^ b));
        let temp2 = s0.wrapping_add(maj);

        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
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

#[inline]
fn write_hex_slice(bytes: &[u8], out: &mut [u8]) {
    for (index, &byte) in bytes.iter().enumerate() {
        out[index * 2] = HEX_DIGITS[(byte >> 4) as usize];
        out[index * 2 + 1] = HEX_DIGITS[(byte & 0x0f) as usize];
    }
}

pub fn write_hex_lower(digest: &[u8; 32], out: &mut [u8; 64]) {
    write_hex_slice(digest, out);
}

pub fn to_hex_lower(digest: &[u8; 32]) -> String {
    let mut hex = [0u8; 64];
    write_hex_lower(digest, &mut hex);
    let mut out = String::with_capacity(64);
    for byte in hex {
        out.push(byte as char);
    }
    out
}

#[inline]
pub fn digest_bytes(data: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize()
}

#[inline]
pub fn digest_hex16_into(data: &[u8], out: &mut [u8; 16]) {
    let words = if data.len() <= 55 {
        let mut state = INITIAL_STATE;
        let mut block = [0u8; 64];
        block[..data.len()].copy_from_slice(data);
        block[data.len()] = 0x80;
        let bit_len = (data.len() as u64) * 8;
        block[56..64].copy_from_slice(&bit_len.to_be_bytes());
        compress_block(&mut state, &block);
        [state[0], state[1]]
    } else {
        let digest = digest_bytes(data);
        [
            u32::from_be_bytes([digest[0], digest[1], digest[2], digest[3]]),
            u32::from_be_bytes([digest[4], digest[5], digest[6], digest[7]]),
        ]
    };
    let mut head = [0u8; 8];
    head[..4].copy_from_slice(&words[0].to_be_bytes());
    head[4..8].copy_from_slice(&words[1].to_be_bytes());
    write_hex_slice(&head, out);
}

#[inline]
pub fn digest_hex_into(data: &[u8], out: &mut [u8; 64]) {
    let digest = digest_bytes(data);
    write_hex_lower(&digest, out);
}

pub fn digest_hex(data: &[u8]) -> String {
    to_hex_lower(&digest_bytes(data))
}

pub fn digest_reader<R: Read>(mut reader: R) -> ExecResult<String> {
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 16_384];
    loop {
        let read = reader.read(&mut buffer).map_err(|err| {
            ExecError::io(error::io_err_msg(
                "failed reading stream for sha256",
                "",
                &err,
            ))
        })?;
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
        for len in [0usize, 1, 45, 55, 56, 63, 64, 128] {
            let input = vec![b'a'; len];
            let full = digest_hex(&input);
            let mut hex16 = [0u8; 16];
            digest_hex16_into(&input, &mut hex16);
            assert_eq!(std::str::from_utf8(&hex16).unwrap(), &full[..16]);
        }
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
