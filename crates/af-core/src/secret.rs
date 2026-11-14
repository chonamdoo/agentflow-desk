//! `secret_shaped()` — the common secret check (design §5 "자유 문자열의
//! append 전 공통 검사", §13(d); product-gaps G-P7).
//!
//! Secrets are stopped *before* they reach the ledger and are never masked
//! afterwards: the single writer runs [`secret_field`] on every enumerated
//! free-string field right before `seal_next` and refuses the whole record
//! (no original, no masked copy). The spool hook redacts command argv with
//! the same word rules ([`redact_argv`]), so a redacted argv always passes
//! the writer's re-check.
//!
//! Word rules (G-P7 (1)): an `Authorization:` header value, `Bearer <x>`,
//! `token=`·`password=`-style assignments, `--password <x>`-style flags,
//! `-p<x>` of the MySQL client family (argv only), URL userinfo with a
//! password, `NAME=value` where `NAME` ends in `_KEY|_SECRET|_TOKEN|_PASSWORD`;
//! plus known token patterns (provider API keys, GitHub/GitLab/Slack/npm
//! tokens, AWS access key ids, Google API keys, JWTs, PEM private keys).
//! A value that is already `<redacted:…>` is clean.

use alloc::format;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use serde_json::{Map, Value};

/// The error prefix `seal_next` returns for a refused record; the rest of
/// the message is the field path only.
pub const SECRET_REFUSAL: &str = "secret_shaped: ";

/// Every free-text field of schema 1, as `(struct, field)` — the fields
/// [`secret_field`] checks (design §5 enumeration, v2.10.8 all free
/// `reason`s). A guard compares this list with the schema's String fields.
pub const FREE_STRING_FIELDS: [(&str, &str); 27] = [
    ("ApprovalUserDecision", "text"),
    ("DecisionOpened", "id"),
    ("DecisionOpened", "options"),
    ("DecisionOpened", "question"),
    ("EvidenceCommand", "argv"),
    ("EvidenceVerify", "reason"),
    ("HandoffWritten", "reason"),
    ("ProfilePolicy", "require_gates_reason"),
    ("RouteRecorded", "reason"),
    ("SchemaError", "expected"),
    ("SchemaError", "got"),
    ("SchemaError", "path"),
    ("SpecAssumption", "id"),
    ("SpecAssumption", "source"),
    ("SpecAssumption", "text"),
    ("SpecBaselined", "decision_sources"),
    ("SpecDeltaItem", "requirement_after"),
    ("SpecDeltaItem", "requirement_before"),
    ("SpecDeltaItem", "spec_id"),
    ("SpecItem", "requirement"),
    ("SpecItem", "spec_id"),
    ("StackPin", "depends_on"),
    ("StackPin", "id"),
    ("StackPin", "profile"),
    ("StackPin", "provision_root"),
    ("StackPin", "root"),
    ("Verifier", "target"),
];

/// The redaction marker prefix; a value starting with it is clean.
pub const REDACTED_PREFIX: &str = "<redacted:";

/// Flags whose next word (or `=value`) is a credential.
const SECRET_FLAGS: [&str; 10] = [
    "--password",
    "--passwd",
    "--pass",
    "--token",
    "--secret",
    "--api-key",
    "--apikey",
    "--access-token",
    "--auth-token",
    "--client-secret",
];

/// Assignment keys (case-insensitive, whole key) whose value is a credential.
const SECRET_KEYS: [&str; 12] = [
    "token",
    "password",
    "passwd",
    "pwd",
    "secret",
    "api_key",
    "apikey",
    "access_token",
    "auth_token",
    "client_secret",
    "private_token",
    "refresh_token",
];

/// Credential env names without a suffix rule (case-insensitive).
const SECRET_ENV_NAMES: [&str; 5] = [
    "pgpassword",
    "mysql_pwd",
    "rediscli_auth",
    "sshpass",
    "pgpass",
];

/// `NAME=value` suffixes (case-insensitive) of credential env names.
const SECRET_NAME_SUFFIXES: [&str; 4] = ["_key", "_secret", "_token", "_password"];

/// Commands whose attached `-p<x>` is a password (argv rule only).
const ATTACHED_PASSWORD_COMMANDS: [&str; 5] = [
    "mysql",
    "mysqldump",
    "mysqladmin",
    "mariadb",
    "mariadb-dump",
];

fn redacted(value: &str) -> bool {
    value.starts_with(REDACTED_PREFIX)
}

fn clean_value(value: &str) -> bool {
    value.is_empty() || redacted(value)
}

fn eq_ignore_case(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn token_char(c: u8) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.' | b'~' | b'+' | b'/' | b'=')
}

/// A word that looks like a credential value: `min`+ token characters.
fn credential_like(word: &str, min: usize) -> bool {
    let word = word.trim_matches(|c| matches!(c, '"' | '\'' | ',' | ';'));
    !redacted(word) && word.len() >= min && word.bytes().all(token_char)
}

fn run_len(bytes: &[u8], start: usize, ok: impl Fn(u8) -> bool) -> usize {
    bytes[start..].iter().take_while(|b| ok(**b)).count()
}

