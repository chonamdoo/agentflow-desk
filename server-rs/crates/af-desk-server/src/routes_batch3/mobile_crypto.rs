use sha2::{Digest, Sha256};
use std::cmp::Ordering;

pub fn base64_decode(input: &str) -> Result<Vec<u8>, &'static str> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Err("empty base64 input");
    }
    let mut pad_trimmed = cleaned.as_slice();
    let mut padding = 0usize;
    while pad_trimmed.ends_with(b"=") {
        pad_trimmed = &pad_trimmed[..pad_trimmed.len() - 1];
        padding += 1;
    }
    if padding > 2 {
        return Err("invalid base64 padding");
    }
    let total_len = pad_trimmed.len() + padding;
    if (padding > 0 && !total_len.is_multiple_of(4)) || pad_trimmed.len() % 4 == 1 {
        return Err("invalid base64 length");
    }
    let mut out = Vec::with_capacity((pad_trimmed.len() * 3) / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for &b in pad_trimmed {
        let val = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return Err("invalid base64 character"),
        };
        buf = (buf << 6) | val;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    if bits >= 6 || (bits > 0 && (buf & ((1u32 << bits) - 1)) != 0) {
        return Err("trailing base64 bits");
    }
    Ok(out)
}

pub fn base64url_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(TABLE[(n & 63) as usize] as char);
        }
    }
    out
}

fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    let mut padded_key = [0u8; 64];
    if key.len() > 64 {
        let hashed = Sha256::digest(key);
        padded_key[..32].copy_from_slice(&hashed);
    } else {
        padded_key[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= padded_key[i];
        opad[i] ^= padded_key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(data);
    let inner_hash = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    outer.finalize().into()
}

pub fn extract_pem_der(pem: &str, expected_label: &str) -> Result<Vec<u8>, &'static str> {
    let normalized = pem.replace("\\n", "\n");
    let header = format!("-----BEGIN {expected_label}-----");
    let footer = format!("-----END {expected_label}-----");
    let start = normalized.find(&header).ok_or("missing PEM BEGIN marker")? + header.len();
    let rest = &normalized[start..];
    let end = rest.find(&footer).ok_or("missing PEM END marker")?;
    base64_decode(&rest[..end])
}

struct DerCursor<'a> {
    bytes: &'a [u8],
}

impl<'a> DerCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes }
    }

    fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    fn read_tlv(&mut self, expected_tag: u8) -> Result<&'a [u8], &'static str> {
        let (&tag, rest) = self.bytes.split_first().ok_or("unexpected EOF")?;
        if tag != expected_tag {
            return Err("unexpected DER tag");
        }
        let (&len_byte, after_len) = rest.split_first().ok_or("missing DER length")?;
        let (len, content_start) = if len_byte < 0x80 {
            (len_byte as usize, after_len)
        } else {
            let num_octets = (len_byte & 0x7f) as usize;
            if num_octets == 0 || num_octets > 4 || after_len.len() < num_octets {
                return Err("invalid DER length encoding");
            }
            if after_len[0] == 0 {
                return Err("non-canonical DER length");
            }
            let mut len = 0usize;
            for &b in &after_len[..num_octets] {
                len = (len << 8) | (b as usize);
            }
            if len < 0x80 {
                return Err("non-minimal DER length");
            }
            (len, &after_len[num_octets..])
        };
        if content_start.len() < len {
            return Err("truncated DER element");
        }
        let (val, tail) = content_start.split_at(len);
        self.bytes = tail;
        Ok(val)
    }

    fn read_positive_int_be(&mut self) -> Result<&'a [u8], &'static str> {
        let raw = self.read_tlv(0x02)?;
        if raw.is_empty() {
            return Err("empty DER integer");
        }
        if raw[0] & 0x80 != 0 {
            return Err("negative DER integer");
        }
        let stripped = if raw[0] == 0x00 {
            if raw.len() == 1 {
                return Err("zero DER integer");
            }
            if raw[1] & 0x80 == 0 {
                return Err("non-minimal DER integer");
            }
            &raw[1..]
        } else {
            raw
        };
        if stripped.iter().all(|&b| b == 0) {
            return Err("zero DER integer");
        }
        Ok(stripped)
    }

    fn read_uint_be_allow_zero(&mut self) -> Result<&'a [u8], &'static str> {
        let raw = self.read_tlv(0x02)?;
        if raw.is_empty() || (raw[0] & 0x80 != 0) {
            return Err("invalid DER unsigned integer");
        }
        if raw.len() > 1 && raw[0] == 0x00 && (raw[1] & 0x80 == 0) {
            return Err("non-minimal DER integer");
        }
        Ok(if raw[0] == 0x00 && raw.len() > 1 {
            &raw[1..]
        } else {
            raw
        })
    }
}

