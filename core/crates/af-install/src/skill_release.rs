//! Signed skill releases for the managed user tier (design §32.x
//! `feat/178-managed-user-skills` 2·3): the envelope, the canonical signed
//! bytes (3-1~3-9), the trust-key file and the strict Ed25519 check.
//!
//! Everything here is a pure function of its arguments: no clock, no
//! environment, no file.

use crate::fsutil::sha256_hex;

pub const ENVELOPE_MAX: usize = 64 * 1024;
pub const MESSAGE_PREFIX: &[u8] = b"af-skill-release/1\n";
pub const KEY_FILE_PREFIX: &str = "af-skill-key/1 ed25519 ";
const ENVELOPE_FIXED: usize = 230;
const FILE_FIXED: usize = 96;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManifestFile {
    pub path: String,
    pub sha256: String,
    pub size: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Manifest {
    pub name: String,
    pub version: String,
    pub files: Vec<ManifestFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub manifest: Manifest,
    pub signer: String,
    pub sig: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Json {
    Str(String),
    Num(u64),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
    depth: usize,
}

impl<'a> Reader<'a> {
    fn blank(&mut self) {
        while self
            .bytes
            .get(self.at)
            .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r'))
        {
            self.at += 1;
        }
    }

    fn take(&mut self, expected: u8) -> Result<(), String> {
        self.blank();
        if self.bytes.get(self.at) == Some(&expected) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!(
                "expected {:?} at byte {}",
                char::from(expected),
                self.at
            ))
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.blank();
        match self.bytes.get(self.at) {
            Some(b'"') => self.string().map(Json::Str),
            Some(b'{') => self.object(),
            Some(b'[') => self.array(),
            Some(b'0'..=b'9') => self.number(),
            Some(other) => Err(format!(
                "unsupported JSON value starting {:?} at byte {}",
                char::from(*other),
                self.at
            )),
            None => Err("unexpected end of input".to_owned()),
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.take(b'"')?;
        let start = self.at;
        loop {
            match self.bytes.get(self.at) {
                Some(b'"') => break,
                Some(b'\\') => return Err("an escape in a string".to_owned()),
                Some(b) if !(0x20..0x7f).contains(b) => {
                    return Err("a control or non-ASCII byte in a string".to_owned());
                }
                Some(_) => self.at += 1,
                None => return Err("unterminated string".to_owned()),
            }
        }
        let text = String::from_utf8_lossy(&self.bytes[start..self.at]).into_owned();
        self.at += 1;
        Ok(text)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.at;
        while self.bytes.get(self.at).is_some_and(u8::is_ascii_digit) {
            self.at += 1;
        }
        if self
            .bytes
            .get(self.at)
            .is_some_and(|b| matches!(b, b'.' | b'e' | b'E' | b'-' | b'+'))
        {
            return Err("a number that is not a plain decimal integer".to_owned());
        }
        let digits = &self.bytes[start..self.at];
        if digits.len() > 1 && digits[0] == b'0' {
            return Err("a number with a leading zero".to_owned());
        }
        std::str::from_utf8(digits)
            .ok()
            .and_then(|d| d.parse::<u64>().ok())
            .map(Json::Num)
            .ok_or_else(|| "an integer out of range".to_owned())
    }

    fn nested(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > 8 {
            return Err("nesting deeper than 8".to_owned());
        }
        Ok(())
    }

    fn array(&mut self) -> Result<Json, String> {
        self.take(b'[')?;
        self.nested()?;
        let mut items = Vec::new();
        self.blank();
        if self.bytes.get(self.at) == Some(&b']') {
            self.at += 1;
        } else {
            loop {
                items.push(self.value()?);
                self.blank();
                match self.bytes.get(self.at) {
                    Some(b',') => self.at += 1,
                    Some(b']') => {
                        self.at += 1;
                        break;
                    }
                    _ => return Err(format!("expected ',' or ']' at byte {}", self.at)),
                }
            }
        }
        self.depth -= 1;
        Ok(Json::Arr(items))
    }

    fn object(&mut self) -> Result<Json, String> {
        self.take(b'{')?;
        self.nested()?;
        let mut members: Vec<(String, Json)> = Vec::new();
        self.blank();
        if self.bytes.get(self.at) == Some(&b'}') {
            self.at += 1;
        } else {
            loop {
                self.blank();
                let key = self.string()?;
                if members.iter().any(|(k, _)| *k == key) {
                    return Err(format!("duplicate key {key:?}"));
                }
                self.take(b':')?;
                members.push((key, self.value()?));
                self.blank();
                match self.bytes.get(self.at) {
                    Some(b',') => self.at += 1,
                    Some(b'}') => {
                        self.at += 1;
                        break;
                    }
                    _ => return Err(format!("expected ',' or '}}' at byte {}", self.at)),
                }
            }
        }
        self.depth -= 1;
        Ok(Json::Obj(members))
    }
}

fn exact_keys(
    what: &str,
    mut members: Vec<(String, Json)>,
    keys: &[&str],
) -> Result<Vec<Json>, String> {
    if members.len() != keys.len() {
        return Err(format!("{what}: the keys must be exactly {keys:?}"));
    }
    let mut out = Vec::new();
    for key in keys {
        let at = members
            .iter()
            .position(|(k, _)| k == key)
            .ok_or_else(|| format!("{what}: the keys must be exactly {keys:?}"))?;
        out.push(members.remove(at).1);
    }
    Ok(out)
}

fn object_of(what: &str, value: Json) -> Result<Vec<(String, Json)>, String> {
    match value {
        Json::Obj(members) => Ok(members),
        _ => Err(format!("{what}: not an object")),
    }
}

fn string_of(what: &str, value: Json) -> Result<String, String> {
    match value {
        Json::Str(text) => Ok(text),
        _ => Err(format!("{what}: not a string")),
    }
}

fn lower_hex(what: &str, text: &str, len: usize) -> Result<(), String> {
    if text.len() == len
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        Ok(())
    } else {
        Err(format!("{what}: not {len} lowercase hex characters"))
    }
}

/// Strict envelope reader (3-6): at most 64 KiB of UTF-8 JSON with exactly
/// the keys `schema`, `manifest{name, version, files[{path, sha256, size}]}`,
/// `signer` and `sig`; no other and no duplicate key; lowercase hex.
pub fn parse_envelope(bytes: &[u8]) -> Result<Envelope, String> {
    if bytes.len() > ENVELOPE_MAX {
        return Err(format!("the envelope is over {ENVELOPE_MAX} bytes"));
    }
    let mut reader = Reader {
        bytes,
        at: 0,
        depth: 0,
    };
    let root = reader.value()?;
    reader.blank();
    if reader.at != bytes.len() {
        return Err("data after the envelope".to_owned());
    }
    let [schema, manifest, signer, sig]: [Json; 4] = exact_keys(
        "envelope",
        object_of("envelope", root)?,
        &["schema", "manifest", "signer", "sig"],
    )?
    .try_into()
    .map_err(|_| "envelope: shape".to_owned())?;
    if schema != Json::Num(1) {
        return Err("envelope: schema must be 1".to_owned());
    }
    let [name, version, files]: [Json; 3] = exact_keys(
        "manifest",
        object_of("manifest", manifest)?,
        &["name", "version", "files"],
    )?
    .try_into()
    .map_err(|_| "manifest: shape".to_owned())?;
    let Json::Arr(rows) = files else {
        return Err("manifest.files: not an array".to_owned());
    };
    let mut files = Vec::new();
    for row in rows {
        let [path, sha256, size]: [Json; 3] = exact_keys(
            "manifest.files[]",
            object_of("manifest.files[]", row)?,
            &["path", "sha256", "size"],
        )?
        .try_into()
        .map_err(|_| "manifest.files[]: shape".to_owned())?;
        let sha256 = string_of("manifest.files[].sha256", sha256)?;
        lower_hex("manifest.files[].sha256", &sha256, 64)?;
        let Json::Num(size) = size else {
            return Err("manifest.files[].size: not an integer".to_owned());
        };
        files.push(ManifestFile {
            path: string_of("manifest.files[].path", path)?,
            sha256,
            size,
        });
    }
    let signer = string_of("signer", signer)?;
    lower_hex("signer", &signer, 16)?;
    let sig = string_of("sig", sig)?;
    lower_hex("sig", &sig, 128)?;
    Ok(Envelope {
        manifest: Manifest {
            name: string_of("manifest.name", name)?,
            version: string_of("manifest.version", version)?,
            files,
        },
        signer,
        sig,
    })
}

fn version_ok(version: &str) -> bool {
    let parts: Vec<&str> = version.split('.').collect();
    parts.len() == 3
        && parts.iter().all(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && (*p == "0" || !p.starts_with('0'))
        })
}