fn alnum(b: u8) -> bool {
    b.is_ascii_alphanumeric()
}

fn alnum_dash_underscore(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// A token prefix, the class of its body bytes and the minimum body length.
type Prefix = (&'static str, fn(u8) -> bool, usize);

/// Known token patterns anywhere in `text`.
fn token_pattern(text: &str) -> Option<&'static str> {
    let bytes = text.as_bytes();
    if text.contains("-----BEGIN ") && text.contains("PRIVATE KEY-----") {
        return Some("private_key");
    }
    let prefixes: [Prefix; 14] = [
        ("sk-ant-", alnum_dash_underscore, 10),
        ("sk-proj-", alnum_dash_underscore, 20),
        ("sk-", alnum, 20),
        ("ghp_", alnum, 30),
        ("gho_", alnum, 30),
        ("ghu_", alnum, 30),
        ("ghs_", alnum, 30),
        ("ghr_", alnum, 30),
        ("github_pat_", alnum_dash_underscore, 30),
        ("glpat-", alnum_dash_underscore, 20),
        ("npm_", alnum, 36),
        ("xoxb-", alnum_dash_underscore, 10),
        ("xoxp-", alnum_dash_underscore, 10),
        ("xoxa-", alnum_dash_underscore, 10),
    ];
    for (start, _) in text.char_indices() {
        // A pattern starts at a word boundary.
        if start > 0 && alnum(bytes[start - 1]) {
            continue;
        }
        let rest = &text[start..];
        for (prefix, ok, min) in prefixes {
            if rest.starts_with(prefix) && run_len(bytes, start + prefix.len(), ok) >= min {
                return Some("token_pattern");
            }
        }
        for prefix in ["AKIA", "ASIA"] {
            if rest.starts_with(prefix)
                && run_len(bytes, start + 4, |b| {
                    b.is_ascii_uppercase() || b.is_ascii_digit()
                }) >= 16
            {
                return Some("token_pattern");
            }
        }
        if rest.starts_with("AIza") && run_len(bytes, start + 4, alnum_dash_underscore) >= 35 {
            return Some("token_pattern");
        }
        if rest.starts_with("eyJ") {
            let mut at = start;
            let mut parts = 0;
            loop {
                let n = run_len(bytes, at, alnum_dash_underscore);
                if n < 10 {
                    break;
                }
                parts += 1;
                at += n;
                if parts == 3 || at >= bytes.len() || bytes[at] != b'.' {
                    break;
                }
                at += 1;
            }
            if parts == 3 {
                return Some("token_pattern");
            }
        }
    }
    None
}

/// `scheme://user:password@host` with a non-empty password.
fn url_userinfo(text: &str) -> bool {
    let mut rest = text;
    while let Some(at) = rest.find("://") {
        let after = &rest[at + 3..];
        let authority_end = after
            .find(|c: char| matches!(c, '/' | '?' | '#') || c.is_whitespace())
            .unwrap_or(after.len());
        let authority = &after[..authority_end];
        if let Some(userinfo_end) = authority.rfind('@') {
            let userinfo = &authority[..userinfo_end];
            if let Some(colon) = userinfo.find(':') {
                let password = &userinfo[colon + 1..];
                if !clean_value(password) {
                    return true;
                }
            }
        }
        rest = after;
    }
    false
}

/// The kind of a `key=value` credential assignment inside `word` (as a
/// whole word or inside a URL query), with the byte offset of its value.
fn assignment(word: &str) -> Option<(&'static str, usize)> {
    for (eq, _) in word.match_indices('=') {
        // The key starts after the last character outside `[A-Za-z0-9_-]`,
        // which may be several bytes long.
        let key_start = word[..eq]
            .char_indices()
            .rev()
            .find(|(_, c)| !(c.is_ascii_alphanumeric() || *c == '_' || *c == '-'))
            .map_or(0, |(i, c)| i + c.len_utf8());
        let key = &word[key_start..eq];
        if key.is_empty() {
            continue;
        }
        let value_end = word[eq + 1..]
            .find(['&', ' ', ';', ','])
            .map_or(word.len(), |i| eq + 1 + i);
        let value = &word[eq + 1..value_end];
        if clean_value(value) {
            continue;
        }
        if key.starts_with('-') {
            if SECRET_FLAGS.iter().any(|f| eq_ignore_case(f, key)) {
                return Some(("password", eq + 1));
            }
            continue;
        }
        let lower: String = key.to_ascii_lowercase();
        if SECRET_KEYS.iter().any(|k| *k == lower) {
            return Some((
                if lower.contains("pass") || lower == "pwd" {
                    "password"
                } else {
                    "token"
                },
                eq + 1,
            ));
        }
        if SECRET_ENV_NAMES.contains(&lower.as_str())
            || (SECRET_NAME_SUFFIXES.iter().any(|s| lower.ends_with(s)) && lower.len() > 4)
        {
            return Some(("env_secret", eq + 1));
        }
    }
    None
}

fn header_kind(word: &str) -> Option<&'static str> {
    let lower = word.to_ascii_lowercase();
    if lower.starts_with("authorization:") {
        return Some("authorization");
    }
    if eq_ignore_case(word, "bearer") || eq_ignore_case(word, "basic") {
        return Some("bearer");
    }
    None
}