const OID_EC_PUBLIC_KEY: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x02, 0x01];
const OID_PRIME256V1: &[u8] = &[0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
const OID_RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const SHA256_DIGEST_INFO_PREFIX: &[u8] = &[
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct BigUint {
    limbs: Vec<u64>,
}

impl BigUint {
    fn from_u64(v: u64) -> Self {
        if v == 0 {
            Self { limbs: Vec::new() }
        } else {
            Self { limbs: vec![v] }
        }
    }

    fn from_be_bytes(bytes: &[u8]) -> Self {
        let trimmed = bytes
            .iter()
            .position(|&b| b != 0)
            .map_or(&[][..], |idx| &bytes[idx..]);
        if trimmed.is_empty() {
            return Self { limbs: Vec::new() };
        }
        let mut limbs = Vec::with_capacity(trimmed.len().div_ceil(8));
        for chunk in trimmed.rchunks(8) {
            let mut val = 0u64;
            for &b in chunk {
                val = (val << 8) | (b as u64);
            }
            limbs.push(val);
        }
        let mut out = Self { limbs };
        out.trim();
        out
    }

    fn to_be_bytes(&self, len: usize) -> Result<Vec<u8>, &'static str> {
        let mut out = vec![0u8; len];
        let mut idx = len;
        for &limb in &self.limbs {
            let bytes = limb.to_be_bytes();
            for &b in bytes.iter().rev() {
                if idx == 0 {
                    if b != 0 {
                        return Err("integer overflow");
                    }
                    continue;
                }
                idx -= 1;
                out[idx] = b;
            }
        }
        Ok(out)
    }

    fn trim(&mut self) {
        while self.limbs.last() == Some(&0) {
            self.limbs.pop();
        }
    }

    fn is_zero(&self) -> bool {
        self.limbs.is_empty()
    }

    fn bit_len(&self) -> usize {
        self.limbs.last().map_or(0, |top| {
            (self.limbs.len() - 1) * 64 + (64 - top.leading_zeros() as usize)
        })
    }

    fn bit(&self, idx: usize) -> bool {
        let limb_idx = idx / 64;
        let bit_idx = idx % 64;
        self.limbs
            .get(limb_idx)
            .is_some_and(|&v| ((v >> bit_idx) & 1) == 1)
    }

    fn cmp_slice(a: &[u64], b: &[u64]) -> Ordering {
        let len = a.len().max(b.len());
        for i in (0..len).rev() {
            let av = *a.get(i).unwrap_or(&0);
            let bv = *b.get(i).unwrap_or(&0);
            match av.cmp(&bv) {
                Ordering::Equal => continue,
                non_eq => return non_eq,
            }
        }
        Ordering::Equal
    }

    fn cmp_val(&self, other: &Self) -> Ordering {
        Self::cmp_slice(&self.limbs, &other.limbs)
    }

    fn add_val(&self, other: &Self) -> Self {
        let len = self.limbs.len().max(other.limbs.len());
        let mut out = Vec::with_capacity(len + 1);
        let mut carry = 0u128;
        for i in 0..len {
            let av = *self.limbs.get(i).unwrap_or(&0) as u128;
            let bv = *other.limbs.get(i).unwrap_or(&0) as u128;
            let sum = av + bv + carry;
            out.push(sum as u64);
            carry = sum >> 64;
        }
        if carry > 0 {
            out.push(carry as u64);
        }
        let mut res = Self { limbs: out };
        res.trim();
        res
    }

    fn sub_val(&self, other: &Self) -> Self {
        let mut out = vec![0u64; self.limbs.len()];
        let mut borrow = 0u128;
        for (i, dst) in out.iter_mut().enumerate() {
            let av = self.limbs[i] as u128;
            let bv = *other.limbs.get(i).unwrap_or(&0) as u128 + borrow;
            if av >= bv {
                *dst = (av - bv) as u64;
                borrow = 0;
            } else {
                *dst = ((1u128 << 64) + av - bv) as u64;
                borrow = 1;
            }
        }
        let mut res = Self { limbs: out };
        res.trim();
        res
    }

    fn shl1_set_bit(&mut self, bit: bool) {
        let mut carry = if bit { 1u64 } else { 0u64 };
        for limb in &mut self.limbs {
            let next_carry = *limb >> 63;
            *limb = (*limb << 1) | carry;
            carry = next_carry;
        }
        if carry != 0 {
            self.limbs.push(carry);
        }
    }

    fn mod_reduce(&self, m: &Self) -> Self {
        if self.cmp_val(m) == Ordering::Less {
            return self.clone();
        }
        let mut rem = Self { limbs: Vec::new() };
        for i in (0..self.bit_len()).rev() {
            rem.shl1_set_bit(self.bit(i));
            if rem.cmp_val(m) != Ordering::Less {
                rem = rem.sub_val(m);
            }
        }
        rem
    }

    fn mod_add(&self, other: &Self, m: &Self) -> Self {
        let sum = self.add_val(other);
        if sum.cmp_val(m) != Ordering::Less {
            sum.sub_val(m)
        } else {
            sum
        }
    }

    fn mod_sub(&self, other: &Self, m: &Self) -> Self {
        if self.cmp_val(other) != Ordering::Less {
            self.sub_val(other)
        } else {
            self.add_val(m).sub_val(other)
        }
    }
}

struct MontCtx<'a> {
    modulus: &'a [u64],
    n0_inv: u64,
    r2: Vec<u64>,
}

