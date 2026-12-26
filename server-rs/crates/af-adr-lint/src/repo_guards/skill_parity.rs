use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use syn::{Expr, Item, Lit, Member};

use crate::Violation;
use crate::repo_guards::{RepoGuardRule, RepoGuardRules};

const LOCK_REL: &str = "skills/skills.lock.json";
const PUBLISH_REL: &str = "server-rs/crates/af-skills-mcp/publish.config.json";
const AUTO_RESOLVE_REL: &str = "server-rs/crates/af-skill-bundle/src/auto_resolve.rs";

pub fn check_skill_catalog_parity(
    repo_root: &Path,
    rules: &RepoGuardRules,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    if !rules.is_enabled(RepoGuardRule::SkillCatalogParity) {
        return Ok(());
    }

    let lock_path = repo_root.join(LOCK_REL);
    let publish_path = repo_root.join(PUBLISH_REL);
    let auto_resolve_path = repo_root.join(AUTO_RESOLVE_REL);

    let present = [
        (LOCK_REL, lock_path.exists()),
        (PUBLISH_REL, publish_path.exists()),
        (AUTO_RESOLVE_REL, auto_resolve_path.exists()),
    ];
    if present.iter().all(|(_, exists)| !exists) {
        return Ok(());
    }
    let mut missing_file = false;
    for (rel, exists) in present {
        if !exists {
            push_violation(
                violations,
                rel,
                1,
                format!("skill catalog parity source missing: {rel}"),
            );
            missing_file = true;
        }
    }
    if missing_file {
        return Ok(());
    }

    let lock_raw =
        fs::read_to_string(&lock_path).map_err(|e| format!("failed to read {LOCK_REL}: {e}"))?;
    let publish_raw = fs::read_to_string(&publish_path)
        .map_err(|e| format!("failed to read {PUBLISH_REL}: {e}"))?;
    let auto_resolve_raw = fs::read_to_string(&auto_resolve_path)
        .map_err(|e| format!("failed to read {AUTO_RESOLVE_REL}: {e}"))?;

    let lock_skills = match parse_lock_skills(&lock_raw) {
        Ok(map) => map,
        Err(err) => {
            push_violation(violations, LOCK_REL, 1, err);
            return Ok(());
        }
    };

    let publish_skills = match parse_publish_skills(&publish_raw) {
        Ok(map) => map,
        Err(err) => {
            push_violation(violations, PUBLISH_REL, 1, err);
            return Ok(());
        }
    };

    let affinity_ids = match parse_affinity_ids(&auto_resolve_raw) {
        Ok(set) => set,
        Err(err) => {
            push_violation(violations, AUTO_RESOLVE_REL, 1, err);
            return Ok(());
        }
    };

    let lock_ids: BTreeSet<String> = lock_skills.keys().cloned().collect();
    let publish_ids: BTreeSet<String> = publish_skills.keys().cloned().collect();

    for missing in lock_ids.difference(&publish_ids) {
        let ver = lock_skills
            .get(missing)
            .map(String::as_str)
            .unwrap_or("unknown");
        push_violation(
            violations,
            PUBLISH_REL,
            1,
            format!("missing skill '{missing}@{ver}' from {PUBLISH_REL} (present in {LOCK_REL})"),
        );
    }
    for extra in publish_ids.difference(&lock_ids) {
        push_violation(
            violations,
            PUBLISH_REL,
            1,
            format!("extra skill '{extra}' in {PUBLISH_REL} not found in {LOCK_REL}"),
        );
    }
    for (id, pub_ver) in &publish_skills {
        if let Some(lock_ver) = lock_skills.get(id)
            && pub_ver != lock_ver
        {
            push_violation(
                violations,
                PUBLISH_REL,
                1,
                format!(
                    "skill '{id}' version '{pub_ver}' in {PUBLISH_REL} does not match latest non-revoked '{lock_ver}' in {LOCK_REL}"
                ),
            );
        }
    }

    for missing in lock_ids.difference(&affinity_ids) {
        push_violation(
            violations,
            AUTO_RESOLVE_REL,
            1,
            format!(
                "missing skill '{missing}' from AFFINITIES in {AUTO_RESOLVE_REL} (present in {LOCK_REL})"
            ),
        );
    }
    for extra in affinity_ids.difference(&lock_ids) {
        push_violation(
            violations,
            AUTO_RESOLVE_REL,
            1,
            format!("extra skill '{extra}' in AFFINITIES not found in {LOCK_REL}"),
        );
    }

    for missing in publish_ids.difference(&affinity_ids) {
        if !lock_ids.contains(missing) {
            push_violation(
                violations,
                AUTO_RESOLVE_REL,
                1,
                format!("missing skill '{missing}' from AFFINITIES (present in {PUBLISH_REL})"),
            );
        }
    }
    for extra in affinity_ids.difference(&publish_ids) {
        if lock_ids.contains(extra) {
            push_violation(
                violations,
                PUBLISH_REL,
                1,
                format!(
                    "skill '{extra}' is in AFFINITIES and {LOCK_REL} but missing from {PUBLISH_REL}"
                ),
            );
        }
    }

    Ok(())
}