/// Why one word is secret-shaped given the word before it (`prev`).
fn word_secret(prev: Option<&str>, word: &str) -> Option<&'static str> {
    if word.is_empty() || redacted(word) {
        return None;
    }
    if let Some(prev) = prev {
        if SECRET_FLAGS.iter().any(|f| eq_ignore_case(f, prev)) {
            return Some("password");
        }
        if let Some(kind) = header_kind(prev)
            && (kind == "authorization" || credential_like(word, 8))
            && !eq_ignore_case(word, "bearer")
            && !eq_ignore_case(word, "basic")
        {
            return Some(kind);
        }
    }
    // An `Authorization: <value>` header inside one word (`-H` argument).
    let lower = word.to_ascii_lowercase();
    if let Some(at) = lower.find("authorization:") {
        let value = word[at + "authorization:".len()..].trim();
        if !clean_value(value) {
            let value = value
                .strip_prefix("Bearer ")
                .or_else(|| value.strip_prefix("bearer "))
                .unwrap_or(value)
                .trim();
            if !clean_value(value) {
                return Some("authorization");
            }
        }
    }
    if let Some(at) = lower.find("bearer ") {
        let value = word[at + "bearer ".len()..].trim();
        if credential_like(value, 16) {
            return Some("bearer");
        }
    }
    if url_userinfo(word) {
        return Some("url_userinfo");
    }
    if let Some((kind, _)) = assignment(word) {
        return Some(kind);
    }
    token_pattern(word)
}

/// The first secret-shaped word of a word sequence: `(index, kind)`.
fn words_secret<'a>(words: impl Iterator<Item = &'a str>) -> Option<(usize, &'static str)> {
    let mut prev: Option<&str> = None;
    for (index, word) in words.enumerate() {
        if let Some(kind) = word_secret(prev, word) {
            return Some((index, kind));
        }
        prev = Some(word);
    }
    None
}

/// Whether a free string (spec item text, a reason, an error value) holds a
/// secret-shaped word; the kind names the rule that matched.
pub fn secret_shaped(text: &str) -> Option<&'static str> {
    if let Some(kind) = token_pattern(text) {
        return Some(kind);
    }
    if url_userinfo(text) {
        return Some("url_userinfo");
    }
    words_secret(text.split_whitespace()).map(|(_, kind)| kind)
}

fn basename(word: &str) -> &str {
    word.rsplit('/').next().unwrap_or(word)
}

const SEPARATORS: [&str; 6] = [";", "&&", "||", "|", "&", "|&"];

fn bare_word(word: &str) -> &str {
    word.trim_matches(|c| matches!(c, '\'' | '"' | '(' | ')'))
}

/// `(word index, inner index)` of every word in execution order: an element
/// holding whitespace (`bash -c 'mysql -p…'`) contributes its inner words.
fn flat(argv: &[String]) -> Vec<(usize, Option<usize>, &str)> {
    let mut out = Vec::new();
    for (i, word) in argv.iter().enumerate() {
        if word.contains(char::is_whitespace) {
            for (k, inner) in word.split_whitespace().enumerate() {
                out.push((i, Some(k), inner));
            }
        } else {
            out.push((i, None, word.as_str()));
        }
    }
    out
}

/// Indices of argv elements carrying a MySQL-family attached `-p<x>`: the
/// command is found behind wrappers and inside `sh -c` text — any word whose
/// basename is a MySQL client opens the context, a separator closes it.
fn attached_passwords(argv: &[String]) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let mut in_mysql = false;
    for (index, inner, word) in flat(argv) {
        let word = bare_word(word);
        if SEPARATORS.contains(&word) || word.ends_with(';') {
            in_mysql = false;
            continue;
        }
        if ATTACHED_PASSWORD_COMMANDS.contains(&basename(word)) {
            in_mysql = true;
            continue;
        }
        if in_mysql
            && word.len() > 2
            && word.starts_with("-p")
            && !word.starts_with("--")
            && !redacted(&word[2..])
        {
            out.push((index, inner.is_none()));
        }
    }
    out
}

/// `-u user:pass` / `--user user:pass` / `--user=user:pass`.
fn basic_auth(prev: Option<&str>, word: &str) -> bool {
    let value = match word
        .strip_prefix("--user=")
        .or_else(|| word.strip_prefix("-u"))
    {
        // attached `-u<user:pass>` / `--user=<user:pass>`
        Some(v) if !v.is_empty() => v,
        _ if matches!(prev, Some("-u" | "--user")) => word,
        _ => return false,
    };
    let value = bare_word(value);
    // A redaction marker is clean even though it holds a `:` itself.
    !redacted(value)
        && value
            .split_once(':')
            .is_some_and(|(user, pass)| !user.is_empty() && !clean_value(pass))
}