impl<'a> MontCtx<'a> {
    fn new(m: &'a BigUint) -> Result<Self, &'static str> {
        if m.limbs.is_empty() || m.limbs[0].is_multiple_of(2) {
            return Err("modulus must be odd");
        }
        let m0 = m.limbs[0];
        let mut inv = 1u64;
        for _ in 0..6 {
            inv = inv.wrapping_mul(2u64.wrapping_sub(m0.wrapping_mul(inv)));
        }
        let n0_inv = inv.wrapping_neg();
        let k = m.limbs.len();
        let mut r = BigUint::from_u64(1);
        for _ in 0..(2 * 64 * k) {
            r.shl1_set_bit(false);
            if r.cmp_val(m) != Ordering::Less {
                r = r.sub_val(m);
            }
        }
        let mut r2 = r.limbs;
        r2.resize(k, 0);
        Ok(Self {
            modulus: &m.limbs,
            n0_inv,
            r2,
        })
    }

    fn mul_raw(&self, a: &[u64], b: &[u64]) -> Vec<u64> {
        let k = self.modulus.len();
        let mut t = vec![0u64; k + 2];
        for i in 0..k {
            let ai = *a.get(i).unwrap_or(&0) as u128;
            let mut carry = 0u128;
            for (j, tj) in t.iter_mut().enumerate().take(k) {
                let bj = *b.get(j).unwrap_or(&0) as u128;
                let prod = *tj as u128 + ai * bj + carry;
                *tj = prod as u64;
                carry = prod >> 64;
            }
            let top = t[k] as u128 + carry;
            t[k] = top as u64;
            t[k + 1] = (top >> 64) as u64;

            let q = t[0].wrapping_mul(self.n0_inv) as u128;
            let mut m_carry = (t[0] as u128 + q * (self.modulus[0] as u128)) >> 64;
            for j in 1..k {
                let prod = t[j] as u128 + q * (self.modulus[j] as u128) + m_carry;
                t[j - 1] = prod as u64;
                m_carry = prod >> 64;
            }
            let end = t[k] as u128 + m_carry;
            t[k - 1] = end as u64;
            t[k] = t[k + 1] + (end >> 64) as u64;
            t[k + 1] = 0;
        }
        let mut res = t[..k].to_vec();
        if t[k] > 0 || BigUint::cmp_slice(&res, self.modulus) != Ordering::Less {
            let mut borrow = 0u128;
            for (i, ri) in res.iter_mut().enumerate() {
                let av = *ri as u128;
                let bv = self.modulus[i] as u128 + borrow;
                if av >= bv {
                    *ri = (av - bv) as u64;
                    borrow = 0;
                } else {
                    *ri = ((1u128 << 64) + av - bv) as u64;
                    borrow = 1;
                }
            }
        }
        res
    }

    fn mod_pow(&self, base: &BigUint, exp: &BigUint, modulus: &BigUint) -> BigUint {
        let reduced = base.mod_reduce(modulus);
        let k = self.modulus.len();
        let mut base_limbs = reduced.limbs;
        base_limbs.resize(k, 0);
        let base_m = self.mul_raw(&base_limbs, &self.r2);
        let mut one = vec![0u64; k];
        one[0] = 1;
        let mut acc = self.mul_raw(&one, &self.r2);
        for i in (0..exp.bit_len()).rev() {
            acc = self.mul_raw(&acc, &acc);
            if exp.bit(i) {
                acc = self.mul_raw(&acc, &base_m);
            }
        }
        let final_limbs = self.mul_raw(&acc, &one);
        let mut out = BigUint { limbs: final_limbs };
        out.trim();
        out
    }

    fn mod_mul(&self, a: &BigUint, b: &BigUint) -> BigUint {
        let k = self.modulus.len();
        let mut al = a.limbs.clone();
        let mut bl = b.limbs.clone();
        al.resize(k, 0);
        bl.resize(k, 0);
        let am = self.mul_raw(&al, &self.r2);
        let bm = self.mul_raw(&bl, &self.r2);
        let mut one = vec![0u64; k];
        one[0] = 1;
        let prod = self.mul_raw(&am, &bm);
        let mut out = BigUint {
            limbs: self.mul_raw(&prod, &one),
        };
        out.trim();
        out
    }
}

struct P256Curve {
    p: BigUint,
    n: BigUint,
    b: BigUint,
    gx: BigUint,
    gy: BigUint,
    p_minus_2: BigUint,
    n_minus_2: BigUint,
}

impl P256Curve {
    fn new() -> Self {
        let p = BigUint::from_be_bytes(&[
            0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xff, 0xff,
        ]);
        let n = BigUint::from_be_bytes(&[
            0xff, 0xff, 0xff, 0xff, 0x00, 0x00, 0x00, 0x00, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff,
            0xff, 0xff, 0xbc, 0xe6, 0xfa, 0xad, 0xa7, 0x17, 0x9e, 0x84, 0xf3, 0xb9, 0xca, 0xc2,
            0xfc, 0x63, 0x25, 0x51,
        ]);
        let b = BigUint::from_be_bytes(&[
            0x5a, 0xc6, 0x35, 0xd8, 0xaa, 0x3a, 0x93, 0xe7, 0xb3, 0xeb, 0xbd, 0x55, 0x76, 0x98,
            0x86, 0xbc, 0x65, 0x1d, 0x06, 0xb0, 0xcc, 0x53, 0xb0, 0xf6, 0x3b, 0xce, 0x3c, 0x3e,
            0x27, 0xd2, 0x60, 0x4b,
        ]);
        let gx = BigUint::from_be_bytes(&[
            0x6b, 0x17, 0xd1, 0xf2, 0xe1, 0x2c, 0x42, 0x47, 0xf8, 0xbc, 0xe6, 0xe5, 0x63, 0xa4,
            0x40, 0xf2, 0x77, 0x03, 0x7d, 0x81, 0x2d, 0xeb, 0x33, 0xa0, 0xf4, 0xa1, 0x39, 0x45,
            0xd8, 0x98, 0xc2, 0x96,
        ]);
        let gy = BigUint::from_be_bytes(&[
            0x4f, 0xe3, 0x42, 0xe2, 0xfe, 0x1a, 0x7f, 0x9b, 0x8e, 0xe7, 0xeb, 0x4a, 0x7c, 0x0f,
            0x9e, 0x16, 0x2b, 0xce, 0x33, 0x57, 0x6b, 0x31, 0x5e, 0xce, 0xcb, 0xb6, 0x40, 0x68,
            0x37, 0xbf, 0x51, 0xf5,
        ]);
        let two = BigUint::from_u64(2);
        let p_minus_2 = p.sub_val(&two);
        let n_minus_2 = n.sub_val(&two);
        Self {
            p,
            n,
            b,
            gx,
            gy,
            p_minus_2,
            n_minus_2,
        }
    }

