use sha2::{Digest, Sha256};
use std::cmp::Ordering;

use crate::p256_verify::{
    BigUint, DerCursor, MontCtx, OID_EC_PUBLIC_KEY, OID_PRIME256V1, P256Curve,
};
pub use crate::p256_verify::{base64_decode, parse_p256_spki_b64, verify_p256_der_signature};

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

const OID_RSA_ENCRYPTION: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x01];
const SHA256_DIGEST_INFO_PREFIX: &[u8] = &[
    0x30, 0x31, 0x30, 0x0d, 0x06, 0x09, 0x60, 0x86, 0x48, 0x01, 0x65, 0x03, 0x04, 0x02, 0x01, 0x05,
    0x00, 0x04, 0x20,
];

pub fn is_valid_p256_spki_b64(spki_b64: &str) -> bool {
    parse_p256_spki_b64(spki_b64).is_ok()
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