/// `docker login … -p <x>` / `-p<x>` / `--password[=]<x>` (a bare `-p` is a
/// password only in a docker login, not `docker run -p 8080`).
fn docker_login_password(argv: &[String], index: usize) -> bool {
    let is_docker = argv.first().map(|c| basename(c)) == Some("docker")
        && argv.iter().any(|w| bare_word(w) == "login");
    if !is_docker || index == 0 {
        return false;
    }
    let word = bare_word(&argv[index]);
    let prev = argv.get(index - 1).map(|w| bare_word(w));
    if matches!(prev, Some("-p" | "--password")) {
        return !clean_value(word);
    }
    word.strip_prefix("-p")
        .or_else(|| word.strip_prefix("--password="))
        .is_some_and(|v| !v.is_empty() && !clean_value(v))
}

/// The first secret-shaped argv element: `(index, kind)`.
pub fn argv_secret(argv: &[String]) -> Option<(usize, &'static str)> {
    if let Some((index, _)) = attached_passwords(argv).first() {
        return Some((*index, "password"));
    }
    let mut prev: Option<&str> = None;
    for (index, word) in argv.iter().enumerate() {
        if basic_auth(prev, word) {
            return Some((index, "basic_auth"));
        }
        if docker_login_password(argv, index) {
            return Some((index, "password"));
        }
        // An element may itself hold several words (`-H 'Authorization: …'`).
        if let Some(kind) = word_secret(prev, word) {
            return Some((index, kind));
        }
        if word.contains(char::is_whitespace) {
            let mut inner_prev: Option<&str> = None;
            for inner in word.split_whitespace() {
                if basic_auth(inner_prev, inner) {
                    return Some((index, "basic_auth"));
                }
                inner_prev = Some(inner);
            }
            if let Some((_, kind)) = words_secret(word.split_whitespace()) {
                return Some((index, kind));
            }
        }
        prev = Some(word.as_str());
    }
    None
}

fn marker(kind: &str) -> String {
    format!("{REDACTED_PREFIX}{kind}>")
}

/// G-P7 (1): structure-preserving argv redaction. Flags, `NAME=` prefixes
/// and argv[0]/sub-commands stay; only credential values become
/// `<redacted:kind>`. Returns the argv and whether anything was redacted.
pub fn redact_argv(argv: &[String]) -> (Vec<String>, bool) {
    let mut out: Vec<String> = argv.to_vec();
    let mut changed = false;
    // A partial redaction may leave a second secret in the same element, so
    // the structure-preserving passes are bounded at two per element; any
    // secret still left after them takes the whole element (never returned).
    for _ in 0..(2 * out.len() + 2) {
        let Some((index, kind)) = argv_secret(&out) else {
            return (out, changed);
        };
        changed = true;
        let word = out[index].clone();
        let attached = attached_passwords(&out)
            .iter()
            .find(|(i, _)| *i == index)
            .map(|(_, whole)| *whole);
        out[index] = match attached {
            Some(true) => format!("-p{}", marker("password")),
            Some(false) => marker("password"),
            None => match assignment(&word) {
                Some((akind, value_at))
                    if !word.contains(char::is_whitespace)
                        && word[..value_at].bytes().all(|b| b != b'?' && b != b'&')
                        && !word[..value_at].contains("://")
                        && token_pattern(&word[..value_at]).is_none()
                        && kind != "basic_auth" =>
                {
                    format!("{}{}", &word[..value_at], marker(akind))
                }
                _ => marker(kind),
            },
        };
    }
    while let Some((index, kind)) = argv_secret(&out) {
        let whole = marker(kind);
        if out[index] == whole {
            break;
        }
        out[index] = whole;
    }
    (out, changed)
}

fn field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn items<'a>(payload: &'a Value, key: &str) -> impl Iterator<Item = (usize, &'a Value)> {
    payload
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
}

/// `items[i].spec_id` is a free string (v2.10.11 §5: the SPEC author names it).
fn spec_id<'a>(out: &mut Vec<(String, &'a str)>, i: usize, item: &'a Value) {
    if let Some(text) = field(item, "spec_id") {
        out.push((format!("payload.items[{i}].spec_id"), text));
    }
}

/// `items[i].verifier.target` is a free string (v2.10.10 §5).
fn verifier_target<'a>(out: &mut Vec<(String, &'a str)>, i: usize, item: &'a Value) {
    if let Some(text) = item.get("verifier").and_then(|v| field(v, "target")) {
        out.push((format!("payload.items[{i}].verifier.target"), text));
    }
}