fn push_violation(violations: &mut Vec<Violation>, path: &str, line: usize, message: String) {
    violations.push(Violation {
        path: path.to_string(),
        line,
        rule: RepoGuardRule::SkillCatalogParity.as_str(),
        message,
    });
}

fn parse_lock_skills(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let root = parse_json(raw)?;
    let obj = expect_object(&root, LOCK_REL)?;
    let skills_val =
        obj_get(obj, "skills").ok_or_else(|| format!("{LOCK_REL}: missing 'skills' array"))?;
    let skills_arr = expect_array(skills_val, "skills")?;
    let mut out = BTreeMap::new();
    for (idx, item) in skills_arr.iter().enumerate() {
        let skill_obj = expect_object(item, &format!("skills[{idx}]"))?;
        let id = obj_get_str(skill_obj, "id")
            .ok_or_else(|| format!("{LOCK_REL}: skills[{idx}] missing string 'id'"))?;
        if id.trim().is_empty() {
            return Err(format!("{LOCK_REL}: skills[{idx}] has empty 'id'"));
        }
        if out.contains_key(id) {
            return Err(format!("{LOCK_REL}: duplicate skill id '{id}'"));
        }
        let releases_val = obj_get(skill_obj, "releases")
            .ok_or_else(|| format!("{LOCK_REL}: skill '{id}' missing 'releases'"))?;
        let releases = expect_array(releases_val, &format!("skills[{idx}].releases"))?;
        if releases.is_empty() {
            return Err(format!("{LOCK_REL}: skill '{id}' has empty 'releases'"));
        }
        let mut latest_active: Option<String> = None;
        for (r_idx, rel_val) in releases.iter().enumerate() {
            let rel_obj = expect_object(rel_val, &format!("skills[{idx}].releases[{r_idx}]"))?;
            let version = obj_get_str(rel_obj, "version").ok_or_else(|| {
                format!("{LOCK_REL}: skill '{id}' release[{r_idx}] missing string 'version'")
            })?;
            if version.trim().is_empty() {
                return Err(format!(
                    "{LOCK_REL}: skill '{id}' release[{r_idx}] has empty 'version'"
                ));
            }
            let revoked = match obj_get(rel_obj, "revoked") {
                Some(JsonVal::Bool(b)) => *b,
                Some(_) => {
                    return Err(format!(
                        "{LOCK_REL}: skill '{id}' release[{r_idx}] 'revoked' must be boolean"
                    ));
                }
                None => false,
            };
            if !revoked {
                latest_active = Some(version.to_string());
            }
        }
        if let Some(latest) = latest_active {
            out.insert(id.to_string(), latest);
        }
    }
    Ok(out)
}