    fn is_on_curve(&self, x: &BigUint, y: &BigUint) -> bool {
        if x.cmp_val(&self.p) != Ordering::Less || y.cmp_val(&self.p) != Ordering::Less {
            return false;
        }
        if x.is_zero() && y.is_zero() {
            return false;
        }
        let Ok(mont_p) = MontCtx::new(&self.p) else {
            return false;
        };
        let lhs = mont_p.mod_mul(y, y);
        let x2 = mont_p.mod_mul(x, x);
        let x3 = mont_p.mod_mul(&x2, x);
        let three_x = x.mod_add(x, &self.p).mod_add(x, &self.p);
        let rhs = x3.mod_sub(&three_x, &self.p).mod_add(&self.b, &self.p);
        lhs == rhs
    }

    fn double_jacobian(
        &self,
        mont_p: &MontCtx<'_>,
        x1: &BigUint,
        y1: &BigUint,
        z1: &BigUint,
    ) -> (BigUint, BigUint, BigUint) {
        if z1.is_zero() || y1.is_zero() {
            return (
                BigUint::from_u64(1),
                BigUint::from_u64(1),
                BigUint::from_u64(0),
            );
        }
        let z1_sq = mont_p.mod_mul(z1, z1);
        let x_minus_z = x1.mod_sub(&z1_sq, &self.p);
        let x_plus_z = x1.mod_add(&z1_sq, &self.p);
        let delta = mont_p.mod_mul(&x_minus_z, &x_plus_z);
        let m = delta.mod_add(&delta, &self.p).mod_add(&delta, &self.p);

        let y1_sq = mont_p.mod_mul(y1, y1);
        let s_raw = mont_p.mod_mul(x1, &y1_sq);
        let s = s_raw
            .mod_add(&s_raw, &self.p)
            .mod_add(&s_raw.mod_add(&s_raw, &self.p), &self.p);

        let m_sq = mont_p.mod_mul(&m, &m);
        let two_s = s.mod_add(&s, &self.p);
        let x3 = m_sq.mod_sub(&two_s, &self.p);

        let s_minus_x3 = s.mod_sub(&x3, &self.p);
        let y1_4 = mont_p.mod_mul(&y1_sq, &y1_sq);
        let y2 = y1_4.mod_add(&y1_4, &self.p);
        let y4 = y2.mod_add(&y2, &self.p);
        let eight_y4 = y4.mod_add(&y4, &self.p);
        let y3 = mont_p.mod_mul(&m, &s_minus_x3).mod_sub(&eight_y4, &self.p);

        let yz = mont_p.mod_mul(y1, z1);
        let z3 = yz.mod_add(&yz, &self.p);
        (x3, y3, z3)
    }