/// The enumerated free-string fields of design §5 for one record type, as
/// `(field path, text)`. Everything else in schema 1 is an enum, a digest,
/// a number or a controller-chosen path.
pub fn free_strings<'a>(kind: &str, payload: &'a Value) -> Vec<(String, &'a str)> {
    let mut out = Vec::new();
    match kind {
        "spec.baselined" => {
            for (i, item) in items(payload, "items") {
                if let Some(text) = field(item, "requirement") {
                    out.push((format!("payload.items[{i}].requirement"), text));
                }
                spec_id(&mut out, i, item);
                verifier_target(&mut out, i, item);
            }
            for (i, assumption) in items(payload, "assumptions") {
                for key in ["id", "text", "source"] {
                    if let Some(text) = field(assumption, key) {
                        out.push((format!("payload.assumptions[{i}].{key}"), text));
                    }
                }
            }
            if let Some(sources) = payload.get("decision_sources").and_then(Value::as_array) {
                for (i, text) in sources.iter().enumerate() {
                    if let Some(text) = text.as_str() {
                        out.push((format!("payload.decision_sources[{i}]"), text));
                    }
                }
            }
        }
        "spec.delta_confirmed" | "spec.observed" => {
            for (i, item) in items(payload, "items") {
                for key in ["requirement_before", "requirement_after"] {
                    if let Some(text) = field(item, key) {
                        out.push((format!("payload.items[{i}].{key}"), text));
                    }
                }
                spec_id(&mut out, i, item);
                verifier_target(&mut out, i, item);
            }
        }
        "plan.rejected" => {
            for (i, error) in items(payload, "errors") {
                for key in ["path", "expected", "got"] {
                    if let Some(text) = field(error, key) {
                        out.push((format!("payload.errors[{i}].{key}"), text));
                    }
                }
            }
        }
        "bundle.pinned" => {
            if let Some(text) = payload
                .get("profile")
                .and_then(|p| p.get("policy"))
                .and_then(|p| field(p, "require_gates_reason"))
            {
                out.push((
                    "payload.profile.policy.require_gates_reason".to_string(),
                    text,
                ));
            }
            // The declared strings of each stack pin (v2.10.12 §5): a team,
            // local or staged declaration names them.
            let stacks = payload.get("profile").unwrap_or(&Value::Null);
            for (i, stack) in items(stacks, "stacks") {
                for key in ["id", "profile", "root", "provision_root"] {
                    if let Some(text) = field(stack, key) {
                        out.push((format!("payload.profile.stacks[{i}].{key}"), text));
                    }
                }
                for (j, dep) in items(stack, "depends_on") {
                    if let Some(text) = dep.as_str() {
                        out.push((format!("payload.profile.stacks[{i}].depends_on[{j}]"), text));
                    }
                }
            }
        }
        // §35 5·6: the decision a worker declared and the answer to it.
        "decision.opened" => {
            for key in ["id", "question"] {
                if let Some(text) = field(payload, key) {
                    out.push((format!("payload.{key}"), text));
                }
            }
            for (i, option) in items(payload, "options") {
                if let Some(text) = option.as_str() {
                    out.push((format!("payload.options[{i}]"), text));
                }
            }
        }
        "approval.user_decision" => {
            if let Some(text) = field(payload, "text") {
                out.push(("payload.text".to_string(), text));
            }
        }
        // Proposal work-type-router §3.4: the agent's reason for its
        // composition choice (advisory, free text).
        "evidence.verify" | "handoff.written" | "route.recorded" => {
            if let Some(text) = field(payload, "reason") {
                out.push(("payload.reason".to_string(), text));
            }
        }
        _ => {}
    }
    out
}

/// The path of the first secret-shaped enumerated field of an unsealed
/// record (`None` = clean). Only the path is ever reported — never the text.
pub fn secret_field(unsealed: &Map<String, Value>) -> Option<String> {
    let kind = unsealed.get("type").and_then(Value::as_str).unwrap_or("");
    let payload = unsealed.get("payload")?;
    if kind == "managed.started" {
        for key in [
            "provider",
            "model_requested",
            "provider_path",
            "provider_version",
        ] {
            if payload
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|text| secret_shaped(text).is_some())
            {
                return Some(format!("payload.{key}"));
            }
        }
    }
    if kind == "evidence.command" {
        let argv: Vec<String> = payload
            .get("argv")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|v| v.as_str().unwrap_or("").to_string())
                    .collect()
            })
            .unwrap_or_default();
        return argv_secret(&argv).map(|(i, _)| format!("payload.argv[{i}]"));
    }
    free_strings(kind, payload)
        .into_iter()
        .find(|(_, text)| secret_shaped(text).is_some())
        .map(|(path, _)| path)
}

/// The free-text marker prefix of an export copy (G-P22, §32.x
/// `feat/1b-export`): `<redacted:free_text:sha256:<hex of the original>>`.
pub const FREE_TEXT_MARKER: &str = "<redacted:free_text:sha256:";

/// The marker of a free string that was itself secret-shaped: no digest.
pub const SECRET_MARKER: &str = "<redacted:secret_shaped>";

fn free_text_marker(text: &str) -> String {
    format!(
        "{FREE_TEXT_MARKER}{}>",
        crate::ledger::sha256_hex(text.as_bytes())
    )
}

/// `payload.items[3].verifier.target` → `/payload/items/3/verifier/target`.
fn pointer(path: &str) -> String {
    let mut out = String::from("/");
    for c in path.chars() {
        match c {
            '.' | '[' => out.push('/'),
            ']' => {}
            c => out.push(c),
        }
    }
    out
}