fn parse_publish_skills(raw: &str) -> Result<BTreeMap<String, String>, String> {
    let root = parse_json(raw)?;
    let obj = expect_object(&root, PUBLISH_REL)?;
    if obj.iter().any(|(k, _)| k != "releases") {
        return Err(format!("{PUBLISH_REL}: unexpected top-level field"));
    }
    let releases_val = obj_get(obj, "releases")
        .ok_or_else(|| format!("{PUBLISH_REL}: missing 'releases' array"))?;
    let releases = expect_array(releases_val, "releases")?;
    let mut out = BTreeMap::new();
    for (idx, item) in releases.iter().enumerate() {
        let JsonVal::Str(spec) = item else {
            return Err(format!("{PUBLISH_REL}: releases[{idx}] must be string"));
        };
        let Some((id, version)) = spec.split_once('@') else {
            return Err(format!("{PUBLISH_REL}: invalid release spec '{spec}'"));
        };
        let id = id.trim();
        let version = version.trim();
        if id.is_empty() || version.is_empty() {
            return Err(format!("{PUBLISH_REL}: invalid release spec '{spec}'"));
        }
        if out.insert(id.to_string(), version.to_string()).is_some() {
            return Err(format!("{PUBLISH_REL}: duplicate skill id '{id}'"));
        }
    }
    Ok(out)
}

fn parse_affinity_ids(raw: &str) -> Result<BTreeSet<String>, String> {
    let file = syn::parse_file(raw)
        .map_err(|e| format!("{AUTO_RESOLVE_REL}: failed to parse Rust source: {e}"))?;

    let mut mandatory_id: Option<String> = None;
    let mut affinities_expr: Option<&Expr> = None;

    for item in &file.items {
        if let Item::Const(item_const) = item {
            if item_const.ident == "MANDATORY_CODING_PRINCIPLES_SKILL_ID"
                && let Some(lit) = extract_str_lit(&item_const.expr)
            {
                mandatory_id = Some(lit);
            } else if item_const.ident == "AFFINITIES" {
                affinities_expr = Some(&item_const.expr);
            }
        }
    }

    let affinities_expr =
        affinities_expr.ok_or_else(|| format!("{AUTO_RESOLVE_REL}: missing const AFFINITIES"))?;
    let array_expr = unwrap_slice_array(affinities_expr)
        .ok_or_else(|| format!("{AUTO_RESOLVE_REL}: AFFINITIES must be a slice array literal"))?;

    let mut ids = BTreeSet::new();
    for (idx, elem) in array_expr.elems.iter().enumerate() {
        let inner = unwrap_group(elem);
        let Expr::Struct(st) = inner else {
            return Err(format!(
                "{AUTO_RESOLVE_REL}: AFFINITIES[{idx}] must be a SkillAffinity struct literal"
            ));
        };
        let id_field = st
            .fields
            .iter()
            .find(|f| matches!(&f.member, Member::Named(ident) if ident == "id"))
            .ok_or_else(|| format!("{AUTO_RESOLVE_REL}: AFFINITIES[{idx}] missing 'id' field"))?;
        let id_expr = unwrap_group(&id_field.expr);
        let id = if let Some(lit) = extract_str_lit(id_expr) {
            lit
        } else if let Expr::Path(p) = id_expr
            && p.path.is_ident("MANDATORY_CODING_PRINCIPLES_SKILL_ID")
        {
            mandatory_id.clone().ok_or_else(|| {
                format!("{AUTO_RESOLVE_REL}: missing const MANDATORY_CODING_PRINCIPLES_SKILL_ID")
            })?
        } else {
            return Err(format!(
                "{AUTO_RESOLVE_REL}: AFFINITIES[{idx}] unsupported 'id' expression"
            ));
        };
        if id.trim().is_empty() {
            return Err(format!("{AUTO_RESOLVE_REL}: AFFINITIES[{idx}] empty id"));
        }
        if !ids.insert(id.clone()) {
            return Err(format!(
                "{AUTO_RESOLVE_REL}: duplicate AFFINITIES id '{id}'"
            ));
        }
    }

    Ok(ids)
}

fn unwrap_group(mut expr: &Expr) -> &Expr {
    while let Expr::Group(g) = expr {
        expr = &g.expr;
    }
    expr
}