    fn add_jacobian(
        &self,
        mont_p: &MontCtx<'_>,
        p1: &(BigUint, BigUint, BigUint),
        p2: &(BigUint, BigUint, BigUint),
    ) -> (BigUint, BigUint, BigUint) {
        if p1.2.is_zero() {
            return p2.clone();
        }
        if p2.2.is_zero() {
            return p1.clone();
        }
        let z1_sq = mont_p.mod_mul(&p1.2, &p1.2);
        let z2_sq = mont_p.mod_mul(&p2.2, &p2.2);
        let u1 = mont_p.mod_mul(&p1.0, &z2_sq);
        let u2 = mont_p.mod_mul(&p2.0, &z1_sq);
        let z1_cu = mont_p.mod_mul(&z1_sq, &p1.2);
        let z2_cu = mont_p.mod_mul(&z2_sq, &p2.2);
        let s1 = mont_p.mod_mul(&p1.1, &z2_cu);
        let s2 = mont_p.mod_mul(&p2.1, &z1_cu);
        if u1 == u2 {
            if s1 != s2 {
                return (
                    BigUint::from_u64(1),
                    BigUint::from_u64(1),
                    BigUint::from_u64(0),
                );
            }
            return self.double_jacobian(mont_p, &p1.0, &p1.1, &p1.2);
        }
        let h = u2.mod_sub(&u1, &self.p);
        let i_val = {
            let two_h = h.mod_add(&h, &self.p);
            mont_p.mod_mul(&two_h, &two_h)
        };
        let j = mont_p.mod_mul(&h, &i_val);
        let r = {
            let diff = s2.mod_sub(&s1, &self.p);
            diff.mod_add(&diff, &self.p)
        };
        let v = mont_p.mod_mul(&u1, &i_val);
        let r_sq = mont_p.mod_mul(&r, &r);
        let two_v = v.mod_add(&v, &self.p);
        let x3 = r_sq.mod_sub(&j, &self.p).mod_sub(&two_v, &self.p);
        let v_minus_x3 = v.mod_sub(&x3, &self.p);
        let s1_j = mont_p.mod_mul(&s1, &j);
        let two_s1_j = s1_j.mod_add(&s1_j, &self.p);
        let y3 = mont_p.mod_mul(&r, &v_minus_x3).mod_sub(&two_s1_j, &self.p);
        let z_sum = p1.2.mod_add(&p2.2, &self.p);
        let z3 = mont_p.mod_mul(&z_sum, &z_sum);
        let z3 = z3.mod_sub(&z1_sq, &self.p).mod_sub(&z2_sq, &self.p);
        let z3 = mont_p.mod_mul(&z3, &h);
        (x3, y3, z3)
    }

