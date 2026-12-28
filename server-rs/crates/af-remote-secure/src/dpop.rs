use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashSet};
use std::fmt;

use af_protocol::{
    REMOTE_DEFAULT_DPOP_MAX_AGE_SECS, REMOTE_DPOP_MAX_FUTURE_SKEW_SECS, REMOTE_P256_PUBKEY_LEN,
    REMOTE_P256_SIG_LEN, validate_remote_identifier,
};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use crate::error::SecureError;
use crate::identity::{IdentityKeypair, IdentityPublicKey};

pub const MAX_CACHED_DPOP_JTIS: usize = 16_384;
const MAX_DPOP_PROOF_BYTES: usize = 4_096;
const PKCE_VERIFIER_RANDOM_BYTES: usize = 32;
const PKCE_MIN_VERIFIER_LEN: usize = 43;
const PKCE_MAX_VERIFIER_LEN: usize = 128;
const JTI_RANDOM_BYTES: usize = 16;

const B64U_TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

pub fn base64url_encode(input: &[u8]) -> String {
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i + 3 <= input.len() {
        let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8) | (input[i + 2] as u32);
        out.push(B64U_TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(B64U_TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(B64U_TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(B64U_TABLE[(n & 0x3f) as usize] as char);
        i += 3;
    }
    match input.len() - i {
        1 => {
            let n = (input[i] as u32) << 16;
            out.push(B64U_TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(B64U_TABLE[((n >> 12) & 0x3f) as usize] as char);
        }
        2 => {
            let n = ((input[i] as u32) << 16) | ((input[i + 1] as u32) << 8);
            out.push(B64U_TABLE[((n >> 18) & 0x3f) as usize] as char);
            out.push(B64U_TABLE[((n >> 12) & 0x3f) as usize] as char);
            out.push(B64U_TABLE[((n >> 6) & 0x3f) as usize] as char);
        }
        _ => {}
    }
    out
}

fn b64u_val(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

pub fn base64url_decode(input: &str) -> Result<Vec<u8>, SecureError> {
    let bytes = input.as_bytes();
    if bytes.is_empty() || bytes.len() % 4 == 1 {
        return Err(SecureError::DpopInvalid("base64url"));
    }
    let mut out = Vec::with_capacity((bytes.len() * 3) / 4);
    let mut i = 0;
    while i + 4 <= bytes.len() {
        let a = b64u_val(bytes[i]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
        let b = b64u_val(bytes[i + 1]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
        let c = b64u_val(bytes[i + 2]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
        let d = b64u_val(bytes[i + 3]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
        let n = (a << 18) | (b << 12) | (c << 6) | d;
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
        i += 4;
    }
    match bytes.len() - i {
        0 => {}
        2 => {
            let a = b64u_val(bytes[i]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
            let b = b64u_val(bytes[i + 1]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
            if (b & 0x0f) != 0 {
                return Err(SecureError::DpopInvalid("base64url_noncanonical"));
            }
            out.push(((a << 2) | (b >> 4)) as u8);
        }
        3 => {
            let a = b64u_val(bytes[i]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
            let b = b64u_val(bytes[i + 1]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
            let c = b64u_val(bytes[i + 2]).ok_or(SecureError::DpopInvalid("base64url"))? as u32;
            if (c & 0x03) != 0 {
                return Err(SecureError::DpopInvalid("base64url_noncanonical"));
            }
            out.push(((a << 2) | (b >> 4)) as u8);
            out.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
        }
        _ => return Err(SecureError::DpopInvalid("base64url")),
    }
    Ok(out)
}

pub fn generate_pkce_verifier() -> Result<Zeroizing<String>, SecureError> {
    let rng = SystemRandom::new();
    let mut raw = Zeroizing::new([0u8; PKCE_VERIFIER_RANDOM_BYTES]);
    rng.fill(raw.as_mut_slice())
        .map_err(|_| SecureError::RngFailed)?;
    Ok(Zeroizing::new(base64url_encode(raw.as_slice())))
}

pub fn pkce_code_challenge_s256(verifier: &str) -> Result<String, SecureError> {
    if verifier.len() < PKCE_MIN_VERIFIER_LEN || verifier.len() > PKCE_MAX_VERIFIER_LEN {
        return Err(SecureError::PkceInvalid);
    }
    if !verifier
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~'))
    {
        return Err(SecureError::PkceInvalid);
    }
    Ok(base64url_encode(
        digest(&SHA256, verifier.as_bytes()).as_ref(),
    ))
}

pub fn verify_pkce_s256(verifier: &str, expected_challenge: &str) -> Result<(), SecureError> {
    let derived = pkce_code_challenge_s256(verifier)?;
    let matches: bool = derived
        .as_bytes()
        .ct_eq(expected_challenge.as_bytes())
        .into();
    if !matches {
        return Err(SecureError::PkceInvalid);
    }
    Ok(())
}

pub fn compute_ath(access_token: &str) -> String {
    base64url_encode(digest(&SHA256, access_token.as_bytes()).as_ref())
}

pub fn generate_dpop_jti() -> Result<String, SecureError> {
    let rng = SystemRandom::new();
    let mut raw = [0u8; JTI_RANDOM_BYTES];
    rng.fill(&mut raw).map_err(|_| SecureError::RngFailed)?;
    Ok(base64url_encode(&raw))
}

pub fn compute_dpop_jkt(pubkey: &IdentityPublicKey) -> Result<String, SecureError> {
    let bytes = pubkey.as_bytes();
    if bytes[0] != 0x04 {
        return Err(SecureError::InvalidKey("p256_public_prefix"));
    }
    let x = base64url_encode(&bytes[1..33]);
    let y = base64url_encode(&bytes[33..65]);
    let canonical = format!(r#"{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}}"#);
    Ok(base64url_encode(
        digest(&SHA256, canonical.as_bytes()).as_ref(),
    ))
}

fn validate_safe_json_str(value: &str, field: &'static str) -> Result<(), SecureError> {
    if value.is_empty()
        || !value
            .bytes()
            .all(|b| (0x20..=0x7e).contains(&b) && !matches!(b, b'"' | b'\\'))
    {
        return Err(SecureError::DpopInvalid(field));
    }
    Ok(())
}

fn validate_http_method(htm: &str) -> Result<(), SecureError> {
    if htm.is_empty() || htm.len() > 16 || !htm.bytes().all(|b| b.is_ascii_uppercase()) {
        return Err(SecureError::DpopInvalid("htm"));
    }
    Ok(())
}

fn validate_htu(htu: &str) -> Result<(), SecureError> {
    if htu.is_empty() || htu.len() > 512 {
        return Err(SecureError::DpopInvalid("htu"));
    }
    let rest = htu
        .strip_prefix("https://")
        .or_else(|| htu.strip_prefix("http://"))
        .ok_or(SecureError::DpopInvalid("htu"))?;
    if rest.is_empty()
        || rest.contains('?')
        || rest.contains('#')
        || !rest
            .bytes()
            .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\'))
    {
        return Err(SecureError::DpopInvalid("htu"));
    }
    Ok(())
}

#[derive(Debug, Clone)]
pub struct DpopProofClaims<'a> {
    pub htm: &'a str,
    pub htu: &'a str,
    pub iat: u64,
    pub jti: &'a str,
    pub ath: Option<&'a str>,
}

pub fn create_dpop_proof(
    keypair: &IdentityKeypair,
    claims: &DpopProofClaims<'_>,
) -> Result<String, SecureError> {
    validate_http_method(claims.htm)?;
    validate_htu(claims.htu)?;
    validate_remote_identifier(claims.jti, "jti").map_err(|_| SecureError::DpopInvalid("jti"))?;
    if let Some(ath) = claims.ath {
        validate_safe_json_str(ath, "ath")?;
    }
    let pk = keypair.public_key();
    let pk_bytes = pk.as_bytes();
    let x = base64url_encode(&pk_bytes[1..33]);
    let y = base64url_encode(&pk_bytes[33..65]);
    let header_json = format!(
        r#"{{"alg":"ES256","jwk":{{"crv":"P-256","kty":"EC","x":"{x}","y":"{y}"}},"typ":"dpop+jwt"}}"#
    );
    let payload_json = match claims.ath {
        Some(ath) => format!(
            r#"{{"ath":"{ath}","htm":"{}","htu":"{}","iat":{},"jti":"{}"}}"#,
            claims.htm, claims.htu, claims.iat, claims.jti
        ),
        None => format!(
            r#"{{"htm":"{}","htu":"{}","iat":{},"jti":"{}"}}"#,
            claims.htm, claims.htu, claims.iat, claims.jti
        ),
    };
    let signing_input = format!(
        "{}.{}",
        base64url_encode(header_json.as_bytes()),
        base64url_encode(payload_json.as_bytes())
    );
    let sig = keypair.sign(signing_input.as_bytes())?;
    Ok(format!("{signing_input}.{}", base64url_encode(&sig)))
}

enum JsonVal {
    Str(String),
    U64(u64),
    Obj(BTreeMap<String, JsonVal>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(input: &'a str) -> Self {
        Self {
            bytes: input.as_bytes(),
            pos: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), SecureError> {
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == expected {
            self.pos += 1;
            Ok(())
        } else {
            Err(SecureError::DpopInvalid("json"))
        }
    }

    fn parse_string(&mut self) -> Result<String, SecureError> {
        self.expect_byte(b'"')?;
        let start = self.pos;
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b == b'"' {
                let s = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| SecureError::DpopInvalid("json_utf8"))?;
                self.pos += 1;
                return Ok(s.to_owned());
            }
            if b == b'\\' || !(0x20..=0x7e).contains(&b) {
                return Err(SecureError::DpopInvalid("json_string"));
            }
            self.pos += 1;
        }
        Err(SecureError::DpopInvalid("json_string"))
    }

    fn parse_u64(&mut self) -> Result<u64, SecureError> {
        self.skip_ws();
        let start = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(SecureError::DpopInvalid("json_number"));
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| SecureError::DpopInvalid("json_number"))?;
        if s.len() > 1 && s.starts_with('0') {
            return Err(SecureError::DpopInvalid("json_number"));
        }
        s.parse::<u64>()
            .map_err(|_| SecureError::DpopInvalid("json_number"))
    }

    fn parse_object(&mut self, depth: u8) -> Result<BTreeMap<String, JsonVal>, SecureError> {
        if depth > 2 {
            return Err(SecureError::DpopInvalid("json_depth"));
        }
        self.expect_byte(b'{')?;
        let mut map = BTreeMap::new();
        self.skip_ws();
        if self.pos < self.bytes.len() && self.bytes[self.pos] == b'}' {
            self.pos += 1;
            return Ok(map);
        }
        loop {
            let key = self.parse_string()?;
            self.expect_byte(b':')?;
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err(SecureError::DpopInvalid("json"));
            }
            let val = match self.bytes[self.pos] {
                b'"' => JsonVal::Str(self.parse_string()?),
                b'{' => JsonVal::Obj(self.parse_object(depth + 1)?),
                b'0'..=b'9' => JsonVal::U64(self.parse_u64()?),
                _ => return Err(SecureError::DpopInvalid("json_value")),
            };
            if map.insert(key, val).is_some() {
                return Err(SecureError::DpopInvalid("duplicate_key"));
            }
            self.skip_ws();
            if self.pos >= self.bytes.len() {
                return Err(SecureError::DpopInvalid("json"));
            }
            match self.bytes[self.pos] {
                b',' => {
                    self.pos += 1;
                }
                b'}' => {
                    self.pos += 1;
                    break;
                }
                _ => return Err(SecureError::DpopInvalid("json")),
            }
        }
        Ok(map)
    }

    fn finish(mut self) -> Result<(), SecureError> {
        self.skip_ws();
        if self.pos != self.bytes.len() {
            return Err(SecureError::DpopInvalid("json_trailing"));
        }
        Ok(())
    }
}

fn parse_json_object(bytes: &[u8]) -> Result<BTreeMap<String, JsonVal>, SecureError> {
    let text = std::str::from_utf8(bytes).map_err(|_| SecureError::DpopInvalid("json_utf8"))?;
    let mut parser = JsonParser::new(text);
    let obj = parser.parse_object(0)?;
    parser.finish()?;
    Ok(obj)
}

fn take_str(map: &mut BTreeMap<String, JsonVal>, key: &'static str) -> Result<String, SecureError> {
    match map.remove(key) {
        Some(JsonVal::Str(s)) => Ok(s),
        _ => Err(SecureError::DpopInvalid(key)),
    }
}

fn take_u64(map: &mut BTreeMap<String, JsonVal>, key: &'static str) -> Result<u64, SecureError> {
    match map.remove(key) {
        Some(JsonVal::U64(n)) => Ok(n),
        _ => Err(SecureError::DpopInvalid(key)),
    }
}

fn take_obj(
    map: &mut BTreeMap<String, JsonVal>,
    key: &'static str,
) -> Result<BTreeMap<String, JsonVal>, SecureError> {
    match map.remove(key) {
        Some(JsonVal::Obj(o)) => Ok(o),
        _ => Err(SecureError::DpopInvalid(key)),
    }
}

#[derive(Clone)]
pub struct DpopExpectedRequest<'a> {
    pub htm: &'a str,
    pub htu: &'a str,
    pub now_secs: u64,
    pub expected_access_token: Option<&'a str>,
    pub expected_pubkey: Option<&'a IdentityPublicKey>,
}

impl fmt::Debug for DpopExpectedRequest<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DpopExpectedRequest")
            .field("htm", &self.htm)
            .field("htu", &self.htu)
            .field("now_secs", &self.now_secs)
            .field(
                "expected_access_token",
                &self.expected_access_token.map(|_| "[REDACTED]"),
            )
            .field("expected_pubkey", &self.expected_pubkey)
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedDpopProof {
    pub pubkey: IdentityPublicKey,
    pub jkt: String,
    pub htm: String,
    pub htu: String,
    pub iat: u64,
    pub jti: String,
    pub ath: Option<String>,
}

pub struct DpopVerifier {
    max_age_secs: u64,
    max_future_skew_secs: u64,
    max_cached_jtis: usize,
    high_water_now_secs: u64,
    seen_jtis: HashSet<String>,
    expiry_heap: BinaryHeap<Reverse<(u64, String)>>,
}

impl fmt::Debug for DpopVerifier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DpopVerifier")
            .field("max_age_secs", &self.max_age_secs)
            .field("max_future_skew_secs", &self.max_future_skew_secs)
            .field("max_cached_jtis", &self.max_cached_jtis)
            .field("cached_count", &self.seen_jtis.len())
            .finish()
    }
}

impl Default for DpopVerifier {
    fn default() -> Self {
        Self::new(
            REMOTE_DEFAULT_DPOP_MAX_AGE_SECS,
            REMOTE_DPOP_MAX_FUTURE_SKEW_SECS,
        )
    }
}

impl DpopVerifier {
    pub fn new(max_age_secs: u64, max_future_skew_secs: u64) -> Self {
        Self {
            max_age_secs,
            max_future_skew_secs,
            max_cached_jtis: MAX_CACHED_DPOP_JTIS,
            high_water_now_secs: 0,
            seen_jtis: HashSet::new(),
            expiry_heap: BinaryHeap::new(),
        }
    }

    pub fn with_max_cached_jtis(mut self, max_cached_jtis: usize) -> Result<Self, SecureError> {
        if max_cached_jtis == 0 || max_cached_jtis > MAX_CACHED_DPOP_JTIS {
            return Err(SecureError::DpopInvalid("max_cached_jtis"));
        }
        self.max_cached_jtis = max_cached_jtis;
        Ok(self)
    }

    pub fn cached_count(&self) -> usize {
        self.seen_jtis.len()
    }

    fn prune_expired(&mut self, effective_now_secs: u64) {
        while let Some(&Reverse((exp, ref jti))) = self.expiry_heap.peek() {
            if exp <= effective_now_secs {
                let removed = jti.clone();
                self.expiry_heap.pop();
                self.seen_jtis.remove(&removed);
            } else {
                break;
            }
        }
    }

    pub fn verify_proof(
        &mut self,
        proof: &str,
        expected: &DpopExpectedRequest<'_>,
    ) -> Result<VerifiedDpopProof, SecureError> {
        if proof.is_empty() || proof.len() > MAX_DPOP_PROOF_BYTES {
            return Err(SecureError::DpopInvalid("proof_len"));
        }
        validate_http_method(expected.htm)?;
        validate_htu(expected.htu)?;
        let mut parts = proof.split('.');
        let header_b64 = parts.next().ok_or(SecureError::DpopInvalid("format"))?;
        let payload_b64 = parts.next().ok_or(SecureError::DpopInvalid("format"))?;
        let sig_b64 = parts.next().ok_or(SecureError::DpopInvalid("format"))?;
        if parts.next().is_some()
            || header_b64.is_empty()
            || payload_b64.is_empty()
            || sig_b64.is_empty()
        {
            return Err(SecureError::DpopInvalid("format"));
        }

        let header_bytes = base64url_decode(header_b64)?;
        let mut header = parse_json_object(&header_bytes)?;
        let typ = take_str(&mut header, "typ")?;
        let alg = take_str(&mut header, "alg")?;
        let mut jwk = take_obj(&mut header, "jwk")?;
        if !header.is_empty() {
            return Err(SecureError::DpopInvalid("unknown_header_field"));
        }
        if typ != "dpop+jwt" {
            return Err(SecureError::DpopInvalid("typ"));
        }
        if alg != "ES256" {
            return Err(SecureError::DpopInvalid("alg"));
        }
        let kty = take_str(&mut jwk, "kty")?;
        let crv = take_str(&mut jwk, "crv")?;
        let x_b64 = take_str(&mut jwk, "x")?;
        let y_b64 = take_str(&mut jwk, "y")?;
        if !jwk.is_empty() {
            return Err(SecureError::DpopInvalid("unknown_jwk_field"));
        }
        if kty != "EC" || crv != "P-256" {
            return Err(SecureError::DpopInvalid("jwk_type"));
        }
        let x_bytes = base64url_decode(&x_b64)?;
        let y_bytes = base64url_decode(&y_b64)?;
        if x_bytes.len() != 32 || y_bytes.len() != 32 {
            return Err(SecureError::DpopInvalid("jwk_coord_len"));
        }
        let mut uncompressed = [0u8; REMOTE_P256_PUBKEY_LEN];
        uncompressed[0] = 0x04;
        uncompressed[1..33].copy_from_slice(&x_bytes);
        uncompressed[33..65].copy_from_slice(&y_bytes);
        let pubkey = IdentityPublicKey::from_bytes(&uncompressed)?;
        if let Some(exp_pk) = expected.expected_pubkey
            && !pubkey.ct_eq(exp_pk)
        {
            return Err(SecureError::DpopInvalid("pubkey_mismatch"));
        }

        let sig_bytes = base64url_decode(sig_b64)?;
        if sig_bytes.len() != REMOTE_P256_SIG_LEN {
            return Err(SecureError::SignatureInvalid);
        }
        let signing_input = &proof[..header_b64.len() + 1 + payload_b64.len()];
        pubkey.verify(signing_input.as_bytes(), &sig_bytes)?;

        let payload_bytes = base64url_decode(payload_b64)?;
        let mut payload = parse_json_object(&payload_bytes)?;
        let htm = take_str(&mut payload, "htm")?;
        let htu = take_str(&mut payload, "htu")?;
        let iat = take_u64(&mut payload, "iat")?;
        let jti = take_str(&mut payload, "jti")?;
        let ath = match payload.remove("ath") {
            Some(JsonVal::Str(s)) => Some(s),
            Some(_) => return Err(SecureError::DpopInvalid("ath")),
            None => None,
        };
        if !payload.is_empty() {
            return Err(SecureError::DpopInvalid("unknown_claim"));
        }
        validate_remote_identifier(&jti, "jti").map_err(|_| SecureError::DpopInvalid("jti"))?;
        if htm != expected.htm {
            return Err(SecureError::DpopInvalid("htm_mismatch"));
        }
        if htu != expected.htu {
            return Err(SecureError::DpopInvalid("htu_mismatch"));
        }

        match (expected.expected_access_token, ath.as_deref()) {
            (Some(token), Some(claimed_ath)) => {
                let expected_ath = compute_ath(token);
                let ok: bool = expected_ath.as_bytes().ct_eq(claimed_ath.as_bytes()).into();
                if !ok {
                    return Err(SecureError::DpopInvalid("ath_mismatch"));
                }
            }
            (Some(_), None) => return Err(SecureError::DpopInvalid("ath_missing")),
            (None, Some(_)) => return Err(SecureError::DpopInvalid("unexpected_ath")),
            (None, None) => {}
        }

        let effective_now = expected.now_secs.max(self.high_water_now_secs);
        let max_future_iat = effective_now
            .checked_add(self.max_future_skew_secs)
            .ok_or(SecureError::DpopExpired)?;
        let cache_exp = iat
            .checked_add(self.max_age_secs)
            .and_then(|v| v.checked_add(1))
            .ok_or(SecureError::DpopExpired)?;
        self.high_water_now_secs = effective_now;
        if iat > max_future_iat {
            return Err(SecureError::DpopExpired);
        }
        if effective_now.saturating_sub(iat) > self.max_age_secs {
            return Err(SecureError::DpopExpired);
        }

        self.prune_expired(effective_now);
        if self.seen_jtis.contains(&jti) {
            return Err(SecureError::DpopReplayed);
        }
        if self.seen_jtis.len() >= self.max_cached_jtis {
            return Err(SecureError::DpopCacheFull);
        }
        self.seen_jtis.insert(jti.clone());
        self.expiry_heap.push(Reverse((cache_exp, jti.clone())));

        let jkt = compute_dpop_jkt(&pubkey)?;
        Ok(VerifiedDpopProof {
            pubkey,
            jkt,
            htm,
            htu,
            iat,
            jti,
            ath,
        })
    }
}