fn unwrap_slice_array(expr: &Expr) -> Option<&syn::ExprArray> {
    let expr = unwrap_group(expr);
    let inner = match expr {
        Expr::Reference(r) => unwrap_group(&r.expr),
        other => other,
    };
    match inner {
        Expr::Array(arr) => Some(arr),
        _ => None,
    }
}

fn extract_str_lit(expr: &Expr) -> Option<String> {
    match unwrap_group(expr) {
        Expr::Lit(expr_lit) => match &expr_lit.lit {
            Lit::Str(s) => Some(s.value()),
            _ => None,
        },
        _ => None,
    }
}

enum JsonVal {
    Null,
    Bool(bool),
    Number,
    Str(String),
    Array(Vec<JsonVal>),
    Object(Vec<(String, JsonVal)>),
}

fn parse_json(raw: &str) -> Result<JsonVal, String> {
    let mut parser = JsonParser {
        bytes: raw.as_bytes(),
        pos: 0,
    };
    let val = parser.parse_value()?;
    parser.skip_ws();
    if parser.pos != parser.bytes.len() {
        return Err(format!("trailing JSON bytes at offset {}", parser.pos));
    }
    Ok(val)
}

fn expect_object<'a>(val: &'a JsonVal, what: &str) -> Result<&'a [(String, JsonVal)], String> {
    match val {
        JsonVal::Object(entries) => Ok(entries),
        _ => Err(format!("{what}: expected JSON object")),
    }
}

fn expect_array<'a>(val: &'a JsonVal, what: &str) -> Result<&'a [JsonVal], String> {
    match val {
        JsonVal::Array(items) => Ok(items),
        _ => Err(format!("{what}: expected JSON array")),
    }
}

fn obj_get<'a>(entries: &'a [(String, JsonVal)], key: &str) -> Option<&'a JsonVal> {
    entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