    fn scalar_mul(
        &self,
        mont_p: &MontCtx<'_>,
        k: &BigUint,
        qx: &BigUint,
        qy: &BigUint,
    ) -> (BigUint, BigUint, BigUint) {
        let mut acc = (
            BigUint::from_u64(1),
            BigUint::from_u64(1),
            BigUint::from_u64(0),
        );
        let base = (qx.clone(), qy.clone(), BigUint::from_u64(1));
        for i in (0..k.bit_len()).rev() {
            acc = self.double_jacobian(mont_p, &acc.0, &acc.1, &acc.2);
            if k.bit(i) {
                acc = self.add_jacobian(mont_p, &acc, &base);
            }
        }
        acc
    }

    fn to_affine(
        &self,
        mont_p: &MontCtx<'_>,
        pt: &(BigUint, BigUint, BigUint),
    ) -> Option<(BigUint, BigUint)> {
        if pt.2.is_zero() {
            return None;
        }
        let z_inv = mont_p.mod_pow(&pt.2, &self.p_minus_2, &self.p);
        let z_inv_sq = mont_p.mod_mul(&z_inv, &z_inv);
        let z_inv_cu = mont_p.mod_mul(&z_inv_sq, &z_inv);
        let x = mont_p.mod_mul(&pt.0, &z_inv_sq);
        let y = mont_p.mod_mul(&pt.1, &z_inv_cu);
        Some((x, y))
    }
}

pub fn parse_p256_spki_b64(spki_b64: &str) -> Result<(Vec<u8>, Vec<u8>), &'static str> {
    let der = base64_decode(spki_b64)?;
    let mut root = DerCursor::new(&der);
    let spki = root.read_tlv(0x30)?;
    if !root.is_empty() {
        return Err("trailing bytes in SPKI");
    }
    let mut spki_cur = DerCursor::new(spki);
    let alg = spki_cur.read_tlv(0x30)?;
    let bit_string = spki_cur.read_tlv(0x03)?;
    if !spki_cur.is_empty() {
        return Err("unexpected extra fields in SPKI");
    }
    let mut alg_cur = DerCursor::new(alg);
    let alg_oid = alg_cur.read_tlv(0x06)?;
    let curve_oid = alg_cur.read_tlv(0x06)?;
    if !alg_cur.is_empty() || alg_oid != OID_EC_PUBLIC_KEY || curve_oid != OID_PRIME256V1 {
        return Err("SPKI is not NIST P-256");
    }
    if bit_string.len() != 66 || bit_string[0] != 0x00 || bit_string[1] != 0x04 {
        return Err("invalid uncompressed P-256 public key point");
    }
    let x_bytes = &bit_string[2..34];
    let y_bytes = &bit_string[34..66];
    let curve = P256Curve::new();
    let x = BigUint::from_be_bytes(x_bytes);
    let y = BigUint::from_be_bytes(y_bytes);
    if !curve.is_on_curve(&x, &y) {
        return Err("P-256 point is not on curve");
    }
    Ok((x_bytes.to_vec(), y_bytes.to_vec()))
}

pub fn is_valid_p256_spki_b64(spki_b64: &str) -> bool {
    parse_p256_spki_b64(spki_b64).is_ok()
}

pub fn verify_p256_der_signature(
    spki_b64: &str,
    message: &[u8],
    der_sig_b64: &str,
) -> Result<(), &'static str> {
    let (qx_bytes, qy_bytes) = parse_p256_spki_b64(spki_b64)?;
    let sig_der = base64_decode(der_sig_b64)?;
    let mut root = DerCursor::new(&sig_der);
    let seq = root.read_tlv(0x30)?;
    if !root.is_empty() {
        return Err("trailing bytes in ECDSA signature");
    }
    let mut seq_cur = DerCursor::new(seq);
    let r_bytes = seq_cur.read_positive_int_be()?;
    let s_bytes = seq_cur.read_positive_int_be()?;
    if !seq_cur.is_empty() {
        return Err("trailing fields in ECDSA signature");
    }

    let curve = P256Curve::new();
    let r = BigUint::from_be_bytes(r_bytes);
    let s = BigUint::from_be_bytes(s_bytes);
    if r.is_zero()
        || r.cmp_val(&curve.n) != Ordering::Less
        || s.is_zero()
        || s.cmp_val(&curve.n) != Ordering::Less
    {
        return Err("ECDSA signature scalar out of range");
    }

    let digest: [u8; 32] = Sha256::digest(message).into();
    let z = BigUint::from_be_bytes(&digest).mod_reduce(&curve.n);

    let mont_n = MontCtx::new(&curve.n)?;
    let mont_p = MontCtx::new(&curve.p)?;
    let w = mont_n.mod_pow(&s, &curve.n_minus_2, &curve.n);
    let u1 = mont_n.mod_mul(&z, &w);
    let u2 = mont_n.mod_mul(&r, &w);

    let qx = BigUint::from_be_bytes(&qx_bytes);
    let qy = BigUint::from_be_bytes(&qy_bytes);
    let p1 = curve.scalar_mul(&mont_p, &u1, &curve.gx, &curve.gy);
    let p2 = curve.scalar_mul(&mont_p, &u2, &qx, &qy);
    let sum = curve.add_jacobian(&mont_p, &p1, &p2);
    let (rx, _) = curve
        .to_affine(&mont_p, &sum)
        .ok_or("signature point at infinity")?;
    if rx.mod_reduce(&curve.n) != r {
        return Err("ECDSA signature verification failed");
    }
    Ok(())
}