/// G-P22 (§32.x `feat/1b-export` `--redact-free-text`): replace every
/// registered free string of one ledger record (the [`free_strings`] paths
/// and every `evidence.command.argv` element — the [`FREE_STRING_FIELDS`]
/// registry, no second list) with a marker, in place: the digest marker of
/// the original, or [`SECRET_MARKER`] when the original is secret-shaped.
/// Keys, nesting and array lengths stay. A value that already is a
/// `<redacted:…>` marker carries no text and stays. Returns how many values
/// were replaced.
pub fn redact_free_strings(record: &mut Value) -> usize {
    let kind = record
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let Some(payload) = record.get("payload") else {
        return 0;
    };
    let mut targets: Vec<(String, String)> = Vec::new();
    if kind == "evidence.command" {
        let Some(words) = payload.get("argv").and_then(Value::as_array) else {
            return 0;
        };
        let mut argv: Vec<String> = words
            .iter()
            .map(|w| w.as_str().unwrap_or("").to_string())
            .collect();
        // Every element the argv rules flag (with its context), then the rest.
        let mut secret = alloc::vec![false; argv.len()];
        while let Some((index, _)) = argv_secret(&argv) {
            secret[index] = true;
            argv[index] = SECRET_MARKER.to_string();
        }
        for (i, word) in words.iter().enumerate() {
            let Some(text) = word.as_str() else { continue };
            if redacted(text) && !secret[i] {
                continue;
            }
            let replacement = if secret[i] || secret_shaped(text).is_some() {
                SECRET_MARKER.to_string()
            } else {
                free_text_marker(text)
            };
            targets.push((format!("/payload/argv/{i}"), replacement));
        }
    } else {
        for (path, text) in free_strings(&kind, payload) {
            if redacted(text) {
                continue;
            }
            let replacement = if secret_shaped(text).is_some() {
                SECRET_MARKER.to_string()
            } else {
                free_text_marker(text)
            };
            targets.push((pointer(&path), replacement));
        }
    }
    let mut count = 0;
    for (at, replacement) in targets {
        if let Some(slot) = record.pointer_mut(&at) {
            *slot = Value::String(replacement);
            count += 1;
        }
    }
    count
}

/// Kani bounded proofs (design §32.x feat/1a-fuzz-kani; `cargo kani -p
/// af-core`, docs/fuzzing.md). Only under `cfg(kani)`. `secret_shaped()`,
/// `redact_argv()` and the `key=value` scan over symbolic text exhaust
/// CBMC's memory here (the substring searches); the `fuzz/secret_redact`
/// target covers them.
#[cfg(kani)]
mod proofs {
    use super::*;