fn path_chars_ok(path: &str) -> bool {
    !path.is_empty()
        && path
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'/' | b'-'))
}

impl Manifest {
    /// 3-2 character sets, 3-3 size shape and 3-4 order: `name`
    /// `[a-z0-9-]{1,64}`, `version` `MAJOR.MINOR.PATCH`, `path`
    /// `[A-Za-z0-9._/-]` and a normalized relative path, files sorted by
    /// path bytes without duplicates.
    pub fn check(&self) -> Result<(), String> {
        if self.name.is_empty()
            || self.name.len() > 64
            || !self
                .name
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_lowercase() || b == b'-')
        {
            return Err(format!(
                "manifest name {:?} is not [a-z0-9-]{{1,64}}",
                self.name
            ));
        }
        if !version_ok(&self.version) {
            return Err(format!(
                "manifest version {:?} is not MAJOR.MINOR.PATCH",
                self.version
            ));
        }
        for file in &self.files {
            if !path_chars_ok(&file.path) {
                return Err(format!(
                    "manifest path {:?} has a character outside [A-Za-z0-9._/-]",
                    file.path
                ));
            }
            crate::skill_source::check_path(&file.path)?;
        }
        for pair in self.files.windows(2) {
            match pair[0].path.as_bytes().cmp(pair[1].path.as_bytes()) {
                std::cmp::Ordering::Less => {}
                std::cmp::Ordering::Equal => {
                    return Err(format!("manifest lists {:?} twice", pair[0].path));
                }
                std::cmp::Ordering::Greater => {
                    return Err(format!(
                        "manifest files are not sorted by path ({:?} before {:?})",
                        pair[0].path, pair[1].path
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn release(&self) -> String {
        format!("{}@{}", self.name, self.version)
    }
}

/// 3-1: `af-skill-release/1\n` then the compact JSON array
/// `["<name>","<version>",[["<path>","<sha256>",<size>],…]]`, rebuilt from
/// the envelope's fields (3-7).
pub fn message(manifest: &Manifest) -> Vec<u8> {
    let mut out = MESSAGE_PREFIX.to_vec();
    out.extend_from_slice(format!("[\"{}\",\"{}\",[", manifest.name, manifest.version).as_bytes());
    for (k, file) in manifest.files.iter().enumerate() {
        if k > 0 {
            out.push(b',');
        }
        out.extend_from_slice(
            format!("[\"{}\",\"{}\",{}]", file.path, file.sha256, file.size).as_bytes(),
        );
    }
    out.extend_from_slice(b"]]");
    out
}

/// The 16 lowercase hex characters of `sha256(public key)` that name a key.
pub fn key_id(public: &[u8; 32]) -> String {
    sha256_hex(public)[..16].to_owned()
}

pub fn hex_decode(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    text.as_bytes()
        .chunks(2)
        .map(|pair| Some(digit(pair[0])? << 4 | digit(pair[1])?))
        .collect()
}

pub fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn public_key(hex: &str) -> Result<[u8; 32], String> {
    lower_hex("public key", hex, 64)?;
    let bytes = hex_decode(hex).ok_or_else(|| "public key: not hex".to_owned())?;
    let key: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "public key: not 32 bytes".to_owned())?;
    ed25519_compact::PublicKey::new(key)
        .validate()
        .map_err(|e| format!("public key refused: {e}"))?;
    Ok(key)
}

/// 3-8: the file is exactly `af-skill-key/1 ed25519 <64 lowercase hex>\n`.
pub fn parse_key_file(bytes: &[u8]) -> Result<[u8; 32], String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "the key file is not UTF-8".to_owned())?;
    let hex = text
        .strip_prefix(KEY_FILE_PREFIX)
        .and_then(|rest| rest.strip_suffix('\n'))
        .ok_or_else(|| {
            "the key file must be exactly `af-skill-key/1 ed25519 <64 lowercase hex>` and one LF"
                .to_owned()
        })?;
    public_key(hex)
}

/// 3-5: pure Ed25519 over the 3-1 message, rejecting a non-canonical `S`
/// and a small-order or non-canonical public key.
pub fn verify(public: &[u8; 32], message: &[u8], sig_hex: &str) -> Result<(), String> {
    let sig = hex_decode(sig_hex)
        .and_then(|b| <[u8; 64]>::try_from(b).ok())
        .ok_or_else(|| "signature: not 128 hex characters".to_owned())?;
    let key = ed25519_compact::PublicKey::new(*public);
    key.validate()
        .map_err(|e| format!("public key refused: {e}"))?;
    key.verify(message, &ed25519_compact::Signature::new(sig))
        .map_err(|_| "the signature does not verify".to_owned())
}

impl Envelope {
    pub fn verify_with(&self, public: &[u8; 32]) -> Result<(), String> {
        verify(public, &message(&self.manifest), &self.sig)
    }
}

/// The most files an envelope can list within [`ENVELOPE_MAX`] when every
/// path has `path_len` characters and every size `size_digits` digits (3-9).
pub fn max_files(path_len: usize, size_digits: usize) -> usize {
    (ENVELOPE_MAX - ENVELOPE_FIXED) / (FILE_FIXED + path_len + size_digits)
}

#[cfg(test)]
pub(crate) mod fixtures {
    use super::*;

    pub fn pair_of(seed: u8) -> ed25519_compact::KeyPair {
        ed25519_compact::KeyPair::from_seed(ed25519_compact::Seed::new([seed; 32]))
    }

    pub fn public_of(seed: u8) -> [u8; 32] {
        *pair_of(seed).pk
    }

    pub fn signed_by(seed: u8, manifest: &Manifest) -> Envelope {
        let pair = pair_of(seed);
        let sig = pair.sk.sign(message(manifest), None);
        Envelope {
            manifest: manifest.clone(),
            signer: key_id(&pair.pk),
            sig: hex_encode(sig.as_ref()),
        }
    }

    pub fn compact(envelope: &Envelope) -> String {
        let files: Vec<String> = envelope
            .manifest
            .files
            .iter()
            .map(|f| {
                format!(
                    "{{\"path\":\"{}\",\"sha256\":\"{}\",\"size\":{}}}",
                    f.path, f.sha256, f.size
                )
            })
            .collect();
        format!(
            "{{\"schema\":1,\"manifest\":{{\"name\":\"{}\",\"version\":\"{}\",\"files\":[{}]}},\"signer\":\"{}\",\"sig\":\"{}\"}}",
            envelope.manifest.name,
            envelope.manifest.version,
            files.join(","),
            envelope.signer,
            envelope.sig
        )
    }

    pub fn manifest_of(
        name: &str,
        version: &str,
        tree: &std::collections::BTreeMap<String, Vec<u8>>,
    ) -> Manifest {
        Manifest {
            name: name.to_owned(),
            version: version.to_owned(),
            files: tree
                .iter()
                .map(|(path, bytes)| ManifestFile {
                    path: path.clone(),
                    sha256: sha256_hex(bytes),
                    size: bytes.len() as u64,
                })
                .collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use super::fixtures::{compact, pair_of};

    fn pair() -> ed25519_compact::KeyPair {
        pair_of(1)
    }

    fn vector_manifest() -> Manifest {
        Manifest {
            name: "qa-summary".into(),
            version: "1.0.0".into(),
            files: vec![
                ManifestFile {
                    path: "SKILL.md".into(),
                    sha256: sha256_hex(b"hello\n"),
                    size: 6,
                },
                ManifestFile {
                    path: "references/a.md".into(),
                    sha256: sha256_hex(b"a\n"),
                    size: 2,
                },
            ],
        }
    }

    fn signed(manifest: &Manifest) -> Envelope {
        super::fixtures::signed_by(1, manifest)
    }

    #[test]
    fn the_cross_check_vector_matches_the_spec() {
        let manifest = vector_manifest();
        let public = pair().pk;
        assert_eq!(
            hex_encode(public.as_ref()),
            "8a88e3dd7409f195fd52db2d3cba5d72ca6709bf1d94121bf3748801b40f6f5c"
        );
        assert_eq!(key_id(&public), "34750f98bd59fcfc");
        let expected_message = format!(
            "af-skill-release/1\n[\"qa-summary\",\"1.0.0\",[[\"SKILL.md\",\"{}\",6],[\"references/a.md\",\"{}\",2]]]",
            sha256_hex(b"hello\n"),
            sha256_hex(b"a\n")
        );
        assert_eq!(message(&manifest), expected_message.as_bytes());
        assert_eq!(
            hex_encode(&message(&manifest)),
            "61662d736b696c6c2d72656c656173652f310a5b2271612d73756d6d617279222c22312e302e30222c5b5b22534b494c4c2e6d64222c2235383931623562353232643564663038366430666630623131306662643964323162623466633731363361663334643038323836613265383436663662653033222c365d2c5b227265666572656e6365732f612e6d64222c2238373432386663353232383033643331303635653762636533636630336665343735303936363331653565303762626437613066646536306334636632356337222c325d5d5d"
        );
        let envelope = signed(&manifest);
        assert_eq!(
            envelope.sig,
            "84d976a64b229ddefd2db89f155d5db73fd4701a5fcf3cf1c3954d90048eddec336921568148252badd89e9e049fd2a734899cf23ae47635e31159d25d81740c"
        );
        envelope.verify_with(&public).unwrap();
    }

    #[test]
    fn the_canonical_message_has_no_whitespace_bom_or_trailing_lf() {
        let bytes = message(&vector_manifest());
        assert!(bytes.starts_with(MESSAGE_PREFIX));
        let body = &bytes[MESSAGE_PREFIX.len()..];
        assert!(!body.contains(&b' ') && !body.contains(&b'\n') && body[0] == b'[');
        assert!(!bytes.ends_with(b"\n"));
        let empty = Manifest {
            files: Vec::new(),
            ..vector_manifest()
        };
        assert_eq!(
            message(&empty),
            b"af-skill-release/1\n[\"qa-summary\",\"1.0.0\",[]]"
        );
    }

    #[test]
    fn the_envelope_is_read_strictly() {
        let good = compact(&signed(&vector_manifest()));
        assert_eq!(
            parse_envelope(good.as_bytes()).unwrap(),
            signed(&vector_manifest())
        );
        let spaced = good.replace(",\"signer\"", " ,\n \"signer\"");
        assert!(parse_envelope(spaced.as_bytes()).is_ok());
        for (bad, why) in [
            (good.replacen("\"schema\":1", "\"schema\":2", 1), "schema"),
            (good.replacen("\"schema\":1,", "", 1), "missing key"),
            (
                good.replacen("\"schema\":1", "\"schema\":1,\"extra\":1", 1),
                "extra key",
            ),
            (
                good.replacen("\"schema\":1", "\"schema\":1,\"schema\":1", 1),
                "duplicate key",
            ),
            (good.replace("\"size\":6", "\"size\":06"), "leading zero"),
            (good.replace("\"size\":6", "\"size\":6.0"), "float"),
            (good.replace("\"size\":6", "\"size\":-6"), "sign"),
            (good.replace("\"size\":6", "\"size\":\"6\""), "string size"),
            (
                good.replace("\"name\":\"qa-summary\"", "\"name\":\"qa\\u002dsummary\""),
                "escape",
            ),
            (
                good.replace("\"SKILL.md\"", "\"SKILL.m\u{e9}\""),
                "non ascii",
            ),
            (good.to_uppercase(), "uppercase"),
            (format!("{good} x"), "trailing data"),
            (format!("\u{feff}{good}"), "bom"),
            (
                good.replace(&sha256_hex(b"a\n"), &sha256_hex(b"a\n").to_uppercase()),
                "uppercase hex",
            ),
            (
                good.replacen("\"signer\":\"", "\"signer\":\"0", 1),
                "signer length",
            ),
            (
                good.replacen("\"sig\":\"", "\"sig\":\"0", 1),
                "signature length",
            ),
            (good.replace("\"files\":[", "\"files\":{"), "files shape"),
        ] {
            assert!(
                parse_envelope(bad.as_bytes()).is_err(),
                "{why} must be refused: {bad}"
            );
        }
        assert!(parse_envelope(&vec![b' '; ENVELOPE_MAX + 1]).is_err());
    }

    #[test]
    fn the_manifest_character_sets_and_order_are_checked() {
        assert!(vector_manifest().check().is_ok());
        let with = |edit: &dyn Fn(&mut Manifest)| {
            let mut m = vector_manifest();
            edit(&mut m);
            m.check()
        };
        assert!(with(&|m| m.name = "Qa".into()).is_err());
        assert!(with(&|m| m.name = String::new()).is_err());
        assert!(with(&|m| m.name = "a".repeat(65)).is_err());
        assert!(with(&|m| m.name = "a".repeat(64)).is_ok());
        for version in [
            "1.0", "1.0.0.0", "01.0.0", "1.0.x", "1.0.", "v1.0.0", "-1.0.0",
        ] {
            assert!(with(&|m| m.version = version.into()).is_err(), "{version}");
        }
        assert!(with(&|m| m.version = "10.20.30".into()).is_ok());
        assert!(with(&|m| m.files[1].path = "references/é.md".into()).is_err());
        assert!(with(&|m| m.files[1].path = "references/a b.md".into()).is_err());
        assert!(with(&|m| m.files[1].path = "references/../a.md".into()).is_err());
        assert!(with(&|m| m.files[1].path = "/references/a.md".into()).is_err());
        assert!(with(&|m| m.files.reverse()).is_err());
        assert!(with(&|m| m.files[1].path = "SKILL.md".into()).is_err());
        assert!(with(&|m| m.files.truncate(1)).is_ok());
    }

    #[test]
    fn the_key_file_is_exactly_one_line() {
        let hex = hex_encode(pair().pk.as_ref());
        let good = format!("af-skill-key/1 ed25519 {hex}\n");
        assert_eq!(
            parse_key_file(good.as_bytes()).unwrap(),
            <[u8; 32]>::try_from(pair().pk.as_ref()).unwrap()
        );
        for bad in [
            format!("af-skill-key/1 ed25519 {hex}"),
            format!("af-skill-key/1 ed25519 {hex}\n\n"),
            format!("af-skill-key/1 ed25519 {hex}\r\n"),
            format!("af-skill-key/1 ed25519  {hex}\n"),
            format!("af-skill-key/2 ed25519 {hex}\n"),
            format!("af-skill-key/1 ed25519 {}\n", hex.to_uppercase()),
            format!("af-skill-key/1 ed25519 {}\n", &hex[..62]),
            format!("\u{feff}af-skill-key/1 ed25519 {hex}\n"),
        ] {
            assert!(parse_key_file(bad.as_bytes()).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn rfc8032_vector_one_verifies_and_a_tampered_copy_does_not() {
        let public = <[u8; 32]>::try_from(
            hex_decode("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a").unwrap(),
        )
        .unwrap();
        let sig = "e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b";
        verify(&public, b"", sig).unwrap();
        assert!(verify(&public, b"x", sig).is_err());
        let mut flipped = sig.to_owned();
        flipped.replace_range(0..1, "f");
        assert!(verify(&public, b"", &flipped).is_err());
    }

    const GROUP_ORDER_LE: [u8; 32] = [
        0xed, 0xd3, 0xf5, 0x5c, 0x1a, 0x63, 0x12, 0x58, 0xd6, 0x9c, 0xf7, 0xa2, 0xde, 0xf9, 0xde,
        0x14, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x10,
    ];

    fn add_le(left: &[u8; 32], right: &[u8; 32]) -> [u8; 32] {
        let mut out = [0u8; 32];
        let mut carry = 0u16;
        for k in 0..32 {
            let sum = u16::from(left[k]) + u16::from(right[k]) + carry;
            out[k] = (sum & 0xff) as u8;
            carry = sum >> 8;
        }
        out
    }

    #[test]
    fn a_non_canonical_s_is_refused() {
        let public = <[u8; 32]>::try_from(
            hex_decode("d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a").unwrap(),
        )
        .unwrap();
        let sig = hex_decode("e5564300c360ac729086e2cc806e828a84877f1eb8e5d974d873e065224901555fb8821590a33bacc61e39701cf9b46bd25bf5f0595bbe24655141438e7a100b").unwrap();
        let s: [u8; 32] = sig[32..].try_into().unwrap();
        let malleable = add_le(&s, &GROUP_ORDER_LE);
        let mut forged = sig[..32].to_vec();
        forged.extend_from_slice(&malleable);
        assert!(verify(&public, b"", &hex_encode(&forged)).is_err());
    }

    #[test]
    fn small_order_and_non_canonical_public_keys_are_refused() {
        let identity = {
            let mut key = [0u8; 32];
            key[0] = 1;
            key
        };
        let order_two = {
            let mut key = [0u8; 32];
            key[0] = 0xec;
            key[1..31].fill(0xff);
            key[31] = 0x7f;
            key
        };
        let non_canonical_identity = {
            let mut key = [0xffu8; 32];
            key[0] = 0xee;
            key[31] = 0x7f;
            key
        };
        let zero = [0u8; 32];
        let junk = hex_encode(&[0u8; 64]);
        let forged_identity = format!("58{}01{}", "66".repeat(31), "00".repeat(31));
        assert!(verify(&identity, b"m", &forged_identity).is_err());
        for key in [identity, order_two, non_canonical_identity, zero] {
            assert!(
                public_key(&hex_encode(&key)).is_err(),
                "{}",
                hex_encode(&key)
            );
            assert!(verify(&key, b"m", &junk).is_err());
            let file = format!("af-skill-key/1 ed25519 {}\n", hex_encode(&key));
            assert!(parse_key_file(file.as_bytes()).is_err());
        }
    }

    #[test]
    fn the_file_count_bound_follows_the_envelope_limit() {
        assert_eq!(max_files(30, 5), 498);
        let seg_chars: Vec<char> = ('a'..='z')
            .chain('A'..='Z')
            .chain('0'..='9')
            .chain(['_', '-'])
            .collect();
        let mut paths: Vec<String> = seg_chars.iter().map(char::to_string).collect();
        for a in &seg_chars {
            for b in &seg_chars {
                paths.push(format!("{a}{b}"));
            }
        }
        let mut used = ENVELOPE_FIXED;
        let mut count = 0;
        for path in &paths {
            used += FILE_FIXED + path.len() + 1;
            if used > ENVELOPE_MAX {
                break;
            }
            count += 1;
        }
        assert_eq!(count, 660);
        let short_envelope = |n: usize| {
            let mut sub: Vec<String> = paths[..n].to_vec();
            sub.sort();
            compact(&Envelope {
                manifest: Manifest {
                    name: "a".into(),
                    version: "0.0.0".into(),
                    files: sub
                        .into_iter()
                        .map(|path| ManifestFile {
                            path,
                            sha256: sha256_hex(b"x"),
                            size: 1,
                        })
                        .collect(),
                },
                signer: "0".repeat(16),
                sig: "0".repeat(128),
            })
        };
        let at_limit = short_envelope(count);
        assert!(at_limit.len() <= ENVELOPE_MAX);
        let parsed = parse_envelope(at_limit.as_bytes()).unwrap();
        assert!(parsed.manifest.check().is_ok());
        let over_limit = short_envelope(count + 1);
        assert!(over_limit.len() > ENVELOPE_MAX);
        assert!(parse_envelope(over_limit.as_bytes()).is_err());

        let files = |n: usize| -> Vec<ManifestFile> {
            (0..n)
                .map(|k| ManifestFile {
                    path: format!("references/{k:018}"),
                    sha256: sha256_hex(b"x"),
                    size: 12345,
                })
                .collect()
        };
        let envelope = |n: usize| {
            compact(&Envelope {
                manifest: Manifest {
                    files: files(n),
                    ..vector_manifest()
                },
                signer: "0".repeat(16),
                sig: "0".repeat(128),
            })
        };
        let n = max_files(28, 5);
        assert!(envelope(n - 20).len() <= ENVELOPE_MAX);
        assert!(envelope(n + 20).len() > ENVELOPE_MAX);
        assert!(parse_envelope(envelope(n + 20).as_bytes()).is_err());
    }
}