fn parse_p256_private_scalar(pem: &str) -> Result<Vec<u8>, &'static str> {
    if let Ok(der) = extract_pem_der(pem, "PRIVATE KEY") {
        let mut root = DerCursor::new(&der);
        let pkcs8 = root.read_tlv(0x30)?;
        if !root.is_empty() {
            return Err("trailing bytes in PKCS8");
        }
        let mut cur = DerCursor::new(pkcs8);
        let _ver = cur.read_uint_be_allow_zero()?;
        let alg = cur.read_tlv(0x30)?;
        let ec_key_bytes = cur.read_tlv(0x04)?;
        let mut alg_cur = DerCursor::new(alg);
        let alg_oid = alg_cur.read_tlv(0x06)?;
        let curve_oid = alg_cur.read_tlv(0x06)?;
        if alg_oid != OID_EC_PUBLIC_KEY || curve_oid != OID_PRIME256V1 {
            return Err("PKCS8 key is not P-256");
        }
        return parse_sec1_ec_scalar(ec_key_bytes);
    }
    let sec1 = extract_pem_der(pem, "EC PRIVATE KEY")?;
    parse_sec1_ec_scalar(&sec1)
}

fn parse_sec1_ec_scalar(der: &[u8]) -> Result<Vec<u8>, &'static str> {
    let mut root = DerCursor::new(der);
    let seq = root.read_tlv(0x30)?;
    if !root.is_empty() {
        return Err("trailing bytes in EC key");
    }
    let mut cur = DerCursor::new(seq);
    let _ver = cur.read_positive_int_be()?;
    let priv_octets = cur.read_tlv(0x04)?;
    if priv_octets.is_empty() || priv_octets.len() > 32 {
        return Err("invalid P-256 private scalar length");
    }
    let mut scalar = vec![0u8; 32];
    scalar[32 - priv_octets.len()..].copy_from_slice(priv_octets);
    Ok(scalar)
}

fn rfc6979_p256_k(curve: &P256Curve, priv_scalar: &[u8], h1: &[u8; 32]) -> BigUint {
    let mut x = [0u8; 32];
    x.copy_from_slice(priv_scalar);
    let mut v = [0x01u8; 32];
    let mut k_hmac = [0x00u8; 32];

    let mut msg0 = Vec::with_capacity(97);
    msg0.extend_from_slice(&v);
    msg0.push(0x00);
    msg0.extend_from_slice(&x);
    msg0.extend_from_slice(h1);
    k_hmac = hmac_sha256(&k_hmac, &msg0);
    v = hmac_sha256(&k_hmac, &v);

    let mut msg1 = Vec::with_capacity(97);
    msg1.extend_from_slice(&v);
    msg1.push(0x01);
    msg1.extend_from_slice(&x);
    msg1.extend_from_slice(h1);
    k_hmac = hmac_sha256(&k_hmac, &msg1);
    v = hmac_sha256(&k_hmac, &v);

    loop {
        v = hmac_sha256(&k_hmac, &v);
        let candidate = BigUint::from_be_bytes(&v);
        if !candidate.is_zero() && candidate.cmp_val(&curve.n) == Ordering::Less {
            return candidate;
        }
        let mut retry = Vec::with_capacity(33);
        retry.extend_from_slice(&v);
        retry.push(0x00);
        k_hmac = hmac_sha256(&k_hmac, &retry);
        v = hmac_sha256(&k_hmac, &v);
    }
}