    /// Basic auth never matches the redaction marker `redact_argv` writes
    /// (after `-u`/`--user`, alone or attached), so its output passes the
    /// re-check (the second fuzz find). Concrete inputs: a symbolic word on
    /// top of the marker scan does not finish within the memory budget.
    #[kani::proof]
    #[kani::solver(cadical)]
    #[kani::unwind(24)]
    fn basic_auth_never_matches_a_marker() {
        const MARKER: &str = "<redacted:basic_auth>";
        for prev in [Some("-u"), Some("--user"), None] {
            assert!(!basic_auth(prev, MARKER));
        }
        assert!(!basic_auth(None, "-u<redacted:basic_auth>"));
        assert!(!basic_auth(None, "--user=<redacted:basic_auth>"));
        assert!(basic_auth(Some("-u"), "a:b"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::vec;
    use serde_json::json;

    /// Guard `redaction_covers_every_free_string_field` (§32.x
    /// `feat/1b-export`): after [`redact_free_strings`] no registered field
    /// of any record kind holds text — each is a marker, a secret-shaped one
    /// has no digest — and the writer check passes.
    #[test]
    fn redaction_covers_every_free_string_field() {
        let secret = "password=hunter2";
        let verifier = json!({"kind": "test", "target": "tt"});
        let delta = json!([{"kind": "modified", "spec_id": "S", "requirement_before": "b",
            "requirement_after": secret, "verifier": verifier}]);
        let stacks = json!([{"id": "a", "profile": "p", "root": "r", "provision_root": "q",
            "depends_on": ["z"]}]);
        let cases = [
            (
                "spec.baselined",
                json!({"items": [{"spec_id": "S", "requirement": "r", "verifier": verifier}],
                "assumptions": [{"id": "A", "text": "t", "source": "s"}], "decision_sources": ["d", secret]}),
            ),
            ("spec.delta_confirmed", json!({"items": delta})),
            ("spec.observed", json!({"items": delta})),
            (
                "plan.rejected",
                json!({"errors": [{"path": "/x", "expected": "e", "got": secret}]}),
            ),
            (
                "bundle.pinned",
                json!({"profile": {"policy": {"require_gates_reason": "w"}, "stacks": stacks}}),
            ),
            ("evidence.verify", json!({"reason": "r"})),
            ("handoff.written", json!({"reason": secret})),
            (
                "route.recorded",
                json!({"schema": 1, "choice": "bugfix@1", "considered": [], "reason": "r",
                "supersedes": null}),
            ),
            (
                "decision.opened",
                json!({"id": "D1", "question": secret, "options": ["a", "b"], "blocking": true,
                "handoff_seq": 3}),
            ),
            (
                "approval.user_decision",
                json!({"decision_id": "D1", "text": "t"}),
            ),
            (
                "evidence.command",
                json!({"argv": ["mysql", "-phunter2", "db", "<redacted:token>"]}),
            ),
        ];
        let mut structs = alloc::collections::BTreeSet::new();
        for (kind, payload) in cases {
            let mut record = json!({"type": kind, "payload": payload});
            let before = free_strings(kind, &record["payload"]).len();
            let count = redact_free_strings(&mut record);
            let after = free_strings(kind, &record["payload"]);
            assert_eq!(after.len(), before, "{kind}");
            for (path, text) in &after {
                assert!(
                    text.starts_with(FREE_TEXT_MARKER) || *text == SECRET_MARKER,
                    "{kind} {path}"
                );
                assert!(!text.contains("hunter2"));
            }
            assert!(
                secret_field(record.as_object().unwrap()).is_none(),
                "{kind}"
            );
            if kind == "evidence.command" {
                let argv = record["payload"]["argv"].as_array().unwrap();
                assert_eq!(argv[1], json!(SECRET_MARKER));
                assert_eq!(argv[3], json!("<redacted:token>"));
                assert_eq!(count, 3);
                structs.insert(("EvidenceCommand", "argv"));
            } else {
                assert_eq!(count, before, "{kind}");
            }
            for (path, _) in after {
                let leaf = path.rsplit('.').next().unwrap();
                let leaf = leaf.split('[').next().unwrap();
                for (s, f) in FREE_STRING_FIELDS {
                    if f == leaf {
                        structs.insert((s, f));
                    }
                }
            }
        }
        assert_eq!(structs.len(), FREE_STRING_FIELDS.len(), "{structs:?}");
        let marked = free_text_marker("x");
        assert_eq!(secret_shaped(&marked), None);
        assert_eq!(secret_shaped(SECRET_MARKER), None);
    }

    fn argv(words: &[&str]) -> Vec<String> {
        words.iter().map(|w| (*w).to_string()).collect()
    }

    const GH: &str = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";

    #[test]
    fn a_redacted_basic_auth_value_passes_the_writer_recheck() {
        // fuzz secret_redact (feat/1a-fuzz-kani): `<redacted:basic_auth>`
        // itself holds a `:`, so after `-u`/`--user` it read as `user:pass`
        // again and the redacted argv still failed `argv_secret` — the
        // writer would refuse the spool's own `evidence.command`.
        for words in [
            &["curl", "-u", "admin:hunter2", "https://x"][..],
            &["curl", "--user", "admin:hunter2", "https://x"],
            &["x", "-u", "\u{5}!:\u{b}"],
        ] {
            let (out, changed) = redact_argv(&argv(words));
            assert!(changed, "{words:?}");
            assert_eq!(argv_secret(&out), None, "{words:?} → {out:?}");
            assert!(!out.iter().any(|w| w.contains("hunter2")), "{out:?}");
        }
        assert_eq!(
            redact_argv(&argv(&["curl", "-u", "admin:hunter2"])).0,
            argv(&["curl", "-u", "<redacted:basic_auth>"])
        );
        assert_eq!(
            argv_secret(&argv(&["curl", "-u", "<redacted:basic_auth>"])),
            None
        );
        assert_eq!(
            argv_secret(&argv(&["curl", "-u", "admin:hunter2"])),
            Some((2, "basic_auth"))
        );
    }

    #[test]
    fn a_non_ascii_character_before_an_equals_sign_is_not_a_panic() {
        // fuzz secret_redact (feat/1a-fuzz-kani): the key scan stepped one
        // byte past a multi-byte character, so `Ј=` (and any `키=값` free
        // string) panicked instead of being judged.
        for text in ["Ј=", "Ј=x", "a설정=값", "모드=빠름 확인", "ключ=значение"]
        {
            assert_eq!(secret_shaped(text), None, "{text}");
            assert_eq!(argv_secret(&argv(&[text])), None, "{text}");
        }
        assert_eq!(secret_shaped("é_TOKEN=abc"), Some("env_secret"));
        assert_eq!(secret_shaped("ü?token=abc"), Some("token"));
        let (out, changed) = redact_argv(&argv(&["Ј=", "é_TOKEN=abc"]));
        assert!(changed);
        assert_eq!(out, argv(&["Ј=", "é_TOKEN=<redacted:env_secret>"]));
    }

    #[test]
    fn credential_shaped_words_are_detected() {
        for text in [
            "curl -H 'Authorization: Bearer abcdefghijklmnop1234'",
            "Authorization: Basic dXNlcjpwYXNz",
            "Bearer abcdefghijklmnopqrstuvwxyz012345",
            "https://api.example.com/v1?token=abc123",
            "password=hunter2",
            "--password hunter2",
            "--token=abc",
            "git clone https://user:s3cr3t@example.com/r.git",
            "OPENAI_API_KEY=sk-live",
            "export GITHUB_TOKEN=x1",
            "AWS_SECRET=x",
            "DB_PASSWORD=pw",
            GH,
            "key sk-ant-api03-abcdefghijklmnopqrstuvwxyz",
            "AKIAIOSFODNN7EXAMPLE",
            "-----BEGIN RSA PRIVATE KEY-----",
            "eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U",
            "glpat-abcdefghijklmnopqrstu",
            "xoxb-1234567890-abcdef",
        ] {
            assert!(secret_shaped(text).is_some(), "{text:?}");
        }
    }

    #[test]
    fn ordinary_prose_and_commands_are_clean() {
        for text in [
            "adds a --verbose flag to the CLI",
            "use a Bearer token from the environment",
            "the password field must be masked",
            "token= is rejected",
            "set API_KEY= in .env.example",
            "https://user@example.com/repo.git",
            "https://example.com/a?page=2",
            "pytest -q tests/test_login.py::test_password_reset",
            "mkdir -p build && ssh -p2222 host",
            "Authorization: <redacted:authorization>",
            "token=<redacted:token>",
            "sk-short",
            "the risk-assessment flow",
        ] {
            assert_eq!(secret_shaped(text), None, "{text:?}");
        }
    }

    #[test]
    fn redaction_keeps_structure_and_passes_the_writer_check() {
        let cases: Vec<(Vec<String>, Vec<&str>)> = vec![
            (
                argv(&[
                    "curl",
                    "-H",
                    "Authorization: Bearer abcdefghijklmnop1234",
                    "https://x",
                ]),
                vec!["curl", "-H", "<redacted:authorization>", "https://x"],
            ),
            (
                argv(&["mysql", "-uroot", "-phunter2", "db"]),
                vec!["mysql", "-uroot", "-p<redacted:password>", "db"],
            ),
            (
                argv(&["deploy", "--password", "hunter2", "--token=abc"]),
                vec![
                    "deploy",
                    "--password",
                    "<redacted:password>",
                    "--token=<redacted:password>",
                ],
            ),
            (
                argv(&["env", "GITHUB_TOKEN=x1", "gh", "pr", "list"]),
                vec![
                    "env",
                    "GITHUB_TOKEN=<redacted:env_secret>",
                    "gh",
                    "pr",
                    "list",
                ],
            ),
            (
                argv(&["git", "clone", "https://u:pw@example.com/r.git"]),
                vec!["git", "clone", "<redacted:url_userinfo>"],
            ),
            (
                argv(&["curl", "https://api.x/v1?token=abc123"]),
                vec!["curl", "<redacted:token>"],
            ),
            (
                argv(&["echo", GH]),
                vec!["echo", "<redacted:token_pattern>"],
            ),
            (argv(&["pytest", "-q"]), vec!["pytest", "-q"]),
            (
                argv(&["ssh", "-p2222", "host"]),
                vec!["ssh", "-p2222", "host"],
            ),
        ];
        for (input, expected) in cases {
            let (out, changed) = redact_argv(&input);
            assert_eq!(out, argv(&expected), "{input:?}");
            assert_eq!(changed, out != input);
            assert_eq!(argv_secret(&out), None, "{out:?}");
            for word in &out {
                assert!(!word.contains("hunter2") && !word.contains(GH));
            }
        }
    }

    fn record(kind: &str, payload: Value) -> Map<String, Value> {
        json!({"type": kind, "payload": payload})
            .as_object()
            .unwrap()
            .clone()
    }

    #[test]
    fn every_enumerated_field_is_checked_and_only_its_path_is_reported() {
        let verifier = json!({"kind": "test", "target": "t"});
        let secret = "password=hunter2";
        let cases = [
            (
                record(
                    "spec.baselined",
                    json!({"items": [
                    {"spec_id": "S1", "requirement": "ok", "verifier": verifier},
                    {"spec_id": "S2", "requirement": secret, "verifier": verifier}]}),
                ),
                "payload.items[1].requirement",
            ),
            (
                record(
                    "spec.delta_confirmed",
                    json!({"items": [
                    {"kind": "modified", "spec_id": "S1", "requirement_before": "ok",
                     "requirement_after": secret, "verifier": verifier}]}),
                ),
                "payload.items[0].requirement_after",
            ),
            (
                record(
                    "spec.observed",
                    json!({"items": [
                    {"kind": "deleted", "spec_id": "S1", "requirement_before": secret,
                     "verifier": verifier}]}),
                ),
                "payload.items[0].requirement_before",
            ),
            (
                record(
                    "spec.baselined",
                    json!({"items": [
                    {"spec_id": "S1", "requirement": "ok",
                     "verifier": {"kind": "test", "target": secret}}]}),
                ),
                "payload.items[0].verifier.target",
            ),
            (
                record(
                    "plan.rejected",
                    json!({"reason": "schema_invalid", "errors": [
                    {"path": "/tasks/0", "expected": "string", "got": secret}]}),
                ),
                "payload.errors[0].got",
            ),
            (
                record(
                    "evidence.command",
                    json!({"argv": ["deploy", "--password", "hunter2"]}),
                ),
                "payload.argv[2]",
            ),
            (
                record("evidence.verify", json!({"reason": secret})),
                "payload.reason",
            ),
            (
                record("handoff.written", json!({"reason": secret})),
                "payload.reason",
            ),
        ];
        for (unsealed, path) in cases {
            assert_eq!(secret_field(&unsealed).as_deref(), Some(path));
        }
        assert_eq!(
            secret_field(&record("run.blocked", json!({"reason": "io"}))),
            None
        );
        assert_eq!(
            secret_field(&record(
                "evidence.command",
                json!({"argv": ["deploy", "--password", "<redacted:password>"]})
            )),
            None
        );
    }
}