fn obj_get_str<'a>(entries: &'a [(String, JsonVal)], key: &str) -> Option<&'a str> {
    match obj_get(entries, key) {
        Some(JsonVal::Str(s)) => Some(s.as_str()),
        _ => None,
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl JsonParser<'_> {
    fn skip_ws(&mut self) {
        while self
            .bytes
            .get(self.pos)
            .is_some_and(|b| matches!(b, b' ' | b'\n' | b'\r' | b'\t'))
        {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, expected: u8) -> Result<(), String> {
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&expected) {
            self.pos += 1;
            Ok(())
        } else {
            Err(format!(
                "expected '{}' at byte {}",
                expected as char, self.pos
            ))
        }
    }

    fn parse_value(&mut self) -> Result<JsonVal, String> {
        self.skip_ws();
        match self.bytes.get(self.pos) {
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') => self.parse_string().map(JsonVal::Str),
            Some(b't') => self.expect_literal(b"true").map(|()| JsonVal::Bool(true)),
            Some(b'f') => self.expect_literal(b"false").map(|()| JsonVal::Bool(false)),
            Some(b'n') => self.expect_literal(b"null").map(|()| JsonVal::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            _ => Err(format!("invalid JSON value at byte {}", self.pos)),
        }
    }

    fn expect_literal(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + lit.len()) == Some(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("invalid JSON literal at byte {}", self.pos))
        }
    }

    fn parse_object(&mut self) -> Result<JsonVal, String> {
        self.expect_byte(b'{')?;
        let mut entries = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(JsonVal::Object(entries));
        }
        loop {
            self.skip_ws();
            let key = self.parse_string()?;
            self.expect_byte(b':')?;
            let val = self.parse_value()?;
            entries.push((key, val));
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonVal::Object(entries));
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.pos)),
            }
        }
    }

    fn parse_array(&mut self) -> Result<JsonVal, String> {
        self.expect_byte(b'[')?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(JsonVal::Array(items));
        }
        loop {
            let val = self.parse_value()?;
            items.push(val);
            self.skip_ws();
            match self.bytes.get(self.pos) {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonVal::Array(items));
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.pos)),
            }
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err(format!("expected string at byte {}", self.pos));
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            match self.bytes.get(self.pos) {
                Some(b'"') => {
                    self.pos += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.pos += 1;
                    match self.bytes.get(self.pos) {
                        Some(b'"') => {
                            out.push('"');
                            self.pos += 1;
                        }
                        Some(b'\\') => {
                            out.push('\\');
                            self.pos += 1;
                        }
                        Some(b'/') => {
                            out.push('/');
                            self.pos += 1;
                        }
                        Some(b'b') => {
                            out.push('\x08');
                            self.pos += 1;
                        }
                        Some(b'f') => {
                            out.push('\x0c');
                            self.pos += 1;
                        }
                        Some(b'n') => {
                            out.push('\n');
                            self.pos += 1;
                        }
                        Some(b'r') => {
                            out.push('\r');
                            self.pos += 1;
                        }
                        Some(b't') => {
                            out.push('\t');
                            self.pos += 1;
                        }
                        Some(b'u') => {
                            self.pos += 1;
                            let code = self.parse_hex4()?;
                            if let Some(ch) = char::from_u32(u32::from(code)) {
                                out.push(ch);
                            } else if (0xD800..=0xDBFF).contains(&code)
                                && self.bytes.get(self.pos..self.pos + 2) == Some(b"\\u")
                            {
                                self.pos += 2;
                                let low = self.parse_hex4()?;
                                if !(0xDC00..=0xDFFF).contains(&low) {
                                    return Err("invalid UTF-16 surrogate pair".to_string());
                                }
                                let cp = 0x10000
                                    + (((u32::from(code) - 0xD800) << 10)
                                        | (u32::from(low) - 0xDC00));
                                let ch = char::from_u32(cp)
                                    .ok_or_else(|| "invalid unicode scalar".to_string())?;
                                out.push(ch);
                            } else {
                                return Err("invalid unicode escape".to_string());
                            }
                        }
                        _ => return Err(format!("invalid escape at byte {}", self.pos)),
                    }
                }
                Some(b) if *b < 0x20 => {
                    return Err(format!("control byte in string at {}", self.pos));
                }
                Some(_) => {
                    let rest = std::str::from_utf8(&self.bytes[self.pos..])
                        .map_err(|_| "invalid UTF-8 in JSON string".to_string())?;
                    let ch = rest
                        .chars()
                        .next()
                        .ok_or_else(|| "unterminated string".to_string())?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
                None => return Err("unterminated JSON string".to_string()),
            }
        }
    }

    fn parse_hex4(&mut self) -> Result<u16, String> {
        let slice = self
            .bytes
            .get(self.pos..self.pos + 4)
            .ok_or_else(|| "truncated unicode escape".to_string())?;
        let s = std::str::from_utf8(slice).map_err(|_| "invalid unicode escape".to_string())?;
        self.pos += 4;
        u16::from_str_radix(s, 16).map_err(|_| "invalid hex escape".to_string())
    }

    fn parse_number(&mut self) -> Result<JsonVal, String> {
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let start = self.pos;
        while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
            self.pos += 1;
        }
        if self.pos == start {
            return Err(format!("invalid JSON number at byte {start}"));
        }
        if self.bytes.get(self.pos) == Some(&b'.') {
            self.pos += 1;
            let frac_start = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == frac_start {
                return Err(format!("invalid JSON fraction at byte {frac_start}"));
            }
        }
        if self
            .bytes
            .get(self.pos)
            .is_some_and(|b| matches!(b, b'e' | b'E'))
        {
            self.pos += 1;
            if self
                .bytes
                .get(self.pos)
                .is_some_and(|b| matches!(b, b'+' | b'-'))
            {
                self.pos += 1;
            }
            let exp_start = self.pos;
            while self.bytes.get(self.pos).is_some_and(u8::is_ascii_digit) {
                self.pos += 1;
            }
            if self.pos == exp_start {
                return Err(format!("invalid JSON exponent at byte {exp_start}"));
            }
        }
        Ok(JsonVal::Number)
    }
}