pub fn sign_jwt_es256(
    header_json: &str,
    claims_json: &str,
    pem: &str,
) -> Result<String, &'static str> {
    let curve = P256Curve::new();
    let d_bytes = parse_p256_private_scalar(pem)?;
    let d = BigUint::from_be_bytes(&d_bytes);
    if d.is_zero() || d.cmp_val(&curve.n) != Ordering::Less {
        return Err("P-256 private scalar out of range");
    }
    let signing_input = format!(
        "{}.{}",
        base64url_encode(header_json.as_bytes()),
        base64url_encode(claims_json.as_bytes())
    );
    let digest: [u8; 32] = Sha256::digest(signing_input.as_bytes()).into();
    let z = BigUint::from_be_bytes(&digest).mod_reduce(&curve.n);
    let h1 = z.to_be_bytes(32)?;
    let mut h1_arr = [0u8; 32];
    h1_arr.copy_from_slice(&h1);

    let mont_p = MontCtx::new(&curve.p)?;
    let mont_n = MontCtx::new(&curve.n)?;
    let mut k = rfc6979_p256_k(&curve, &d_bytes, &h1_arr);
    loop {
        let pt = curve.scalar_mul(&mont_p, &k, &curve.gx, &curve.gy);
        if let Some((rx, _)) = curve.to_affine(&mont_p, &pt) {
            let r = rx.mod_reduce(&curve.n);
            if !r.is_zero() {
                let k_inv = mont_n.mod_pow(&k, &curve.n_minus_2, &curve.n);
                let rd = mont_n.mod_mul(&r, &d);
                let rhs = z.mod_add(&rd, &curve.n);
                let s = mont_n.mod_mul(&k_inv, &rhs);
                if !s.is_zero() {
                    let mut raw_sig = Vec::with_capacity(64);
                    raw_sig.extend_from_slice(&r.to_be_bytes(32)?);
                    raw_sig.extend_from_slice(&s.to_be_bytes(32)?);
                    return Ok(format!("{signing_input}.{}", base64url_encode(&raw_sig)));
                }
            }
        }
        k = k.mod_add(&BigUint::from_u64(1), &curve.n);
    }
}

pub fn sign_jwt_rs256(
    header_json: &str,
    claims_json: &str,
    pem: &str,
) -> Result<String, &'static str> {
    let der = extract_pem_der(pem, "PRIVATE KEY")?;
    let mut root = DerCursor::new(&der);
    let pkcs8 = root.read_tlv(0x30)?;
    if !root.is_empty() {
        return Err("trailing bytes in RSA PKCS8");
    }
    let mut cur = DerCursor::new(pkcs8);
    let _ver = cur.read_uint_be_allow_zero()?;
    let alg = cur.read_tlv(0x30)?;
    let rsa_der = cur.read_tlv(0x04)?;
    let mut alg_cur = DerCursor::new(alg);
    if alg_cur.read_tlv(0x06)? != OID_RSA_ENCRYPTION {
        return Err("PKCS8 key is not RSA");
    }

    let mut rsa_root = DerCursor::new(rsa_der);
    let rsa_seq = rsa_root.read_tlv(0x30)?;
    if !rsa_root.is_empty() {
        return Err("trailing bytes in RSA key");
    }
    let mut rsa_cur = DerCursor::new(rsa_seq);
    let _rsa_ver = rsa_cur.read_uint_be_allow_zero()?;
    let n_bytes = rsa_cur.read_positive_int_be()?;
    let _e_bytes = rsa_cur.read_positive_int_be()?;
    let d_bytes = rsa_cur.read_positive_int_be()?;
    let n = BigUint::from_be_bytes(n_bytes);
    let d = BigUint::from_be_bytes(d_bytes);
    let k_len = n_bytes.len();
    if k_len < SHA256_DIGEST_INFO_PREFIX.len() + 32 + 11 {
        return Err("RSA modulus too small for RS256");
    }

    let signing_input = format!(
        "{}.{}",
        base64url_encode(header_json.as_bytes()),
        base64url_encode(claims_json.as_bytes())
    );
    let digest: [u8; 32] = Sha256::digest(signing_input.as_bytes()).into();
    let t_len = SHA256_DIGEST_INFO_PREFIX.len() + 32;
    let ps_len = k_len - t_len - 3;
    let mut em = Vec::with_capacity(k_len);
    em.push(0x00);
    em.push(0x01);
    em.extend(std::iter::repeat_n(0xff, ps_len));
    em.push(0x00);
    em.extend_from_slice(SHA256_DIGEST_INFO_PREFIX);
    em.extend_from_slice(&digest);

    let msg = BigUint::from_be_bytes(&em);
    let mont = MontCtx::new(&n)?;
    let sig_int = mont.mod_pow(&msg, &d, &n);
    let sig_bytes = sig_int.to_be_bytes(k_len)?;
    Ok(format!("{signing_input}.{}", base64url_encode(&sig_bytes)))
}
