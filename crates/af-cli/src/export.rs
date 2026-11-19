//! `af export --run <id> --out <file> [--redact-free-text] [--support]` and
//! `af replay --export <file>` (design §16.1, §32.x `feat/1b-export`;
//! product-gaps G-P18 support manifest, G-P22 free-text redaction).
//!
//! An export is one uncompressed POSIX ustar file: `manifest.json` first,
//! then every other member in path byte order, with fixed headers (mode
//! 0644, uid/gid 0, mtime 0) — the same run state gives the same bytes.
//! Nothing is written to the run, the runtime root or the leader: the run
//! lock is not taken (its name repair would be a write); a snapshot is the
//! ledger read before and after the run files, equal. Nothing is followed:
//! every open is `O_NOFOLLOW` below the git common dir, and a replaced run
//! path is refused (`runtime_replaced`, G44). Every exported ledger record
//! and every exported run-directory member file passes a secret check built on
//! `secret_shaped()` (§13(d)); the two paths differ (`copy_ledger` and
//! `file_secret`, see the latter's doc for what its check does not cover).

use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use af_core::ReadError;
use af_core::ledger::{canonical, sha256_hex};
use af_core::secret::{
    HEADER_VALUE_MIN_LEN, credential_like, redact_free_strings, secret_field, secret_shaped,
    token_char,
};
use serde_json::{Map, Value, json};

use crate::store::{Found, RunDir};
use crate::{Outcome, VERSION, line};

/// The run-directory subdirectories an export reads (§32.x file set).
const SUBDIRS: [&str; 6] = ["bundle", "handoff", "plan", "render", "review", "verify"];
/// The subdirectories whose files are run free text (`--redact-free-text`
/// exports their digest only).
const FREE_TEXT_SUBDIRS: [&str; 5] = ["handoff", "plan", "render", "review", "verify"];
const MAX_DEPTH: usize = 3;
const MEMBER_MAX: u64 = 16 << 20;
const TOTAL_MAX: u64 = 128 << 20;
const LEDGER_MAX: usize = 64 << 20;
const ARCHIVE_READ_MAX: u64 = 256 << 20;
const ARCHIVE_MEMBERS_MAX: usize = 100_000;
const SNAPSHOT_TRIES: usize = 3;
const IDENTITY_MARKER: &str = "<redacted:identity>";
const FORMAT: &str = "af-export";
const MANIFEST: &str = "manifest.json";
const LEDGER: &str = "ledger.jsonl";
const REPLAY: &str = "replay.json";
const BLOCK: usize = 512;
const RECORD: usize = 10_240;

pub(crate) struct ExportOpts {
    run: String,
    out: String,
    redact: bool,
    support: bool,
}

/// `export` options: `--run <uuidv7>` and `--out <file>` (both required),
/// `--redact-free-text`, `--support`; any order, each at most once.
pub(crate) fn parse(rest: &[&str]) -> Option<ExportOpts> {
    let (mut run, mut out, mut redact, mut support) = (None, None, false, false);
    let mut i = 0;
    while i < rest.len() {
        match rest[i] {
            "--run" if run.is_none() => {
                let id = rest.get(i + 1)?;
                if !crate::is_uuidv7(id) {
                    return None;
                }
                run = Some((*id).to_owned());
                i += 2;
            }
            "--out" if out.is_none() => {
                let path = rest.get(i + 1)?;
                if path.is_empty() {
                    return None;
                }
                out = Some((*path).to_owned());
                i += 2;
            }
            "--redact-free-text" if !redact => {
                redact = true;
                i += 1;
            }
            "--support" if !support => {
                support = true;
                i += 1;
            }
            _ => return None,
        }
    }
    Some(ExportOpts {
        run: run?,
        out: out?,
        redact,
        support,
    })
}

// --- the ledger copy --------------------------------------------------------------------

struct LedgerCopy {
    bytes: Vec<u8>,
    free_text: usize,
    identity: usize,
    dropped: Vec<usize>,
}

/// `actor.user.login` and `run.created.git_identity_observed` (§12 D-H17,
/// identity redaction always on).
fn redact_identity(record: &mut Value) -> usize {
    let created = record.get("type").and_then(Value::as_str) == Some("run.created");
    let mut count = 0;
    let mut mark = |slot: Option<&mut Value>| {
        if let Some(slot) = slot
            && slot.as_str().is_some_and(|s| s != IDENTITY_MARKER)
        {
            *slot = Value::String(IDENTITY_MARKER.to_owned());
            count += 1;
        }
    };
    mark(record.pointer_mut("/actor/user/login"));
    if created {
        mark(record.pointer_mut("/payload/git_identity_observed"));
    }
    count
}

/// The path of the first secret-shaped string of `value` (keys included).
fn secret_string(value: &Value, at: &str) -> Option<String> {
    let join = |key: &str| {
        if at.is_empty() {
            key.to_owned()
        } else {
            format!("{at}.{key}")
        }
    };
    match value {
        Value::String(text) => secret_shaped(text).map(|_| at.to_owned()),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(i, item)| secret_string(item, &format!("{at}[{i}]"))),
        Value::Object(map) => map.iter().find_map(|(key, item)| {
            if secret_shaped(key).is_some() {
                Some(join("<key>"))
            } else {
                secret_string(item, &join(key))
            }
        }),
        _ => None,
    }
}

/// The writer check (enumerated free strings, argv rules) and then every
/// string of the record.
fn record_secret(value: &Value) -> Option<String> {
    value
        .as_object()
        .and_then(secret_field)
        .or_else(|| secret_string(value, ""))
}

fn lines(bytes: &[u8]) -> (Vec<&[u8]>, bool) {
    if bytes.is_empty() {
        return (Vec::new(), true);
    }
    let mut out: Vec<&[u8]> = bytes.split(|b| *b == b'\n').collect();
    let trailing = bytes.ends_with(b"\n");
    if trailing {
        out.pop();
    }
    (out, trailing)
}

fn copy_ledger(bytes: &[u8], redact: bool) -> Result<LedgerCopy, (String, u8)> {
    let refuse = |n: usize, path: &str| {
        let hint = if redact {
            "the field is outside the free-text registry"
        } else {
            "`af export --redact-free-text` replaces the registered free strings"
        };
        Err((
            format!(
                "ledger line {n} field {path}: secret_shaped text — an export never carries a \
                 secret (design §13(d)); nothing written ({hint})"
            ),
            2,
        ))
    };
    let (pieces, trailing) = lines(bytes);
    let mut out = Vec::with_capacity(bytes.len());
    let mut copy = LedgerCopy {
        bytes: Vec::new(),
        free_text: 0,
        identity: 0,
        dropped: Vec::new(),
    };
    let last = pieces.len();
    for (i, piece) in pieces.iter().enumerate() {
        let n = i + 1;
        let newline = n < last || trailing;
        match serde_json::from_slice::<Value>(piece) {
            Ok(mut value) if value.is_object() => {
                let mut changed = redact_identity(&mut value);
                copy.identity += changed;
                if redact {
                    let free = redact_free_strings(&mut value);
                    copy.free_text += free;
                    changed += free;
                }
                if let Some(path) = record_secret(&value) {
                    return refuse(n, &path);
                }
                if changed > 0 {
                    out.extend(canonical(&value));
                } else {
                    out.extend_from_slice(piece);
                }
            }
            _ if redact => {
                copy.dropped.push(n);
                continue;
            }
            _ => {
                if secret_shaped(&String::from_utf8_lossy(piece)).is_some() {
                    return refuse(n, "<line>");
                }
                out.extend_from_slice(piece);
            }
        }
        if newline {
            out.push(b'\n');
        }
    }
    copy.bytes = out;
    Ok(copy)
}

// --- run files ----------------------------------------------------------------------------

/// A run file name an export carries: `[A-Za-z0-9][A-Za-z0-9._-]*`.
fn plain_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// `Some(true)`: every component is a plain name; `Some(false)`: the last
/// one is a staging name (`.` + plain); `None`: not listed at all.
fn listed(path: &str) -> Option<bool> {
    if secret_shaped(path).is_some() {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    let (last, dirs) = parts.split_last()?;
    if !dirs.iter().all(|d| plain_name(d)) {
        return None;
    }
    if plain_name(last) {
        Some(true)
    } else if last.strip_prefix('.').is_some_and(plain_name) {
        Some(false)
    } else {
        None
    }
}

/// Whether an exported run-directory member file is secret-shaped (excluded,
/// fail-closed). This is the check for member files read from the run
/// directory and for the generated members only. The ledger goes through
/// [`copy_ledger`], a separate path (a record-level check on each parsed
/// ledger line, `secret_shaped` on an unparsable one) that does none of
/// checks 3–5 below.
///
/// It is a bounded set of text checks, not a parser of any format. A file is
/// secret-shaped if ANY row of this table holds (the checks only add
/// exclusions; a successful parse is never the reason a file passes). "Text" is
/// the file decoded lossily as UTF-8.
///
/// | check | what it sees | which files | why it exists |
/// |-------|--------------|-------------|---------------|
/// | 1 | each raw line, `secret_shaped` per line | every file | the plain case: a token, `Authorization:`, `token=…` on a line |
/// | 2 | the whole raw text as one text, no line split | every file | a rule that needs the word before (`Bearer` ending one line, its value starting the next) |
/// | 3 | the text after ONE [`decode_escapes`] pass, as one text and per line (`\uXXXX` with surrogate pairs combined and a lone surrogate as U+FFFD, `\UXXXXXXXX`, `\xHH`, `\n \t \r \b \f \" \' \\ \/`) | every file | a token spelled with an escape (`\u0067hp_…`) |
/// | 4 | every string literal on its own, as written and decoded ([`literal_secret`]); `.jsonc`/`.json5`: double- AND single-quoted literals and the bodies of `//` and `/* */` comments (plus the double-quoted literals inside a comment body, one level), by a lexer state machine ([`lenient_secret`]); `.json`/`.jsonl`: the double-quote scan AND that state machine, either one excludes | `.json`, `.jsonl`, `.jsonc`, `.json5` (any letter case) | punctuation around a literal (`{"k":"Bearer …"}`) hides a header word from 1–3, and a parser may drop a string, so each literal is read before any parse; an unterminated string or block comment excludes the file |
/// | 4b-1 | the PUNCTUATION-NORMALISED copy ([`punctuation_normalised`] with `blank_markers`): each of `" ' \` { } [ ] : , ;` AND each comment marker `//`, `/*`, `*/` becomes one space; raw and decoded text, each as one text and per line | the same four extensions | a context word glued to punctuation OR to a comment marker (`{"k":"Bearer`, `/*Bearer …*/`) is a standalone word here, wherever it sits (string, comment body, backtick string, outside all of them) whatever quote pairing check 4 made of the text |
/// | 4b-2 | the same copy with the punctuation blanked and the comment markers KEPT; raw and decoded, one text and per line | the same four extensions | `/` is a legal token character, so a `//` INSIDE a value (`Bearer Q9v3//LmW2pR7xTz5KaB8c`) is part of it; 4b-1 would cut it into `Q9v3` and a rest that is too short (Codex cx-exp6). `*` is NOT a token character, so a `/*` or `*/` inside a value ends it in every variant: only `//` can be token-internal |
/// | 4b-3 | the WORD-EDGE-TRIMMED copy ([`word_edge_trimmed`]): the text split at whitespace and at each of `" ' \` { } [ ] , ;`, a colon ending a word but staying attached to it (`Authorization:`), then from each word the characters `/` and `*` are stripped at its leading and trailing edges only (the interior is kept), the words rejoined with single spaces, line breaks kept; raw and decoded, one text and per line | the same four extensions | a marker glued to the context word AND a `//` inside the value (`//Bearer Q9v3//LmW2pR7xTz5KaB8c`): 4b-1 cuts the value to `Q9v3`, 4b-2 keeps `//Bearer`, which is not the context word (Codex cx-exp7). It also closes a marker glued to the END of such a value (`…KaB8c/*`, `…KaB8c*/`): `*` is no token character and 4b-1 cuts at the `//`. The kept colon is why `//Authorization: <value>` is seen: every other copy turns the colon into a space, and a header word with no colon is no header (without it a backtick string `` `Authorization: Zk3mNp7xTz5` ``, which no literal check reads, passed even with no marker at all) |
/// | 4c | the CONTEXT SCANNER ([`context_secret`]) on the whole raw text and the whole decoded text, no splitting and no normalised copy: a context word `bearer`, `basic`, `token` or `authorization` (any letter case; not preceded by an ASCII alphanumeric or `_`, the start of the text counts), one or more separator characters (whitespace and each of `" ' \` { } [ ] : , ; / * =`) and, for `token` and `authorization` only, at least one `=` or `:` among them (the separator-robust form of af-core's `token=<value>` assignment and `authorization:` header: 4c adds no context rule of its own), then a value: at least `HEADER_VALUE_MIN_LEN` (8) token characters (`token_char`, `[A-Za-z0-9._~+/=-]`) judged by `credential_like`; the value run ends at the first non-token character, so a trailing `:`, `*/` or `)` is not part of it and a `//` inside it is. `/` and `=` are separators AND token characters, so the value may start inside the separator run (`Bearer //Q9v3LmW2`). `authorization` followed by `bearer`/`basic` and then the value is the `bearer`/`basic` candidate | the same four extensions | the word-splitting copies of 4b (splitting at punctuation, at whitespace and at marker edges, then rules that need the word standing alone with a value that is a whole word) each leave a gap that another glue of markers, `//` and punctuation reaches: `//Bearer Q9//v3//` (a value that is exactly 8 characters: 4b-1 cuts it at each `//`, 4b-2 does not know `//Bearer`, 4b-3 strips the trailing `//` and leaves 6) and `//Bearer Q9v3//LmW2pR7xTz5KaB8c:` (4b-3 restores `Bearer`, the glued `:` is no token character) (Codex cx-exp8). 4c splits nothing: the class and the minimum are the header rule's own items from `af_core::secret`, so they cannot drift (a test compares the two byte by byte). It is the last structural change to this family |
/// | 5 | the whole text as one document AND each line on its own (for both `.json` and `.jsonl`), each of them that parses: a duplicate key in any object (equal after [`decode_escapes`], so two different lone-surrogate keys that both become U+FFFD collide, [`has_duplicate_key`]); a parsed string value is also checked | `.json`, `.jsonl` | a parser keeps one value per key and drops the others, and what is dropped was never checked. A file that does not parse as a whole (a trailing comment, a pretty-printed document with a broken line) still gets the duplicate-key check on each of its lines that parses (a one-line `{"a":1,"a":2}` inside it) |
///
/// Checks 4b-1, 4b-2, 4b-3 and 4c are an OR: any one finding a secret-shaped
/// text excludes the file (none is dropped when another is added: each answers
/// a glue the others miss). Check 4 on `.json`/`.jsonl` runs both scans for the same
/// reason: a file with comments or single quotes is not JSON, a `"` in a
/// comment desynchronises the double-quote scan, and neither the document nor a
/// line then parses, so no check of 5 runs. On valid JSON the two scans find
/// the same literals (a `//`, `/*` or `'` inside a string is not a comment or a
/// quote there), so the state machine adds no exclusion to a valid file. The
/// lexer is not a JSON5 parser: it knows no unquoted identifiers or numbers,
/// and it does not end a string at a raw line break. In the lenient scan the
/// body of a comment is also searched for double-quoted literals, each checked
/// on its own (one level, no further recursion); that finds `// {"k":"Bearer
/// …"}`, where the body as a whole has `Bearer` glued to a quote.
///
/// The price of 4b is fail-closed false positives limited to the four JSON
/// extensions: a standalone `Bearer`/`Basic` (any letter case) followed by a
/// word of 8 or more token characters is a header word with its value for
/// `secret_shaped` (the colon of `Authorization:` is itself normalised away in 4b-1 and
/// 4b-2, the raw checks and 4b-3 keep that rule), so a valid document with `"scheme":
/// "bearer", "bearerFormat": …` (OpenAPI), `"signatureVersion": "bearer",
/// "signingName": …` or an enum `"BASIC", "STANDARD"` is excluded. The export
/// reports the omitted count, and the manifest entry holds the `path` and
/// `reason: "secret_shaped"` only (no `sha256`, no `bytes`). The context
/// scanner (4c) widens it a little: it accepts `=`, `/` and `*` in the
/// separator run and ends the value at the first non-token character instead
/// of requiring a whole word, so `"token_type": "Bearer", "expires_in": …`,
/// `"scheme": "basic", "description": …` and a path `…/basic/test_repo.py` are
/// excluded. `token` and `authorization` count only when the separator run
/// holds a `=` or a `:` (af-core's `token=<value>` and `authorization:`), so
/// JSON `"token":"<v>"` and `"authorization": "<v>"` are excluded, and
/// `{"token": "", "authorization": ""}` too (the next key is read as the
/// value), but prose (`"The token required to get the next page"`,
/// `"authorization configuration"`) and a word list (`["kind", "token"],
/// "properties"`, `["Authorization", "Content-Type"]`) are not. Measured on
/// three corpora (files excluded, before 4c / 4c as first written, with `token`
/// and `authorization` for any separator / 4c as it is): this repository's JSON
/// 0 / 11 / 1 of 194, the system JSON 66 / 233 / 75 of 2886 (botocore
/// `service-2.json`: 47 / 198 / 56 of 409), a generated adversarial set 47 /
/// 100 / 47 of 410. A short value (`"token": "abc"`), a value in a
/// non-JSON-family file and a word that is part of a longer one
/// (`access_token: …`, `bearerFormat`) are not excluded.
///
/// Abnormal input is not a separate error path, it is a whole-file exclusion
/// (fail-closed): an unterminated string or block comment, an odd single quote
/// (it opens a string that never closes), or a truncated last JSONL record
/// (its open string runs to the end of the text) leave the lexer in an
/// ambiguous state, and the file is excluded as a whole, not that line or
/// piece only. A BOM, a NUL and truncated UTF-8 are NOT separate fail-closed
/// conditions: the bytes are decoded lossily (`String::from_utf8_lossy`), an
/// invalid or truncated sequence becomes U+FFFD, a leading U+FEFF and a NUL
/// stay ordinary characters, and every check above then runs on that text. A
/// BOM or NUL in front of a secret therefore hides nothing from checks 1–4b
/// when something `secret_shaped` splits words at stands between it and the
/// context word: whitespace, or, in the four JSON extensions, structural
/// punctuation that 4b blanks (`\u{feff}{"k":"Bearer …"}` is seen). A file that
/// is otherwise harmless is not excluded for having one. It DOES hide a secret
/// when it is glued directly to a context word: U+200B, U+FEFF and NUL are not
/// whitespace separators for `secret_shaped`, so `\u{feff}Bearer Q9v3…` holds
/// the word `\u{feff}Bearer`, not `Bearer` (see the unsupported table). The
/// context scanner of 4c, which needs only a non-alphanumeric before the word,
/// sees it in the four JSON extensions; elsewhere it stays hidden.
///
/// NOT supported, so a token spelled that way is outside this check:
///
/// | unsupported | what happens | note |
/// |-------------|--------------|------|
/// | separators outside the lists of 4b and 4c (`\| < > ( ) &` and any other character) between a context word and its value | the word is glued to them: no standalone word for 1–4b, and 4c needs a separator character before the value | only `" ' \` { } [ ] : , ; = / *`, whitespace and the comment markers are separators (4b blanks the punctuation, 4c also accepts `=`, `/`, `*`) |
/// | `token` or `authorization` and a value with no `=` or `:` between them (`token rotation schedule`, `"token", "properties"`, `authorization\nZk3mNp7xTz5`) | not seen by 4c | the same as af-core, which reads `token=<value>` and `authorization:` only; pinned by a test |
/// | a split word (`Bea"+"rer`, string concatenation) | not joined | no evaluation of any language |
/// | zero-width space, BOM (U+FEFF) or NUL glued directly to a context word in a file that is not one of the four JSON extensions (`\u{feff}Bearer Q9v3…`) | not a separator, the word is not `Bearer` | in the four JSON extensions 4c needs only a non-alphanumeric before the word and sees it; with punctuation or whitespace in between it is seen there too (4b) |
/// | a mark INSIDE a context word (`Bear\u{200b}er`, any file) | not joined | no normalisation of the word |
/// | percent-encoding (`%67hp_`), base64 | not decoded | decoding every base64-looking run costs a pass per run and turns blobs into noise; decoding `%XX` changes the meaning of every URL |
/// | JS identity escapes (`g\hp_`), `\u{67}`, octal escapes, Python `\N{…}`, HTML entities, Unicode normalisation (NFKC), any other format-specific string syntax | not decoded | only the escapes of check 3 |
/// | recursive or repeated decoding | one pass only | the text `\\u0067` (a doubled backslash) decodes to the six characters `\u0067`, not to `g` |
/// | single-quoted, backtick-quoted and unquoted YAML/JS/TOML scalars | seen by 1–3 only | check 4 reads single quotes only in the four JSON extensions, check 5 only `.json`/`.jsonl` |
/// | backtick strings | no backtick state in the lexer, a backtick string is plain text to it and a quote inside one is taken as a quote | the raw checks (1–3) see a context secret in one when its words stand alone between whitespace (`` ` Bearer Q9v3… ` ``, a multi-line template literal), also with a space before the value; a backtick glued to the context word or to the value's end (`` `Bearer Q9v3… ``) hides it from them and only 4b finds it |
/// | JSON5 line continuation (a backslash before a line break inside a string, `Bea\` newline `rer …`) | not joined: the lexer skips the byte after a backslash, the two halves are checked as written | |
/// | a file with no extension or any other extension (`.json.bak`, `.JSON~`, `.js`, `.yaml`) | checks 1–3 only | a context word glued to JSON punctuation (`{"k":"Bearer …"}`) can pass there |
/// | duplicate keys in a text or line that does not parse (or in any file but `.json`/`.jsonl`) | no duplicate-key check | check 5 runs only on a document or a line that parses (after the lone-surrogate repair of the host parser), so a `.jsonc`/`.json5` with `{"a":1,"a":2}` is exported unless something else excludes it; the rest gets checks 1–4b |
/// | a header value that is not a token by the `secret_shaped` rules | not credential-shaped | `*` is no token character, so `Bearer Q9v3/*LmW2pR7xTz5KaB8c` (a `/*` or `*/` INSIDE the value, not at its edge) is not a value; a `//` or `/*` that cuts a `ghp_` body below 30 characters or a JWT run is not a token either (those bodies exclude `/`) |
///
/// Cost: no complexity claim is made for the function as a whole. The lexers
/// ([`next_literal`], [`lenient_secret`], [`punctuation_normalised`],
/// [`decode_escapes`]) and the context scanner ([`context_secret`], a bounded
/// look-ahead per candidate, disjoint separator runs) are linear; [`has_duplicate_key`] is O(n log k) (a
/// `BTreeSet` of the keys of each open object, k keys at most). Every check
/// hands `secret_shaped` long texts (4b runs it on six more texts, three copies
/// of the raw text and three of the decoded one, each as one text and per
/// line), and its cost is only as good as the af-core rules
/// it runs.
/// Guarded by tests: a long `a=a=…` chain and repeated `eyJ_`.
fn file_secret(path: &str, bytes: &[u8]) -> bool {
    let text = String::from_utf8_lossy(bytes);
    if text.lines().any(|l| secret_shaped(l).is_some())
        || secret_shaped(&text).is_some()
        || decoded_secret(&text)
    {
        return true;
    }
    let lower = path.to_ascii_lowercase();
    let lenient = [".jsonc", ".json5"].iter().any(|ext| lower.ends_with(ext));
    let strict = [".json", ".jsonl"].iter().any(|ext| lower.ends_with(ext));
    if (lenient || strict) && literal_secret(&text, lenient) {
        return true;
    }
    // Whatever the quotes, comments and backticks do to the scans above, a
    // context word glued to JSON punctuation is seen once the punctuation is
    // spaces (see `punctuation_normalised`), as written and after decoding,
    // with the comment markers blanked (4b-1), kept (4b-2) and trimmed off the
    // edges of words (4b-3).
    //
    // Check 4c reads the same raw and decoded text with no splitting at all.
    if lenient || strict {
        let decoded = decode_escapes(&text);
        if context_secret(&text)
            || context_secret(&decoded)
            || normalised_secret(&text)
            || normalised_secret(&decoded)
        {
            return true;
        }
    }
    // A `.json`/`.jsonl` file with comments or single quotes is not JSON: the
    // double-quote scan can be desynchronised by a `"` in a comment, and
    // neither the document nor any line parses, so no parse-based check runs
    // either. The lenient state machine runs as well, and either scan finding
    // a secret-shaped piece excludes the file (OR). On valid JSON both find
    // the same literals (see `lenient_secret`).
    if strict && lenient_secret(&text) {
        return true;
    }
    if lower.ends_with(".json") || lower.ends_with(".jsonl") {
        let docs = std::iter::once(&*text).chain(text.lines());
        for doc in docs {
            let Some(value) = af_host::input::parse(doc.as_bytes()) else {
                continue;
            };
            if secret_string(&value, "").is_some() || has_duplicate_key(doc) {
                return true;
            }
        }
    }
    false
}

/// Whether the escape-decoded form of `text` is secret-shaped, as one text
/// and line by line (never weaker than the raw line checks).
fn decoded_secret(text: &str) -> bool {
    let decoded = decode_escapes(text);
    secret_shaped(&decoded).is_some() || decoded.lines().any(|l| secret_shaped(l).is_some())
}

/// `text` with each JSON-ish punctuation character (`"` `'` `` ` `` `{` `}` `[`
/// `]` `:` `,` `;`) replaced by one space and, when `blank_markers` is set,
/// each comment marker (`//`, `/*`, `*/`) too (one space for the two
/// characters). Line breaks and every other character are kept, so a context
/// word (`Bearer`, a header name) that was glued to punctuation
/// (`{"k":"Bearer`) becomes a standalone word, wherever it sits: in a string, a
/// comment, a backtick string or outside any of them. Linear.
///
/// The two variants answer different glue. Blanking the markers splits a word
/// from a marker glued to it (`/*Bearer`, `Bearer*/`); keeping them leaves a
/// `//` or `/*` INSIDE a token intact, and `/` is a legal token character
/// (`Bearer Q9v3//LmW2pR7xTz5KaB8c` is one value, not `Q9v3` and the rest).
/// [`normalised_secret`] runs both.
fn punctuation_normalised(text: &str, blank_markers: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' | '\'' | '`' | '{' | '}' | '[' | ']' | ':' | ',' | ';' => out.push(' '),
            '/' if blank_markers && matches!(chars.peek(), Some('/' | '*')) => {
                chars.next();
                out.push(' ');
            }
            '*' if blank_markers && chars.peek() == Some(&'/') => {
                chars.next();
                out.push(' ');
            }
            _ => out.push(c),
        }
    }
    out
}

/// `text` split into words at whitespace and at each of `" ' \` { } [ ] , ;`
/// (the punctuation of [`punctuation_normalised`] but the colon), each word with the characters
/// `/` and `*` stripped from its leading and trailing edges only (its interior
/// is kept), rejoined with single spaces; line breaks are kept. `//Bearer`
/// becomes `Bearer`, `/*` `*/` and `//` standing alone vanish, a value
/// `Q9v3//LmW2pR7xTz5KaB8c*/` becomes `Q9v3//LmW2pR7xTz5KaB8c`. Linear.
///
/// A colon ends a word but STAYS attached to it (`Authorization:` is the
/// header word the rules know; `"k":"v"` has the colon between two quotes,
/// where it is a word of its own and is dropped), unlike
/// [`punctuation_normalised`], which blanks every colon.
///
/// This answers glue that neither [`punctuation_normalised`] variant does: a
/// marker glued to the context word AND a `//` inside the value
/// (`//Bearer Q9v3//LmW2pR7xTz5KaB8c`). Blanking the markers cuts the value at
/// its `//` to `Q9v3`; keeping them leaves `//Bearer`, which is not the
/// context word (Codex cx-exp7). A marker glued to the end of such a value is
/// the same case (`…KaB8c/*`: `*` is no token character).
fn word_edge_trimmed(text: &str) -> String {
    let separator = |c: char| {
        c.is_whitespace() || matches!(c, '"' | '\'' | '`' | '{' | '}' | '[' | ']' | ',' | ';')
    };
    let mut out = String::with_capacity(text.len());
    for (n, line) in text.split('\n').enumerate() {
        if n > 0 {
            out.push('\n');
        }
        let mut first = true;
        for word in line.split(separator) {
            for piece in word.split_inclusive(':') {
                let piece = piece.trim_matches(|c| matches!(c, '/' | '*'));
                if piece.is_empty() || piece == ":" {
                    continue;
                }
                if !first {
                    out.push(' ');
                }
                first = false;
                out.push_str(piece);
            }
        }
    }
    out
}

/// Whether the [`punctuation_normalised`] copy of `text` or its
/// [`word_edge_trimmed`] copy is secret-shaped, as one text and line by line:
/// markers blanked (check 4b-1), markers kept (check 4b-2) or markers trimmed
/// off the edges of words (check 4b-3). An OR: any one finding it is enough.
fn normalised_secret(text: &str) -> bool {
    (0..3).any(|variant| {
        let copy = match variant {
            0 => punctuation_normalised(text, true),
            1 => punctuation_normalised(text, false),
            _ => word_edge_trimmed(text),
        };
        secret_shaped(&copy).is_some() || copy.lines().any(|l| secret_shaped(l).is_some())
    })
}

/// The context words of check 4c (ASCII, any letter case). `bearer` and
/// `basic` are context words of `secret_shaped` as such; `token` only as the
/// key of an assignment (`token=<value>`) and `authorization` only as a header
/// (`authorization:`), so those two need a `=` or `:` in the separator run
/// (see [`context_secret`]): 4c makes the existing rules robust to separators
/// and adds no rule.
const CONTEXT_WORDS: [&str; 4] = ["bearer", "basic", "token", "authorization"];

/// A character of the separator run between a context word and its value in
/// check 4c: whitespace (Unicode, like `str::split_whitespace`) and each of
/// `" ' \` { } [ ] : , ; / * =`. `/` and `=` are also token characters; the
/// value may start inside the run (see [`context_secret`]).
fn context_separator(c: char) -> bool {
    c.is_whitespace()
        || matches!(
            c,
            '"' | '\'' | '`' | '{' | '}' | '[' | ']' | ':' | ',' | ';' | '/' | '*' | '='
        )
}

/// Whether a value of the header rule of `secret_shaped` starts at byte `at`:
/// the `HEADER_VALUE_MIN_LEN` bytes there are a credential-like word
/// (`credential_like`, the function of the `Bearer <x>` rule, so its class and
/// its exclusions are the rule's). Reads at most that many bytes: a longer run
/// only extends a value that is already long enough.
fn context_value_at(text: &str, at: usize) -> bool {
    context_count(Count::ValueCheck);
    text.get(at..at + HEADER_VALUE_MIN_LEN)
        .is_some_and(|word| credential_like(word, HEADER_VALUE_MIN_LEN))
}

/// What [`context_secret`] counts in a test build: value checks, characters
/// walked in separator runs and candidate positions read. Tests pin that the
/// counts grow at most linearly with the input; a non-test build counts
/// nothing (the empty `context_count` is inlined away).
#[derive(Clone, Copy)]
enum Count {
    ValueCheck,
    WalkedChar,
    Position,
}

#[cfg(test)]
thread_local! {
    static CONTEXT_COUNTS: std::cell::Cell<[u64; 3]> = const { std::cell::Cell::new([0; 3]) };
}

#[cfg(test)]
fn context_count(what: Count) {
    CONTEXT_COUNTS.with(|c| {
        let mut counts = c.get();
        counts[what as usize] += 1;
        c.set(counts);
    });
}

#[cfg(not(test))]
#[inline(always)]
fn context_count(_what: Count) {}

/// Check 4c: whether `text`, as one text with no splitting, holds a context
/// word, a separator run and a value of the header rule of `secret_shaped`.
///
/// A context word is `bearer`, `basic`, `token` or `authorization` (any
/// letter case) not preceded by an ASCII alphanumeric or `_` (the start of the
/// text counts) and followed by a separator character ([`context_separator`]).
/// The separator run is one or more of them. The value is a run of token
/// characters (`af_core::secret::token_char`) of at least
/// `HEADER_VALUE_MIN_LEN`, judged by `credential_like` (so a `<redacted:…>`
/// marker, which starts with a non-token character, is no value). The value
/// run ends at the first non-token character: a trailing `:`, `*/` or `)` is
/// not part of it, and no marker is stripped, so `//Bearer Q9//v3//` (a value
/// that is exactly 8 characters) and `//Bearer Q9v3//LmW2pR7xTz5KaB8c:` are
/// found. `/` and `=` are separators AND token characters, so a value may
/// start inside the run (`Bearer //Q9v3LmW2`, `Bearer =Q9v3LmW`): the first
/// ELIGIBLE token character of each run of token characters is tried (for
/// `token`/`authorization`, a token character before any `=`/`:` is not
/// eligible and hides nothing: in `token =Q9v3LmW2` the `=` starts nothing and
/// the value is tried at `Q`). A later start in a checked run sees a strictly
/// shorter prefix of the same run, so it cannot succeed where the first
/// failed.
///
/// `token` and `authorization` count only when the separator run between the
/// word and the value holds at least one `=` or `:` (`"token":"<v>"`,
/// `token = <v>`, `Authorization: <v>`): the separator-robust form of af-core's
/// `token=<value>` assignment and `authorization:` header. Prose and word
/// lists (`token rotation schedule`, `["kind", "token"], "properties"`) are not
/// context. A `=` or `:` that STARTS the value is part of the value, not of the
/// run before it.
///
/// `authorization` followed by `bearer`/`basic` and then the value is the
/// `bearer`/`basic` candidate itself, found without a rule of its own.
///
/// Linear: candidates start at letters, the separator runs of two candidates
/// cannot overlap (a separator is no letter), the `=`/`:` flag is tracked
/// during the same walk, and each value test reads `HEADER_VALUE_MIN_LEN`
/// bytes at most.
fn context_secret(text: &str) -> bool {
    let bytes = text.as_bytes();
    for (start, &first) in bytes.iter().enumerate() {
        context_count(Count::Position);
        if !matches!(first.to_ascii_lowercase(), b'b' | b't' | b'a') {
            continue;
        }
        if start > 0 && (bytes[start - 1].is_ascii_alphanumeric() || bytes[start - 1] == b'_') {
            continue;
        }
        for word in CONTEXT_WORDS {
            let end = start + word.len();
            if !bytes
                .get(start..end)
                .is_some_and(|w| w.eq_ignore_ascii_case(word.as_bytes()))
            {
                continue;
            }
            // `end` follows ASCII bytes, so it is a character boundary.
            let mut at = end;
            // Inside a run of token characters whose first character was
            // eligible and checked (see below).
            let mut in_checked_run = false;
            // `token` and `authorization` are context words of `secret_shaped`
            // only as an assignment (`token=<value>`) and a header
            // (`authorization:`): the separator run before the value must
            // hold a `=` or a `:`. `bearer` and `basic` need nothing more.
            let needs_assignment = matches!(word, "token" | "authorization");
            let mut assigned = false;
            while let Some(c) = text[at..].chars().next() {
                context_count(Count::WalkedChar);
                let separator = context_separator(c);
                if at == end {
                    // The word must end at a separator, and the value cannot
                    // start there (at least one separator comes first).
                    if !separator {
                        break;
                    }
                } else {
                    let token = c.is_ascii() && token_char(c as u8);
                    if !token {
                        in_checked_run = false;
                    } else if !in_checked_run && (assigned || !needs_assignment) {
                        // The first ELIGIBLE token character of a run starts
                        // the longest value of that run. A later start in a
                        // checked run sees a strictly shorter prefix of the
                        // same run before the same non-token byte, so it
                        // cannot be a value if this one was not; and
                        // eligibility only grows along the walk, so it cannot
                        // be eligible where this one was not. A token
                        // character that is NOT eligible (the `=` of `token
                        // =Q9v3LmW2` before any `=`/`:` was counted) starts
                        // nothing and must not hide the start after it.
                        in_checked_run = true;
                        if context_value_at(text, at) {
                            return true;
                        }
                    }
                }
                if !separator {
                    break;
                }
                // Counted after the value test: a `=` that starts the value
                // is part of the value, not of the run before it.
                assigned |= matches!(c, '=' | ':');
                at += c.len_utf8();
            }
        }
    }
    false
}

/// The next double-quoted literal at or after byte `from`: the byte range of
/// its content (between the quotes) and the offset after its closing quote.
/// A backslash skips the next byte; an unterminated literal runs to the end.
/// Linear: a caller resumes at the returned offset.
fn next_literal(bytes: &[u8], from: usize) -> Option<(std::ops::Range<usize>, usize)> {
    let open = from + bytes.get(from..)?.iter().position(|b| *b == b'"')?;
    let mut at = open + 1;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => return Some((open + 1..at, at + 1)),
            b'\\' => at += 2,
            _ => at += 1,
        }
    }
    Some((open + 1..bytes.len(), bytes.len()))
}

/// `literal` with its escapes decoded, borrowed when it has no backslash.
fn decoded_literal(literal: &str) -> std::borrow::Cow<'_, str> {
    if literal.contains('\\') {
        std::borrow::Cow::Owned(decode_escapes(literal))
    } else {
        std::borrow::Cow::Borrowed(literal)
    }
}

/// Whether a piece of text (a string literal's content or a comment body) is
/// secret-shaped on its own: as written and after one [`decode_escapes`] pass,
/// as one text and line by line.
fn piece_secret(raw: &str) -> bool {
    let decoded = decoded_literal(raw);
    [raw, &*decoded]
        .into_iter()
        .any(|t| secret_shaped(t).is_some() || t.lines().any(|l| secret_shaped(l).is_some()))
}

/// Whether any string literal of `text` is secret-shaped on its own (no
/// parsing), see [`piece_secret`]. `lenient` picks the lexical rules:
///
/// * `false` (`.json`, `.jsonl`): double-quoted literals only, found by
///   [`next_literal`]; an unterminated one runs to the end of the text and is
///   checked. Comments and single quotes are not JSON, and in a document that
///   parses a `"` outside a string cannot occur, so the scan cannot be
///   desynchronised there. A file that does not parse can desynchronise it,
///   which is why [`file_secret`] also runs [`lenient_secret`] on `.json` and
///   `.jsonl`;
/// * `true` (`.jsonc`, `.json5`): [`lenient_secret`], a small state machine
///   that also knows comments and single-quoted strings.
fn literal_secret(text: &str, lenient: bool) -> bool {
    if lenient {
        return lenient_secret(text);
    }
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some((range, next)) = next_literal(bytes, at) {
        // The range ends at an ASCII quote or the end, and starts after one:
        // both are character boundaries.
        if piece_secret(&text[range]) {
            return true;
        }
        at = next;
    }
    false
}

/// Whether a comment body is secret-shaped: as a whole ([`piece_secret`]) or in
/// any double-quoted literal found inside it ([`next_literal`], one level, no
/// further recursion). A comment can hold a JSON fragment (`// {"k":"Bearer
/// …"}`) in which `Bearer` is glued to a quote, so the body is no standalone
/// word there; its literals are.
fn comment_secret(body: &str) -> bool {
    if piece_secret(body) {
        return true;
    }
    let bytes = body.as_bytes();
    let mut at = 0;
    while let Some((range, next)) = next_literal(bytes, at) {
        // Same boundaries as in `literal_secret`.
        if piece_secret(&body[range]) {
            return true;
        }
        at = next;
    }
    false
}

/// The `.jsonc` / `.json5` scan: one left-to-right pass over four states,
/// outside, `"…"`, `'…'` (a backslash skips the next byte in both), `// …` up
/// to a line terminator (`\n`, `\r`, U+2028, U+2029) and `/* … */`. A quote
/// inside a comment or in the other kind of string opens nothing, so a stray
/// `"` cannot pair with a later one. [`piece_secret`] judges the content of
/// every double-quoted string, single-quoted string, line comment and block
/// comment on its own; a comment body is also re-scanned for double-quoted
/// literals ([`comment_secret`], one level), because a comment can hold a JSON
/// fragment. A string or block comment still open at the end of the text leaves
/// the state ambiguous: the text counts as secret-shaped (fail-closed). Linear:
/// every byte is read once, each piece a constant number of times more.
fn lenient_secret(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            quote @ (b'"' | b'\'') => {
                let mut end = at + 1;
                loop {
                    match bytes.get(end) {
                        None => return true,
                        Some(b'\\') => end += 2,
                        Some(&b) if b == quote => break,
                        Some(_) => end += 1,
                    }
                }
                // `at` and `end` are ASCII quotes, so both are boundaries.
                if piece_secret(&text[at + 1..end]) {
                    return true;
                }
                at = end + 1;
            }
            b'/' if bytes.get(at + 1) == Some(&b'/') => {
                let body = &text[at + 2..];
                let len = body
                    .find(['\n', '\r', '\u{2028}', '\u{2029}'])
                    .unwrap_or(body.len());
                if comment_secret(&body[..len]) {
                    return true;
                }
                at += 2 + len;
            }
            b'/' if bytes.get(at + 1) == Some(&b'*') => {
                let body = &text[at + 2..];
                let Some(len) = body.find("*/") else {
                    return true;
                };
                if comment_secret(&body[..len]) {
                    return true;
                }
                at += 2 + len + 2;
            }
            _ => at += 1,
        }
    }
    false
}

/// Whether some JSON object of `text` has two keys that are equal after
/// [`decode_escapes`] (spelled alike, or both repaired lone surrogates). A
/// token walk with a key set per open object: `serde_json::Value` cannot be
/// used, it has already dropped the duplicates. Double-quote scanning only,
/// which is enough: the caller runs it on text that `serde_json` has parsed,
/// and in a valid JSON document a `"` outside a string, a comment or a
/// single quote cannot occur, so [`next_literal`] cannot be desynchronised.
/// Cost: O(n log k) for n bytes and at most k keys in one object (a
/// [`BTreeSet`] insert per key), not linear.
fn has_duplicate_key(text: &str) -> bool {
    enum Frame {
        Array,
        /// The keys seen so far and whether the next string is a key.
        Object(BTreeSet<String>, bool),
    }
    let bytes = text.as_bytes();
    let mut stack: Vec<Frame> = Vec::new();
    let mut at = 0;
    while at < bytes.len() {
        match bytes[at] {
            b'"' => {
                let Some((range, next)) = next_literal(bytes, at) else {
                    break;
                };
                if let Some(Frame::Object(keys, expect_key)) = stack.last_mut()
                    && *expect_key
                {
                    *expect_key = false;
                    if !keys.insert(decoded_literal(&text[range]).into_owned()) {
                        return true;
                    }
                }
                at = next;
                continue;
            }
            b'{' => stack.push(Frame::Object(BTreeSet::new(), true)),
            b'[' => stack.push(Frame::Array),
            b'}' | b']' => {
                stack.pop();
            }
            b',' => {
                if let Some(Frame::Object(_, expect_key)) = stack.last_mut() {
                    *expect_key = true;
                }
            }
            _ => {}
        }
        at += 1;
    }
    false
}

/// ONE pass of generic string-escape decoding over raw text, without parsing
/// it and without splitting lines: `\uXXXX` (a surrogate pair is one
/// character, a lone surrogate is U+FFFD), `\UXXXXXXXX`, `\xHH`, and `\n \t
/// \r \b \f \" \' \\ \/`. An invalid or truncated escape is kept as written.
/// The output is never decoded again. Linear in the input, no character
/// vector: it copies the runs between backslashes as slices.
fn decode_escapes(text: &str) -> String {
    fn hex(bytes: &[u8], at: usize, n: usize) -> Option<u32> {
        bytes
            .get(at..at.checked_add(n)?)?
            .iter()
            .try_fold(0u32, |v, b| {
                Some(v.checked_mul(16)? + char::from(*b).to_digit(16)?)
            })
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        let Some(rel) = bytes[i..].iter().position(|b| *b == b'\\') else {
            out.push_str(&text[i..]);
            break;
        };
        let slash = i + rel;
        out.push_str(&text[i..slash]);
        i = slash + 1;
        let Some(&e) = bytes.get(i) else {
            out.push('\\');
            break;
        };
        let simple = match e {
            b'n' => Some('\n'),
            b't' => Some('\t'),
            b'r' => Some('\r'),
            b'b' => Some('\u{8}'),
            b'f' => Some('\u{c}'),
            b'"' | b'\'' | b'\\' | b'/' => Some(char::from(e)),
            _ => None,
        };
        if let Some(ch) = simple {
            out.push(ch);
            i += 1;
        } else if e == b'u'
            && let Some(unit) = hex(bytes, i + 1, 4)
        {
            i += 5;
            let low = |at: usize| match (bytes.get(at), bytes.get(at + 1)) {
                (Some(b'\\'), Some(b'u')) => {
                    hex(bytes, at + 2, 4).filter(|u| (0xDC00..0xE000).contains(u))
                }
                _ => None,
            };
            let ch = match unit {
                0xD800..=0xDBFF => match low(i) {
                    Some(l) => {
                        i += 6;
                        char::from_u32(0x10000 + ((unit - 0xD800) << 10) + (l - 0xDC00))
                    }
                    None => None,
                },
                0xDC00..=0xDFFF => None,
                _ => char::from_u32(unit),
            };
            out.push(ch.unwrap_or('\u{FFFD}'));
        } else if e == b'U'
            && let Some(code) = hex(bytes, i + 1, 8)
        {
            i += 9;
            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
        } else if e == b'x'
            && let Some(code) = hex(bytes, i + 1, 2)
        {
            i += 3;
            out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
        } else {
            // Kept as written: the backslash now, the next byte on the next turn.
            out.push('\\');
        }
    }
    out
}

fn omitted(path: &str, reason: &str, digest: Option<&[u8]>) -> Value {
    let mut entry = json!({"path": path, "reason": reason});
    if let Some(bytes) = digest {
        entry["sha256"] = json!(sha256_hex(bytes));
        entry["bytes"] = json!(bytes.len());
    }
    entry
}

// --- ustar --------------------------------------------------------------------------------

fn split_path(path: &str) -> Option<(&str, &str)> {
    if path.len() <= 100 {
        return Some(("", path));
    }
    path.match_indices('/')
        .map(|(i, _)| (&path[..i], &path[i + 1..]))
        .find(|(prefix, name)| prefix.len() <= 155 && !name.is_empty() && name.len() <= 100)
}

fn octal(field: &mut [u8], value: u64) {
    let digits = field.len() - 1;
    let text = format!("{value:0digits$o}");
    field[..digits].copy_from_slice(text.as_bytes());
    field[digits] = 0;
}

fn header(path: &str, size: usize) -> [u8; BLOCK] {
    let (prefix, name) = split_path(path).expect("checked before");
    let mut h = [0u8; BLOCK];
    h[..name.len()].copy_from_slice(name.as_bytes());
    octal(&mut h[100..108], 0o644);
    octal(&mut h[108..116], 0);
    octal(&mut h[116..124], 0);
    octal(&mut h[124..136], size as u64);
    octal(&mut h[136..148], 0);
    h[156] = b'0';
    h[257..263].copy_from_slice(b"ustar\0");
    h[263..265].copy_from_slice(b"00");
    octal(&mut h[329..337], 0);
    octal(&mut h[337..345], 0);
    h[345..345 + prefix.len()].copy_from_slice(prefix.as_bytes());
    h[148..156].fill(b' ');
    let sum: u64 = h.iter().map(|b| u64::from(*b)).sum();
    let text = format!("{sum:06o}\0 ");
    h[148..156].copy_from_slice(text.as_bytes());
    h
}

fn ustar(members: &[(String, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, data) in members {
        out.extend_from_slice(&header(path, data.len()));
        out.extend_from_slice(data);
        out.resize(out.len().div_ceil(BLOCK) * BLOCK, 0);
    }
    out.resize(out.len() + 2 * BLOCK, 0);
    out.resize(out.len().div_ceil(RECORD) * RECORD, 0);
    out
}

fn cstr(field: &[u8]) -> Result<&str, String> {
    let end = field.iter().position(|b| *b == 0).unwrap_or(field.len());
    std::str::from_utf8(&field[..end]).map_err(|_| "a member name is not UTF-8".to_owned())
}

fn parse_octal(field: &[u8]) -> Result<u64, String> {
    let text = cstr(field)?.trim_matches(' ');
    u64::from_str_radix(text, 8).map_err(|_| "a header number is not octal".to_owned())
}

fn safe_member(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// The regular members of a ustar archive, in archive order (strict: any
/// other member type, a bad checksum, an unsafe or duplicate path, a
/// truncated member is an error).
fn untar(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut at = 0;
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    loop {
        let Some(h) = bytes.get(at..at + BLOCK) else {
            return Err("the archive is truncated".to_owned());
        };
        if h.iter().all(|b| *b == 0) {
            return Ok(out);
        }
        let stored = parse_octal(&h[148..156])?;
        let computed: u64 = h
            .iter()
            .enumerate()
            .map(|(i, b)| {
                if (148..156).contains(&i) {
                    32
                } else {
                    u64::from(*b)
                }
            })
            .sum();
        if stored != computed {
            return Err("a member header checksum does not match".to_owned());
        }
        if !h[257..].starts_with(b"ustar") {
            return Err("not a ustar archive".to_owned());
        }
        if !matches!(h[156], b'0' | 0) {
            return Err("the archive holds a member that is no regular file".to_owned());
        }
        let name = cstr(&h[0..100])?;
        let prefix = cstr(&h[345..500])?;
        let path = if prefix.is_empty() {
            name.to_owned()
        } else {
            format!("{prefix}/{name}")
        };
        if !safe_member(&path) {
            return Err(format!("unsafe member path {path:?}"));
        }
        let size = usize::try_from(parse_octal(&h[124..136])?)
            .map_err(|_| "a member is too large".to_owned())?;
        at += BLOCK;
        let data = bytes
            .get(at..at.checked_add(size).ok_or("a member is too large")?)
            .ok_or_else(|| format!("member {path} is truncated"))?;
        at += size.div_ceil(BLOCK) * BLOCK;
        if !seen.insert(path.clone()) {
            return Err(format!("member {path} appears twice"));
        }
        out.push((path, data.to_vec()));
        if out.len() > ARCHIVE_MEMBERS_MAX {
            return Err("the archive holds too many members".to_owned());
        }
    }
}

// --- --out --------------------------------------------------------------------------------

/// The `--out` path to create: absent, in an existing directory outside the
/// git common dir, the state root and the leader's `.agent-flow/` — and,
/// while the run is active, outside the leader checkout (INV-3).
fn check_out(out: &str, common: &Path, ended: bool) -> Result<PathBuf, (String, u8)> {
    let refuse = |why: &str| Err((format!("--out {out}: {why}; nothing written"), 2));
    let cwd = crate::cwd()?;
    let path = cwd.join(out);
    if std::fs::symlink_metadata(&path).is_ok() {
        return refuse("exists — an export never overwrites");
    }
    let Some(name) = path.file_name() else {
        return refuse("names no file");
    };
    let parent = path.parent().unwrap_or(Path::new("/"));
    let parent = match std::fs::canonicalize(parent) {
        Ok(p) if p.is_dir() => p,
        _ => return refuse("its directory does not exist"),
    };
    let inside = |root: &Path| {
        std::fs::canonicalize(root)
            .ok()
            .is_some_and(|r| parent.starts_with(r))
    };
    if inside(common) {
        return refuse("is inside the git directory (the runtime root)");
    }
    if let Ok(state) =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process())
        && inside(&state)
    {
        return refuse("is inside the agentFlow state root");
    }
    if let Some(leader) = af_install::target::leader_of(common) {
        if inside(&leader.join(".agent-flow")) {
            return refuse("is inside the leader's .agent-flow/");
        }
        if !ended && inside(&leader) {
            return refuse(
                "is inside the leader checkout while the run is active (INV-3) — choose a \
                 directory outside the repository",
            );
        }
    }
    Ok(parent.join(name))
}

fn write_out(path: &Path, bytes: &[u8]) -> Result<(), (String, u8)> {
    use std::os::unix::fs::OpenOptionsExt;
    let shown = path.display();
    let parent = path.parent().unwrap_or(Path::new("/"));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let tmp = parent.join(format!(".{name}.af-export-{}.tmp", std::process::id()));
    let fail = |e: std::io::Error| (format!("cannot write {shown}: {e}"), 1);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&tmp)
        .map_err(fail)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    let linked = written.and_then(|()| std::fs::hard_link(&tmp, path));
    let _ = std::fs::remove_file(&tmp);
    match linked {
        Ok(()) => {
            if let Ok(dir) = std::fs::File::open(parent) {
                let _ = dir.sync_all();
            }
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err((
            format!("--out {shown}: exists — an export never overwrites; nothing written"),
            2,
        )),
        Err(e) => Err(fail(e)),
    }
}

// --- --support ------------------------------------------------------------------------------

/// The kit record without any path (§32.x `--support`).
fn strip_paths(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "path" | "links" | "leader" | "common_dir" | "root"
                    )
                })
                .map(|(k, v)| (k.clone(), strip_paths(v)))
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(strip_paths).collect()),
        Value::String(s) if s.starts_with('/') => Value::Null,
        other => other.clone(),
    }
}

fn kit_projection(record: &Map<String, Value>) -> Value {
    let mut out = Map::new();
    for key in [
        "schema",
        "generation",
        "kit",
        "asset_pins",
        "git_config_global_digest",
        "hooks",
        "host_registrations",
        "managed_hooks",
        "profile",
        "providers",
        "installed_at",
        "updated_at",
    ] {
        if let Some(v) = record.get(key) {
            out.insert(key.to_owned(), strip_paths(v));
        }
    }
    let pick = |v: Option<&Value>, keys: &[&str]| match v.and_then(Value::as_object) {
        Some(map) => Value::Object(
            keys.iter()
                .map(|k| {
                    (
                        (*k).to_owned(),
                        strip_paths(map.get(*k).unwrap_or(&Value::Null)),
                    )
                })
                .collect(),
        ),
        None => Value::Null,
    };
    if let Some(tools) = record.get("toolchain").and_then(Value::as_object) {
        let tools: Map<String, Value> = tools
            .iter()
            .map(|(tool, v)| (tool.clone(), pick(Some(v), &["version", "sha256"])))
            .collect();
        out.insert("toolchain".into(), Value::Object(tools));
    }
    out.insert(
        "binary".into(),
        pick(record.get("binary"), &["sha256", "size"]),
    );
    out.insert(
        "kit_origin".into(),
        pick(record.get("kit_origin"), &["kind", "sha256", "version"]),
    );
    Value::Object(out)
}

fn env_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    !bytes.is_empty()
        && (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn os_info() -> Value {
    #[cfg(target_os = "linux")]
    let read = |name: &str| {
        std::fs::read_to_string(format!("/proc/sys/kernel/{name}"))
            .ok()
            .map(|s| s.trim().to_owned())
    };
    // §32.x feat/1b-darwin-port: uname(2) where /proc/sys is absent.
    #[cfg(not(target_os = "linux"))]
    let read = |name: &str| {
        let u = rustix::system::uname();
        let field = if name == "ostype" {
            u.sysname()
        } else {
            u.release()
        };
        Some(field.to_string_lossy().into_owned())
    };
    match (read("ostype"), read("osrelease")) {
        (Some(sysname), Some(release)) => {
            json!({"sysname": sysname, "release": release, "machine": std::env::consts::ARCH})
        }
        _ => Value::Null,
    }
}

fn environment(
    records: &[af_core::ledger::Record],
    files: &[(String, Found)],
    kit: Option<&Value>,
) -> Value {
    let mut allow = BTreeSet::new();
    for (path, found) in files {
        if let (true, Found::File(bytes)) = (path.starts_with("verify/"), found)
            && let Ok(receipt) = serde_json::from_slice::<Value>(bytes)
            && let Some(keys) = receipt.get("env_keys").and_then(Value::as_array)
        {
            for key in keys.iter().filter_map(Value::as_str) {
                if env_name(key) && secret_shaped(key).is_none() {
                    allow.insert(key.to_owned());
                }
            }
        }
    }
    let errors: Vec<u64> = records
        .iter()
        .filter(|r| r.kind == "provider.error")
        .map(|r| r.seq)
        .collect();
    json!({
        "os": os_info(),
        "landlock_abi": af_sandbox::probe().abi(),
        "kit_version": VERSION,
        "env_allowlist": allow,
        "provider_errors": errors,
        "host_registrations": kit.and_then(|k| k.get("host_registrations")).cloned(),
    })
}

fn json_bytes(value: &Value) -> Vec<u8> {
    let mut bytes = canonical(value);
    bytes.push(b'\n');
    bytes
}

// --- af export ------------------------------------------------------------------------------

/// The ledger bytes and the run files of one consistent read.
type Snapshot = (Vec<u8>, Vec<(String, Found)>);

fn snapshot(dir: &RunDir, run: &str) -> Result<Snapshot, (String, u8)> {
    let io = |what: &str, e: std::io::Error| (format!("cannot read {what} of run {run}: {e}"), 1);
    for _ in 0..SNAPSHOT_TRIES {
        let before = dir.read_ledger().map_err(|e| io("the ledger", e))?;
        if before.len() > LEDGER_MAX {
            return Err((
                format!(
                    "the ledger of run {run} is {} bytes — above the export cap of {LEDGER_MAX}; \
                     nothing written",
                    before.len()
                ),
                2,
            ));
        }
        let mut files = Vec::new();
        for sub in SUBDIRS {
            files.extend(
                dir.collect(sub, MAX_DEPTH, MEMBER_MAX)
                    .map_err(|e| io(sub, e))?,
            );
        }
        if dir.read_ledger().map_err(|e| io("the ledger", e))? == before {
            return Ok((before, files));
        }
    }
    Err((
        format!(
            "run {run} kept changing while it was read; nothing written — run `af export` again"
        ),
        1,
    ))
}

pub(crate) fn run(opts: &ExportOpts) -> Outcome {
    let run = opts.run.as_str();
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd).map_err(|e| (format!("{e}"), 2))?;
    let runtime = common.join("agent-flow");
    if let Some(replaced) = af_install::active::replaced(&runtime, run) {
        return Err((format!("run {run}: {}", replaced.detail(run)), 2));
    }
    let dir = RunDir::open(&common, run).map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            (format!("no such run: {run}"), 2)
        } else {
            (format!("cannot open run {run}: {e}"), 1)
        }
    })?;
    if af_install::status::lock_replaced(&runtime.join("runs").join(run)) {
        return Err((
            format!(
                "run {run}: its run lock was replaced; the run state behind it cannot be trusted \
                 (runtime_replaced) — end the run with `af abort --run {run}`"
            ),
            2,
        ));
    }
    let (ledger, files) = snapshot(&dir, run)?;
    let read = af_core::read(&ledger, run);
    let ended = crate::runsel::ended(&read.ledger.records);
    let out = check_out(&opts.out, &common, ended)?;
    let redact = opts.redact || opts.support;

    let copy = copy_ledger(&ledger, redact)?;
    let changed = copy.bytes != ledger;
    let state = match &read.error {
        _ if ledger.is_empty() => "missing",
        None => "valid",
        Some(ReadError::SchemaAhead { .. }) => "schema_ahead",
        Some(ReadError::Corrupt { .. }) => "corrupt",
    };
    let error_line = read.error.as_ref().map(|e| match e {
        ReadError::Corrupt { line, .. } | ReadError::SchemaAhead { line, .. } => *line,
    });
    let report = af_core::replay(&ledger, run, VERSION);
    let decisions = af_core::decisions_digest(&report);
    let replayable = !changed && state == "valid";

    // Members other than the manifest, and what was left out.
    let mut members: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    let mut left: BTreeMap<String, Value> = BTreeMap::new();
    let mut missing: BTreeMap<&str, &str> = BTreeMap::new();
    missing.insert(
        "integration_diff",
        "not exported by this kit (design §32.x feat/1b-export: deferred)",
    );
    missing.insert(
        "transcripts",
        "host-owned; --include-transcripts is not in this kit",
    );
    members.insert(LEDGER.to_owned(), copy.bytes);
    let mut generated: Vec<(String, Vec<u8>)> = Vec::new();
    if !redact {
        let mut value = serde_json::to_value(&report).expect("a report serialises");
        value["decisions_sha256"] = json!(decisions);
        generated.push((REPLAY.to_owned(), json_bytes(&value)));
    }
    if opts.support {
        let layout = af_install::target::leader_of(&common)
            .map(|leader| af_install::kitjson::Layout::new(&leader, &common));
        let kit = match layout.as_ref().map(af_install::kitjson::read) {
            Some(af_install::kitjson::Installed::Present(record)) => {
                Some(kit_projection(&record.value))
            }
            _ => None,
        };
        let env = environment(&read.ledger.records, &files, kit.as_ref());
        generated.push(("support/environment.json".to_owned(), json_bytes(&env)));
        match &kit {
            Some(kit) => generated.push(("support/kit.json".to_owned(), json_bytes(kit))),
            None => {
                missing.insert("kit_record", "the installation record could not be read");
            }
        }
        missing.insert("doctor", "not in this kit");
        missing.insert("fsck", "not in this kit");
        missing.insert(
            "spool",
            "not exported: command argv is in the ledger (evidence.command, redacted at the hook)",
        );
    }
    for (path, bytes) in generated {
        if file_secret(&path, &bytes) {
            left.insert(path.clone(), omitted(&path, "secret_shaped", None));
        } else {
            members.insert(path, bytes);
        }
    }
    let mut total: u64 = members.values().map(|b| b.len() as u64).sum();
    for (path, found) in &files {
        let Some(plain) = listed(path) else {
            continue;
        };
        if !plain {
            left.insert(path.clone(), omitted(path, "staging", None));
            continue;
        }
        let bytes = match found {
            Found::File(bytes) => bytes,
            Found::Symlink => {
                left.insert(path.clone(), omitted(path, "symlink", None));
                continue;
            }
            Found::NotRegular => {
                left.insert(path.clone(), omitted(path, "not_regular", None));
                continue;
            }
            Found::TooDeep => {
                left.insert(path.clone(), omitted(path, "too_deep", None));
                continue;
            }
            Found::TooLarge(size) => {
                let mut entry = omitted(path, "size_cap", None);
                entry["bytes"] = json!(size);
                left.insert(path.clone(), entry);
                continue;
            }
            Found::BadName => continue,
        };
        let top = path.split('/').next().unwrap_or("");
        if file_secret(path, bytes) {
            left.insert(path.clone(), omitted(path, "secret_shaped", None));
        } else if redact && FREE_TEXT_SUBDIRS.contains(&top) {
            left.insert(path.clone(), omitted(path, "free_text", Some(bytes)));
        } else if split_path(path).is_none() {
            left.insert(path.clone(), omitted(path, "path_too_long", Some(bytes)));
        } else if total + bytes.len() as u64 > TOTAL_MAX {
            left.insert(path.clone(), omitted(path, "size_cap", Some(bytes)));
        } else {
            total += bytes.len() as u64;
            members.insert(path.clone(), bytes.clone());
        }
    }

    let items: Vec<Value> = members
        .iter()
        .map(|(path, bytes)| json!({"path": path, "sha256": sha256_hex(bytes), "bytes": bytes.len()}))
        .collect();
    let missing: Vec<Value> = missing
        .iter()
        .map(|(item, reason)| json!({"item": item, "reason": reason}))
        .collect();
    let manifest = json!({
        "format": FORMAT,
        "version": 1,
        "run": run,
        "kit_version": VERSION,
        "mode": {"redact_identity": true, "redact_free_text": redact, "support": opts.support},
        "ledger": {
            "state": state,
            "records": read.ledger.records.len(),
            "sha256": sha256_hex(&ledger),
            "bytes": ledger.len(),
            "ended": ended,
            "error_line": error_line,
            "dropped_lines": copy.dropped,
        },
        "chain_root": read.ledger.tail_hash(),
        "redacted": changed,
        "chain_verified": !changed && state == "valid",
        "replay": {
            "replayable": replayable,
            "verdict": report.verdict,
            "records": report.records,
            "decisions_sha256": decisions,
            "llm_reproducible": false,
        },
        "items": items,
        "omitted": left.values().collect::<Vec<_>>(),
        "missing": missing,
        "redactions": {"free_text": copy.free_text, "identity": copy.identity},
    });
    let mut ordered = vec![(MANIFEST.to_owned(), json_bytes(&manifest))];
    let count = members.len();
    ordered.extend(members);
    let archive = ustar(&ordered);
    write_out(&out, &archive)?;
    Ok((
        line(&json!({
            "run": run,
            "out": opts.out,
            "sha256": sha256_hex(&archive),
            "bytes": archive.len(),
            "items": count,
            "omitted": left.len(),
            "redacted": changed,
            "replayable": replayable,
        })),
        0,
    ))
}

// --- af replay --export -----------------------------------------------------------------------

fn read_archive(path: &str) -> Result<Vec<u8>, (String, u8)> {
    let fail = |why: String| Err((format!("--export {path}: {why}"), 2));
    let file = match af_install::fsutil::open_nofollow(Path::new(path)) {
        Ok(file) => file,
        Err(e) => return fail(e.to_string()),
    };
    match file.metadata() {
        Ok(m) if m.is_file() && m.len() <= ARCHIVE_READ_MAX => {}
        Ok(m) if m.is_file() => return fail(format!("larger than {ARCHIVE_READ_MAX} bytes")),
        _ => return fail("not a regular file".to_owned()),
    }
    let mut bytes = Vec::new();
    if let Err(e) = file.take(ARCHIVE_READ_MAX + 1).read_to_end(&mut bytes) {
        return fail(e.to_string());
    }
    Ok(bytes)
}

/// `af replay --export <file>`: check the archive against its manifest and
/// replay its ledger (§32.x `af replay`와의 관계). Writes nothing.
pub(crate) fn replay_export(path: &str) -> Outcome {
    let bytes = read_archive(path)?;
    let bad = |why: String| (format!("--export {path}: {why}"), 2);
    let members: BTreeMap<String, Vec<u8>> = untar(&bytes).map_err(bad)?.into_iter().collect();
    let manifest: Value = members
        .get(MANIFEST)
        .and_then(|m| serde_json::from_slice(m).ok())
        .ok_or_else(|| bad("no readable manifest.json".to_owned()))?;
    if manifest["format"] != FORMAT || manifest["version"] != 1 {
        return Err(bad("not an af export (format/version)".to_owned()));
    }
    let items = manifest["items"]
        .as_array()
        .ok_or_else(|| bad("manifest.json has no items".to_owned()))?;
    let mut listed = BTreeSet::new();
    for item in items {
        let name = item["path"].as_str().unwrap_or("");
        let data = members
            .get(name)
            .ok_or_else(|| bad(format!("member {name} of the manifest is missing")))?;
        if item["sha256"].as_str() != Some(sha256_hex(data).as_str())
            || item["bytes"].as_u64() != Some(data.len() as u64)
        {
            return Err(bad(format!("member {name} does not match the manifest")));
        }
        listed.insert(name.to_owned());
    }
    if let Some(extra) = members
        .keys()
        .find(|k| k.as_str() != MANIFEST && !listed.contains(k.as_str()))
    {
        return Err(bad(format!("member {extra} is not in the manifest")));
    }
    let run = manifest["run"]
        .as_str()
        .filter(|r| crate::is_uuidv7(r))
        .ok_or_else(|| bad("manifest.json names no run".to_owned()))?;
    let expected = manifest["replay"]["decisions_sha256"]
        .as_str()
        .unwrap_or("")
        .to_owned();
    if manifest["replay"]["replayable"] != true {
        let reason = if manifest["redacted"] == true {
            "redacted"
        } else {
            "ledger_not_replayable"
        };
        return Ok((
            line(
                &json!({"run": run, "verdict": "unverifiable", "reason": reason,
                         "decisions_sha256": expected}),
            ),
            2,
        ));
    }
    let ledger = members
        .get(LEDGER)
        .ok_or_else(|| bad(format!("no {LEDGER} member")))?;
    let report = af_core::replay(ledger, run, VERSION);
    let digest = af_core::decisions_digest(&report);
    let mut matches = digest == expected;
    if let Some(recorded) = members.get(REPLAY) {
        let recorded: Value =
            serde_json::from_slice(recorded).map_err(|_| bad(format!("{REPLAY} is not JSON")))?;
        matches &= recorded["decisions_sha256"].as_str() == Some(digest.as_str());
    }
    let code = match report.verdict {
        af_core::Verdict::Unverifiable => 2,
        af_core::Verdict::Reproduced if matches => 0,
        _ => 1,
    };
    let mut value = serde_json::to_value(&report).expect("a report serialises");
    value["decisions_sha256"] = json!(digest);
    value["export_match"] = json!(matches);
    Ok((line(&value), code))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ustar_round_trips_and_long_paths_use_the_prefix() {
        let long = format!("render/{}/{}", "d".repeat(90), "f".repeat(90));
        let members = vec![
            ("manifest.json".to_owned(), b"{}\n".to_vec()),
            (long.clone(), vec![7u8; 1000]),
        ];
        let bytes = ustar(&members);
        assert_eq!(bytes.len() % RECORD, 0);
        assert_eq!(untar(&bytes).unwrap(), members);
        assert!(split_path(&format!("{}/{}", "p".repeat(200), "n")).is_none());
        let mut broken = bytes.clone();
        broken[10] ^= 1;
        assert!(untar(&broken).is_err());
    }

    #[test]
    fn listed_names_are_plain_and_never_secret_shaped() {
        assert_eq!(listed("render/i3-1.md"), Some(true));
        assert_eq!(listed("render/.i3-1.md.tmp-12"), Some(false));
        assert_eq!(listed("render/a b"), None);
        assert_eq!(
            listed("render/ghp_abcdefghijklmnopqrstuvwxyz0123456789"),
            None
        );
    }

    #[test]
    fn escapes_decode_with_lone_surrogates_and_invalid_escapes_kept() {
        assert_eq!(decode_escapes(r"\u0067hp_x"), "ghp_x");
        assert_eq!(decode_escapes(r"\x67hp_x"), "ghp_x");
        assert_eq!(decode_escapes(r"\U00000067hp_x"), "ghp_x");
        assert_eq!(decode_escapes(r"\U0001F600"), "\u{1F600}");
        assert_eq!(
            decode_escapes(r"\UFFFFFFFF \U0000D800"),
            "\u{FFFD} \u{FFFD}"
        );
        assert_eq!(decode_escapes(r"a\ud800b"), "a\u{FFFD}b");
        assert_eq!(decode_escapes(r"a\udc00b"), "a\u{FFFD}b");
        assert_eq!(decode_escapes(r"\ud83d\ude00"), "\u{1F600}");
        assert_eq!(decode_escapes(r"\ud800\u0041"), "\u{FFFD}A");
        assert_eq!(
            decode_escapes(r#"say \"hi\" \'x\' \\ \/ \n\t"#),
            "say \"hi\" 'x' \\ / \n\t"
        );
        assert_eq!(decode_escapes(r"\\u0067"), r"\u0067");
        assert_eq!(
            decode_escapes(r"\q \u12 \u12zz \x6 \xzz \U1234 end\"),
            r"\q \u12 \u12zz \x6 \xzz \U1234 end\"
        );
        assert!(decoded_secret(
            r"{\u0067hp_abcdefghijklmnopqrstuvwxyz0123456789 \ud800"
        ));
        assert!(!decoded_secret(
            r#"{"k": "\ud800 harmless caf\u00e9 \x41"}"#
        ));
    }

    /// The character-vector decoder this one replaced (a `Vec<char>` of the
    /// whole text), kept as the reference the streaming one must equal.
    fn decode_escapes_reference(text: &str) -> String {
        fn hex(chars: &[char], n: usize) -> Option<u32> {
            let digits = chars.get(..n)?;
            digits
                .iter()
                .try_fold(0u32, |v, c| Some(v.checked_mul(16)? + c.to_digit(16)?))
        }
        let chars: Vec<char> = text.chars().collect();
        let mut out = String::with_capacity(text.len());
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            i += 1;
            if c != '\\' {
                out.push(c);
                continue;
            }
            let Some(&e) = chars.get(i) else {
                out.push(c);
                break;
            };
            let simple = match e {
                'n' => Some('\n'),
                't' => Some('\t'),
                'r' => Some('\r'),
                'b' => Some('\u{8}'),
                'f' => Some('\u{c}'),
                '"' | '\'' | '\\' | '/' => Some(e),
                _ => None,
            };
            if let Some(ch) = simple {
                out.push(ch);
                i += 1;
            } else if e == 'u'
                && let Some(unit) = hex(&chars[i + 1..], 4)
            {
                i += 5;
                let low = |at: usize| match (chars.get(at), chars.get(at + 1)) {
                    (Some('\\'), Some('u')) => {
                        hex(chars.get(at + 2..)?, 4).filter(|u| (0xDC00..0xE000).contains(u))
                    }
                    _ => None,
                };
                let ch = match unit {
                    0xD800..=0xDBFF => match low(i) {
                        Some(l) => {
                            i += 6;
                            char::from_u32(0x10000 + ((unit - 0xD800) << 10) + (l - 0xDC00))
                        }
                        None => None,
                    },
                    0xDC00..=0xDFFF => None,
                    _ => char::from_u32(unit),
                };
                out.push(ch.unwrap_or('\u{FFFD}'));
            } else if e == 'U'
                && let Some(code) = hex(&chars[i + 1..], 8)
            {
                i += 9;
                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            } else if e == 'x'
                && let Some(code) = hex(&chars[i + 1..], 2)
            {
                i += 3;
                out.push(char::from_u32(code).unwrap_or('\u{FFFD}'));
            } else {
                out.push(c);
            }
        }
        out
    }

    #[test]
    fn the_streaming_decoder_equals_the_character_vector_one() {
        let pieces = [
            "\\",
            "\\u",
            "\\U",
            "\\x",
            "u",
            "0067",
            "d800",
            "dc00",
            "d83d",
            "de00",
            "00",
            "zz",
            "D800",
            "\\n",
            "\\\"",
            "q",
            "é",
            "\u{1F600}",
            " ",
            "\n",
            "\"",
            "'",
            "/",
            "1F600",
            "FFFFFFFF",
            "6",
            "g",
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        for _ in 0..30_000 {
            let mut text = String::new();
            for _ in 0..10 {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                text.push_str(pieces[(state >> 33) as usize % pieces.len()]);
            }
            assert_eq!(
                decode_escapes(&text),
                decode_escapes_reference(&text),
                "{text:?}"
            );
        }
        // A backslash before a multi-byte character keeps both.
        assert_eq!(decode_escapes("\\é\\\u{1F600}"), "\\é\\\u{1F600}");
    }

    #[test]
    fn string_literals_are_found_lexically_and_checked_one_by_one() {
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        // The header word is glued to JSON punctuation in the whole text.
        let text = format!(r#"{{"k":"{bearer}"}}"#);
        assert!(secret_shaped(&text).is_none());
        assert!(literal_secret(&text, false));
        // The word is itself spelled with an escape.
        assert!(literal_secret(
            r#"{"k":"\u0042earer Q9v3LmW2pR7xTz5KaB8c"}"#,
            false
        ));
        // A literal after an escaped quote, a key literal, an unterminated one.
        assert!(literal_secret(
            &format!(r#"{{"a\"b":"x","{bearer}":1}}"#),
            false
        ));
        assert!(literal_secret(&format!(r#"["x", "{bearer}"#), false));
        // Harmless literals, and a word split across two literals.
        assert!(!literal_secret(
            r#"{"Bearer":"Q9v3LmW2pR7xTz5KaB8c"}"#,
            false
        ));
        assert!(!literal_secret(r#"{"a": "b\\", "c": "d"}"#, false));
        assert!(!literal_secret("no quotes at all", false));
        assert!(!literal_secret("", false));
    }

    #[test]
    fn the_lenient_scan_follows_comments_and_both_quote_kinds() {
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        // Each of the four pieces, on its own.
        for text in [
            format!(r#"{{"k":"{bearer}"}}"#),
            format!("{{k:'{bearer}'}}"),
            format!("{{}} // {bearer}"),
            format!("{{}} //{bearer}"),
            format!("{{}} /*{bearer}*/"),
            format!("/*\n{bearer}\n*/"),
            // Escapes decode inside a single-quoted string too.
            "{k:'\\u0042earer Q9v3LmW2pR7xTz5KaB8c'}".to_string(),
            // A quote of the other kind or in a comment opens nothing.
            format!("// \"\n{{\"k\":\"{bearer}\"}} // \""),
            format!("// \"\n{{\"k\":\"{bearer}\"}}"),
            format!("// '\n{{k:'{bearer}'}}"),
            format!("/* \" ' */{{\"k\":\"{bearer}\"}}"),
            format!("{{a:'\"',k:\"{bearer}\"}}"),
            format!("{{a:\"'\",k:'{bearer}'}}"),
            format!("{{a:'it\\'s',k:'{bearer}'}}"),
            format!("{{\"a\\\"\":1,\"k\":\"{bearer}\"}}"),
            // A comment ends at U+2028 / U+2029 / `\r` as well as `\n`.
            format!("// \"\u{2028}{{\"k\":\"{bearer}\"}}"),
            format!("// \"\u{2029}{{\"k\":\"{bearer}\"}}"),
            format!("// \"\r{{\"k\":\"{bearer}\"}}"),
            // Open at the end: ambiguous, fail-closed.
            "/* never closed".to_string(),
            "/*/ not closed by its own slash".to_string(),
            "{\"k\": \"never closed".to_string(),
            "{k: 'never closed".to_string(),
            "{k: 'ends with a backslash\\".to_string(),
        ] {
            assert!(literal_secret(&text, true), "{text:?}");
        }
        // Harmless: quotes everywhere, a comment marker inside a string.
        for text in [
            "",
            "{}",
            "// \"\n{\"k\":\"v\"}",
            "/* \" ' */ {\"k\":\"v\"} // '",
            "{note:'\"',k:\"v\"}",
            "{\"a\":\"//x\",\"b\":\"/*y\"}",
            "{\"Bearer\":\"Q9v3LmW2pR7xTz5KaB8c\"}",
            "/**/{k:1}/***/",
            "// first\n// second",
            "// no final newline",
        ] {
            assert!(!literal_secret(text, true), "{text:?}");
        }
        // On valid JSON the lenient scan and the double-quote scan agree.
        for text in [
            r#"{"a":"it's","b":["x","y\"z"],"c":{"d":"//e","f":"/*g*/"}}"#,
            r#"{"a":"Bearer Q9v3LmW2pR7xTz5KaB8c"}"#,
            r#"["a'b","c\\","d"]"#,
            r#"{"k":"\u0042earer Q9v3LmW2pR7xTz5KaB8c"}"#,
            r#"{"n": 1, "t": true, "z": null}"#,
        ] {
            assert_eq!(
                literal_secret(text, true),
                literal_secret(text, false),
                "{text}"
            );
        }
    }

    #[test]
    fn duplicate_keys_are_found_per_object_after_decoding() {
        for dup in [
            r#"{"a":1,"a":2}"#,
            r#"{"a":1,"\u0061":2}"#,
            r#"{"\ud800":1,"\ud801":2}"#,
            r#"{"o":{"k":1,"k":2}}"#,
            r#"[{"k":1},{"j":1,"k":2,"k":3}]"#,
            r#"{"a":[1,2],"b":{"c":"d"},"a":3}"#,
        ] {
            assert!(has_duplicate_key(dup), "{dup}");
        }
        for fine in [
            r#"{"a":1,"b":2}"#,
            r#"{"a":{"k":1},"b":{"k":2}}"#,
            r#"[{"k":1},{"k":2}]"#,
            r#"{"a":"a","b":"a"}"#,
            r#"{"s":"q \" {x,x} \\","t":["a","a"]}"#,
            r#"{"a":{"k":1},"k":2}"#,
            r#"{}"#,
            "",
        ] {
            assert!(!has_duplicate_key(fine), "{fine}");
        }
    }

    #[test]
    fn json_context_secrets_and_duplicate_keys_exclude_the_file() {
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        // cx-exp2: the repaired keys collide, the parse keeps only "ok".
        let collide = format!(r#"{{"\ud800":"{bearer}","\ud801":"ok"}}"#);
        assert!(secret_shaped(&collide).is_none());
        assert!(!decoded_secret(&collide));
        assert!(file_secret("a.json", collide.as_bytes()));
        let dup = format!(r#"{{"a":"{bearer}","a":"ok"}}"#);
        assert!(file_secret("a.json", dup.as_bytes()));
        assert!(file_secret("a.jsonl", format!("{dup}\n").as_bytes()));
        // Not parsed at all: only the per-literal check sees it.
        let comment = format!("// c\n{{\"k\":\"{bearer}\"}}");
        assert!(file_secret("a.jsonc", comment.as_bytes()));
        assert!(file_secret("A.JSON5", comment.as_bytes()));
        assert!(file_secret(
            "a.json",
            format!(r#"{{"k":"{bearer}",}}"#).as_bytes()
        ));
        // The same literal in a file of another kind is not a literal check.
        assert!(!file_secret("a.txt", comment.as_bytes()));
        // Fail-closed by design: duplicate keys with harmless values.
        assert!(file_secret("a.json", br#"{"a":"x","a":"y"}"#));
        assert!(file_secret("a.jsonl", b"{\"a\":1}\n{\"b\":1,\"b\":2}\n"));
        assert!(!file_secret("a.txt", br#"{"a":"x","a":"y"}"#));
        // Control: no duplicates, harmless values.
        assert!(!file_secret(
            "a.json",
            br#"{"a":{"k":1},"b":{"k":2},"l":[{"k":1},{"k":2}]}"#
        ));
        assert!(!file_secret("a.jsonl", b"{\"a\":1}\n{\"a\":2}\n"));
    }

    #[test]
    fn a_quote_inside_a_comment_or_a_single_quoted_string_hides_no_literal() {
        // cx-exp3: a `"` in a comment or in a single-quoted string paired with
        // the wrong quote, the Bearer literal was never seen on its own.
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        let object = format!(r#"{{"k":"{bearer}"}}"#);
        let mut missed = Vec::new();
        for (path, text) in [
            ("a.jsonc", format!("// \"\n{object}\n")),
            ("A.JSONC", format!("// \"\n{object}\n")),
            ("a.jsonc", format!("/* \" */\n{object}\n")),
            // Two stray quotes pair with each other and leave the value
            // outside every pair.
            ("a.jsonc", format!("// \"\n{object} // \"\n")),
            ("a.jsonc", format!("/* \" */\n{object} /* \" */\n")),
            ("a.json5", format!("{{note:'\"',k:\"{bearer}\"}}\n")),
            ("a.json5", format!("{{k:'{bearer}'}}\n")),
            ("a.jsonc", format!("{{\"k\":1}} // {bearer}\n")),
            ("a.jsonc", format!("{{\"k\":1}} /*{bearer}*/\n")),
            // Unterminated comment or string: the state is ambiguous.
            ("a.jsonc", format!("/* \"\n{object}\n")),
            ("a.json5", format!("{{k:'{bearer}")),
        ] {
            if !file_secret(path, text.as_bytes()) {
                missed.push(format!("{path}: {text:?}"));
            }
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped: {missed:#?}"
        );
        // Harmless comments and strings holding quotes stay exportable.
        for (path, text) in [
            (
                "a.jsonc",
                "// say \"hi\"\n/* it's \" */\n{\"a\": \"x\" /* \" */, \"b\": \"y\"} // \"\n",
            ),
            ("a.json5", "{note:'\"', k:\"ok\", 'q':'it\\'s'}\n"),
            (
                "a.jsonc",
                "{\"a\": \"//not a comment\", \"b\": \"/* nor this\"}\n",
            ),
        ] {
            assert!(!file_secret(path, text.as_bytes()), "{path}: {text:?}");
        }
    }

    #[test]
    fn json_and_jsonl_with_comments_are_scanned_by_the_lenient_state_machine_too() {
        // cx-exp4: comments make the file invalid JSON, so neither the
        // document nor a line parses, and a `"` in a comment desynchronised
        // the double-quote-only scan. `.json` and `.jsonl` run the lenient
        // state machine in addition; either scan finding a piece excludes.
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        let object = format!(r#"{{"k":"{bearer}"}}"#);
        let mut missed = Vec::new();
        for path in ["a.json", "A.JSON", "a.jsonl", "A.JSONL"] {
            for text in [
                // The counter-example: the trailing `// "` pairs with the
                // leading one and the second line does not parse either.
                format!("// \"\n{object} // \"\n"),
                format!("// \"\n{object} // \""),
                format!("/* \" */\n{object} /* \" */\n"),
                format!("// \"\n{object}\n"),
                format!("{{k:'{bearer}'}}\n"),
                format!("{{\"k\":1}} // {bearer}\n"),
                format!("{{\"k\":1}} /*{bearer}*/\n"),
                format!("{{note:'\"',k:\"{bearer}\"}}\n"),
            ] {
                if !file_secret(path, text.as_bytes()) {
                    missed.push(format!("{path}: {text:?}"));
                }
            }
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped: {missed:#?}"
        );
        // Control: valid JSON with comment markers and quote characters
        // inside strings is not a comment and stays exportable.
        for (path, text) in [
            (
                "a.json",
                r#"{"url":"https://x.example/a//b","glob":"src/**/*.rs","c":"/* not a comment */","d":"it's","e":"say \"hi\" // no"}"#,
            ),
            (
                "a.json",
                "{\n  \"homepage\": \"https://example.com/path?q=1\",\n  \"open\": \"/*\",\n  \"close\": \"*/\",\n  \"slashes\": \"//\",\n  \"apos\": \"'\"\n}\n",
            ),
            (
                "a.jsonl",
                "{\"u\":\"https://x\"}\n{\"g\":\"/*\",\"h\":\"//\"}\n{\"q\":\"'\"}\n",
            ),
        ] {
            assert!(!file_secret(path, text.as_bytes()), "{path}: {text:?}");
        }
    }

    #[test]
    fn the_lenient_scan_and_the_double_quote_scan_agree_on_valid_json() {
        // Generated valid documents: strings with quotes, apostrophes,
        // backslashes, `//`, `/*`, URLs and (sometimes) a secret, serialised
        // by serde_json. Neither scan may judge them differently, so the
        // added lenient scan makes no new false positive on a valid file.
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        let fragments = [
            "plain",
            "https://example.com/a//b",
            "/*",
            "*/",
            "//",
            "it's",
            "say \"hi\"",
            "back\\slash",
            "tab\there",
            "\u{e9}\u{1F600}",
            "'",
            "\"",
            "\\",
            "ghp_short",
            bearer,
            "Authorization: Bearer",
        ];
        let mut state: u64 = 0xD1B5_4A32_D192_ED03;
        let mut next = |n: usize| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as usize % n
        };
        let mut secret_seen = 0;
        let mut clean_seen = 0;
        for _ in 0..4000 {
            let mut items = Vec::new();
            for _ in 0..1 + next(5) {
                let mut s = String::new();
                for _ in 0..1 + next(3) {
                    s.push_str(fragments[next(fragments.len())]);
                    if next(2) == 0 {
                        s.push(' ');
                    }
                }
                items.push(s);
            }
            let value = serde_json::json!({"k": items[0], "list": items, "n": {"s": items[items.len() - 1]}});
            for text in [
                serde_json::to_string(&value).unwrap(),
                serde_json::to_string_pretty(&value).unwrap(),
            ] {
                let strict = literal_secret(&text, false);
                assert_eq!(strict, lenient_secret(&text), "{text}");
                if strict {
                    secret_seen += 1;
                } else {
                    clean_seen += 1;
                }
            }
        }
        // Both verdicts were exercised.
        assert!(
            secret_seen > 500 && clean_seen > 500,
            "{secret_seen} {clean_seen}"
        );
    }

    #[test]
    fn a_header_word_at_a_line_end_before_a_plain_word_is_a_known_false_positive() {
        // Known false positive, fail-closed by design: the whole-text check
        // reads `examples` as the value of `Basic`. Pinned so a change in
        // either direction shows up here.
        assert!(file_secret("notes.md", b"# Notes\n\nBasic\nexamples\n"));
        assert!(!file_secret("notes.md", b"# Notes\n\nBasic\nexample\n"));
    }

    #[test]
    fn a_long_assignment_chain_is_judged_in_linear_time() {
        // `a=a=a=…` has no value terminator. `secret_shaped` used to search
        // each `=`'s value end to the end of the word (Θ(m²)); decoding
        // exposes the same text spelled `a\x3da\x3d…` and a whole-text check
        // runs it as one word. Wall time only (af-core is no_std): a
        // quadratic pass over 256 KiB takes minutes in debug, this takes
        // milliseconds.
        let started = std::time::Instant::now();
        let chain = "a=".repeat(128 << 10);
        assert!(secret_shaped(&chain).is_none());
        assert!(!file_secret("chain.txt", chain.as_bytes()));
        let escaped = "a\\x3d".repeat(64 << 10);
        assert!(!file_secret("chain-escaped.txt", escaped.as_bytes()));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_long_run_of_jwt_candidates_is_judged_in_linear_time() {
        // `eyJ_eyJ_…` is one run of 256 KiB holding 64 Ki candidates, each of
        // which used to read the rest of the run (Θ(n²), minutes in debug).
        // Wall time only, with a generous bound. This guards the JWT rule of
        // `secret_shaped`; it is not a measurement of `file_secret` on every
        // input shape.
        let started = std::time::Instant::now();
        let run = "eyJ_".repeat(64 << 10);
        assert!(secret_shaped(&run).is_none());
        let dotted = "eyJ_eyJ_eyJ_.".repeat(20 << 10);
        assert!(secret_shaped(&dotted).is_some());
        let tail_misses = format!("{}.", "eyJ_".repeat(32 << 10)).repeat(2);
        assert!(secret_shaped(&tail_misses).is_none());
        assert!(!file_secret("run.txt", run.as_bytes()));
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn a_file_is_judged_on_its_text_not_on_how_a_format_parses() {
        let token = "ghp_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
        let escaped = token.replacen('g', r"\u0067", 1);
        // Two keys collapse to U+FFFD after repair and one duplicate key: the
        // parse keeps only "ok", the escaped value must still be caught.
        let collide = format!(r#"{{"\ud800": "{escaped}", "\ud801": "ok"}}"#);
        assert!(file_secret("a.json", collide.as_bytes()));
        let dup = format!(r#"{{"a": "{escaped}", "a": "ok"}}"#);
        assert!(file_secret("a.json", dup.as_bytes()));
        for (path, text) in [
            ("a.yaml", format!("k: \"{escaped}\"\n")),
            (
                "a.yaml",
                format!("k: \"{}\"\n", token.replacen('g', r"\x67", 1)),
            ),
            ("a.toml", format!("k = \"{escaped}\"\n")),
            ("a.js", format!("const k = '{escaped}';\n")),
            ("A.JSON", format!("{{\"k\": \"{escaped}\"}}\n")),
            ("a.jsonc", format!("// c\n{{\"k\": \"{escaped}\"}}\n")),
            ("a.json5", format!("{{k: '{escaped}'}}\n")),
        ] {
            assert!(file_secret(path, text.as_bytes()), "{path}: {text}");
        }
        // The value alone on its line is not secret-shaped; with the word
        // before it, in the raw text or behind an escaped newline, it is.
        let value = "Q9v3LmW2pR7xTz5KaB8c";
        assert!(secret_shaped(value).is_none());
        assert!(file_secret(
            "a.md",
            format!("Authorization: Bearer\n{value}\n").as_bytes()
        ));
        assert!(file_secret(
            "a.json",
            format!(r#"{{"c": "Authorization: Bearer\n{value}"}}"#).as_bytes()
        ));
        // Harmless escapes stay exportable.
        assert!(!file_secret(
            "a.json",
            br#"{"n": "caf\u00e9", "t": "line\nbreak", "l": "\ud800"}"#
        ));
    }

    #[test]
    fn json_fragments_in_comment_bodies_and_backtick_strings_hide_no_context_secret() {
        // cx-exp5: a JSON fragment inside a comment body, or in a backtick
        // string, keeps `Bearer` glued to a quote, so no scan sees a word
        // before the value; the double-quote scan pairs the quotes wrongly and
        // the file does not parse. Checked on a punctuation-normalised copy.
        let bearer = "Bearer Q9v3LmW2pR7xTz5KaB8c";
        let object = format!(r#"{{"k":"{bearer}"}}"#);
        let texts = [
            // A comment holding the object, behind a stray-quote comment.
            format!("// \"\n// {object} // \"\n"),
            format!("// \"\n// {object} // \""),
            // A closed block comment whose quotes pair around the object.
            format!("/* \"{object}\" */\n"),
            format!("{{\"a\":1}} /* \"{object}\" */\n"),
            // Backtick strings (no backtick state in the lexers).
            format!("{{k:`{bearer}`}}\n"),
            format!("{{\"k\":`{bearer}`}}\n"),
            // The same behind an escaped quote and a line comment.
            "// \\\"\n// {\"k\":\"\\u0042earer Q9v3LmW2pR7xTz5KaB8c\"} // \"\n".to_owned(),
        ];
        let mut missed = Vec::new();
        for path in [
            "a.json", "A.JSON", "a.jsonc", "A.JsonC", "a.json5", "a.jsonl", "A.JSONL",
        ] {
            for bom in ["", "\u{feff}"] {
                for text in &texts {
                    let text = format!("{bom}{text}");
                    if !file_secret(path, text.as_bytes()) {
                        missed.push(format!("{path}: {text:?}"));
                    }
                }
            }
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped: {missed:#?}"
        );
    }

    #[test]
    fn harmless_json_fragments_in_comments_and_backticks_stay_exportable() {
        // Control for cx-exp5: the same shapes without a secret-looking word
        // pair are not excluded, with or without a BOM.
        let mut kept = Vec::new();
        for path in ["a.json", "a.jsonc", "A.JSON5", "a.jsonl"] {
            for bom in ["", "\u{feff}"] {
                for text in [
                    "// \"\n// {\"k\":\"v\"} // \"\n{\"a\":1}\n",
                    "/* \"{\"k\":\"v\"}\" */\n{\"a\":1}\n",
                    "{\"a\":1} // {\"mode\": \"strict\", \"list\": [1, 2]}\n",
                    "{k:`plain text`}\n",
                    "// see https://example.com/a//b; use {\"x\": 1}\n{\"a\":\"b\"}\n",
                ] {
                    let text = format!("{bom}{text}");
                    if file_secret(path, text.as_bytes()) {
                        kept.push(format!("{path}: {text:?}"));
                    }
                }
            }
        }
        assert!(kept.is_empty(), "excluded although harmless: {kept:#?}");
    }

    #[test]
    fn a_comment_marker_inside_a_token_hides_no_context_secret() {
        // cx-exp6: `/` is a legal token character, so `//` inside a header
        // value is part of the value. Blanking the marker (check 4b-1) cuts
        // `Q9v3//LmW2pR7xTz5KaB8c` into `Q9v3` and the rest, and the piece
        // after `Bearer` is then too short; check 4b-2 keeps the marker.
        let object = |value: &str, word: &str| format!(r#"{{"k":"{word} {value}"}}"#);
        let mut texts = Vec::new();
        for (word, value) in [
            ("Bearer", "Q9v3//LmW2pR7xTz5KaB8c"),
            ("Bearer", "Q9v3//LmW2pR7xTz5KaB8c//Zx"),
            ("bearer", "Q9//v3LmW2pR7xTz5KaB8c"),
            ("Basic", "dXNlcjpwYXNz//c2VjcmV0"),
            ("BASIC", "dXN//lcjpwYXNzc2VjcmV0"),
        ] {
            let object = object(value, word);
            texts.push(format!("/* \"{object}\" */\n"));
            texts.push(format!("// \"\n// {object} // \"\n"));
            texts.push(format!("{{\"a\":1}} /* \"{object}\" */\n"));
            texts.push(format!("{{k:`{word} {value}`}}\n"));
            texts.push(format!("{object}\n"));
        }
        // The word before the value on the previous line.
        texts.push("/* \"{\"k\":\"Bearer\n Q9v3//LmW2pR7xTz5KaB8c\"}\" */\n".to_owned());
        // A literal `/*` or `*/` glued to a value of 8 or more leading token
        // characters is still seen: check 4b-1 blanks the marker.
        texts.push("/* \"{\"k\":\"Bearer Q9v3LmW2pR7/*xTz5KaB8c\"}\" */\n".to_owned());
        texts.push("// \"\n// {\"k\":\"Bearer Q9v3LmW2pR7*/xTz5KaB8c\"} // \"\n".to_owned());
        let mut missed = Vec::new();
        for path in [
            "a.json", "A.JSON", "a.jsonc", "A.JsonC", "a.json5", "a.jsonl", "A.JSONL",
        ] {
            for bom in ["", "\u{feff}"] {
                for text in &texts {
                    let text = format!("{bom}{text}");
                    if !file_secret(path, text.as_bytes()) {
                        missed.push(format!("{path}: {text:?}"));
                    }
                }
            }
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped: {missed:#?}"
        );
    }

    #[test]
    fn a_comment_marker_glued_to_a_known_token_or_inside_one_is_judged_by_the_token_rules() {
        // `ghp_` bodies are `[A-Za-z0-9]` (30 or more): a `//` or `/*` inside
        // the body ends the token, so a body cut short by the marker is not a
        // token by the rule (a control, pinned so a rule change shows up
        // here), while a marker AFTER 30 body characters, or glued in front
        // of the prefix, leaves a token. A JWT run is `[A-Za-z0-9_-]` joined
        // by `.`, so `//` inside a run is not a JWT either.
        let ghp = format!("ghp_{}", "A".repeat(36));
        let cut_ghp = format!("ghp_{}//{}", "A".repeat(15), "A".repeat(21));
        let cut_ghp2 = format!("ghp_{}/*{}", "A".repeat(15), "A".repeat(21));
        let jwt = "eyJAAAAAAAAAA.BBBBBBBBBB.CCCCCCCCCC";
        let cut_jwt = "eyJAAAAA//AAAA.BBBBBBBBBB.CCCCCCCCCC";
        let cut_jwt2 = "eyJAAAAAAAAAA.BBBBB/*BBBBB.CCCCCCCCCC";
        assert!(secret_shaped(&cut_ghp).is_none());
        assert!(secret_shaped(&cut_ghp2).is_none());
        assert!(secret_shaped(cut_jwt).is_none());
        assert!(secret_shaped(cut_jwt2).is_none());
        // `*` is no token character: a Bearer value holding `/*` is not
        // credential-shaped by `secret_shaped` either, with or without the
        // `Bearer` word before it.
        assert!(secret_shaped("Bearer Q9v3/*LmW2pR7xTz5KaB8c").is_none());
        assert!(secret_shaped("Bearer Q9v3*/LmW2pR7xTz5KaB8c").is_none());
        for path in ["a.json", "a.jsonc", "a.json5", "a.jsonl"] {
            for text in [
                format!("/* \"{{\"k\":\"{cut_ghp}\"}}\" */\n"),
                format!("/* \"{{\"k\":\"{cut_ghp2}\"}}\" */\n"),
                format!("// {{\"k\":\"{cut_jwt}\"}}\n"),
                format!("// {{\"k\":\"{cut_jwt2}\"}}\n"),
                "/* \"{\"k\":\"Bearer Q9v3/*LmW2pR7xTz5KaB8c\"}\" */\n".to_owned(),
                "// {\"k\":\"Bearer Q9v3*/LmW2pR7xTz5KaB8c\"}\n".to_owned(),
            ] {
                assert!(
                    !file_secret(path, text.as_bytes()),
                    "control excluded: {path}: {text:?}"
                );
            }
            for text in [
                format!("/* \"{{\"k\":\"{ghp}//x\"}}\" */\n"),
                format!("// {{\"k\":\"{ghp}/*x\"}}\n"),
                format!("/*{ghp}*/\n"),
                format!("//{ghp}\n"),
                format!("/* \"{{\"k\":\"{jwt}//x\"}}\" */\n"),
                format!("/*{jwt}*/\n"),
            ] {
                assert!(
                    file_secret(path, text.as_bytes()),
                    "token not excluded: {path}: {text:?}"
                );
            }
        }
    }

    /// One kind of secret-shaped text for the 4b-3 grid: `text`, the same with
    /// a `//` inside its value (`slashed`), and whether a comment marker glued
    /// to it can hide it from the raw checks and from 4b-1/4b-2 (`hidden`) or
    /// the raw rules see it whatever is glued to it (a control).
    struct GridKind {
        name: &'static str,
        text: String,
        slashed: String,
        hidden: bool,
    }

    fn grid_kinds() -> Vec<GridKind> {
        let mut kinds = Vec::new();
        let mut hiding = |name, text: &str, slashed: &str| {
            kinds.push(GridKind {
                name,
                text: text.to_owned(),
                slashed: slashed.to_owned(),
                hidden: true,
            });
        };
        // Context words: `/` is a legal value character, so `//` inside the
        // value is part of it; the first piece before it is shorter than the
        // 8 characters the value needs, so cutting at `//` loses it.
        hiding(
            "bearer",
            "Bearer Q9v3LmW2pR7xTz5KaB8c",
            "Bearer Q9v3//LmW2pR7xTz5KaB8c",
        );
        hiding(
            "bearer_lower",
            "bearer Q9v3LmW2pR7xTz5KaB8c",
            "bearer Q9//v3LmW2pR7xTz5KaB8c",
        );
        hiding(
            "basic",
            "Basic dXNlcjpwYXNzc2VjcmV0",
            "Basic dXN//lcjpwYXNzc2VjcmV0",
        );
        hiding(
            "basic_upper",
            "BASIC dXNlcjpwYXNzc2VjcmV0",
            "BASIC dXN//lcjpwYXNzc2VjcmV0",
        );
        hiding(
            "authorization",
            "Authorization: Zk3mNp7xTz5",
            "Authorization: Zk3//mNp7xTz5",
        );
        hiding(
            "authorization_lower",
            "authorization: Zk3mNp7xTz5",
            "authorization: Zk3//mNp7xTz5",
        );
        hiding(
            "authorization_bearer",
            "Authorization: Bearer Q9v3LmW2pR7xTz5KaB8c",
            "Authorization: Bearer Q9v3//LmW2pR7xTz5KaB8c",
        );
        hiding(
            "authorization_basic",
            "Authorization: Basic dXNlcjpwYXNzc2VjcmV0",
            "Authorization: Basic dXN//lcjpwYXNzc2VjcmV0",
        );
        // Flags take any next word as the value.
        hiding(
            "flag_password",
            "--password hunter2x",
            "--password hun//ter2x",
        );
        hiding("flag_token", "--token Zk3mNp7xTz5", "--token Zk3//mNp7xTz5");
        hiding(
            "flag_api_key",
            "--api-key Zk3mNp7xTz5",
            "--api-key Zk3//mNp7xTz5",
        );
        hiding(
            "flag_client_secret",
            "--client-secret Zk3mNp7xTz5",
            "--client-secret Zk3//mNp7xTz5",
        );
        // Controls: the key of an assignment, a flag with `=`, a URL and the
        // known token prefixes are found by the raw rules wherever a marker
        // is glued (a key starts after the last character outside
        // `[A-Za-z0-9_-]`, a token after any non-alphanumeric). Bodies of
        // prefix tokens exclude `/`, so the `//` variant puts the marker
        // after the minimum body and the token is still whole.
        let mut control = |name, text: &str, slashed: &str| {
            kinds.push(GridKind {
                name,
                text: text.to_owned(),
                slashed: slashed.to_owned(),
                hidden: false,
            });
        };
        // `Authorization:` and its value in ONE word: the header is found
        // inside the word whatever precedes it.
        control(
            "authorization_glued_value",
            "Authorization:Zk3mNp7xTz5",
            "Authorization:Zk3//mNp7xTz5",
        );
        control("flag_eq", "--password=hunter2x", "--password=hun//ter2x");
        control(
            "env_token",
            "TOKEN=Q9v3LmW2pR7xTz5KaB8c",
            "TOKEN=Q9v3//LmW2pR7xTz5KaB8c",
        );
        control("env_password", "password=hunter2x", "password=hun//ter2x");
        control(
            "env_api_key",
            "API_KEY=Zk3mNp7xTz5",
            "API_KEY=Zk3//mNp7xTz5",
        );
        control(
            "env_name_suffix",
            "DB_PASSWORD=Zk3mNp7xTz5",
            "DB_PASSWORD=Zk3//mNp7xTz5",
        );
        control(
            "env_pgpassword",
            "PGPASSWORD=Zk3mNp7xTz5",
            "PGPASSWORD=Zk3//mNp7xTz5",
        );
        control(
            "url_userinfo",
            "https://svc:Xk3mNp7x@host.example/p",
            "https://svc:Xk3mNp7x@host.example//a//b",
        );
        for (name, text) in [
            ("ghp", format!("ghp_{}", "A1".repeat(18))),
            ("gho", format!("gho_{}", "A1".repeat(18))),
            ("ghu", format!("ghu_{}", "A1".repeat(18))),
            ("ghs", format!("ghs_{}", "A1".repeat(18))),
            ("ghr", format!("ghr_{}", "A1".repeat(18))),
            ("github_pat", format!("github_pat_{}", "A1_".repeat(14))),
            ("glpat", format!("glpat-{}", "A1-".repeat(8))),
            ("npm", format!("npm_{}", "A1".repeat(19))),
            ("sk", format!("sk-{}", "A1".repeat(12))),
            ("sk_ant", format!("sk-ant-{}", "A1-".repeat(5))),
            ("sk_proj", format!("sk-proj-{}", "A1".repeat(12))),
            ("xoxb", format!("xoxb-{}", "A1-".repeat(5))),
            ("xoxp", format!("xoxp-{}", "A1-".repeat(5))),
            ("xoxa", format!("xoxa-{}", "A1-".repeat(5))),
            ("akia", format!("AKIA{}", "A1".repeat(8))),
            ("asia", format!("ASIA{}", "A1".repeat(8))),
            ("aiza", format!("AIza{}", "A1_".repeat(12))),
            ("jwt", "eyJAAAAAAAAAA.BBBBBBBBBB.CCCCCCCCCC".to_owned()),
            ("private_key", "-----BEGIN RSA PRIVATE KEY-----".to_owned()),
        ] {
            let slashed = format!("{text}//AAAAA");
            kinds.push(GridKind {
                name,
                text,
                slashed,
                hidden: false,
            });
        }
        kinds
    }

    /// `text` with each `/` spelled as an escape the decoder knows.
    fn spell_slashes(text: &str, escape: &str) -> String {
        match escape {
            "" => text.to_owned(),
            "\\/" => text.replace('/', "\\/"),
            _ => text.replace('/', "\\u002f"),
        }
    }

    /// Every file text of the grid: the kind, the cell label and the text.
    fn grid_cells() -> Vec<(&'static str, String, String)> {
        let leading = [None, Some("//"), Some("/*")];
        let trailing = [None, Some("*/"), Some("/*"), Some("//")];
        let mut cells = Vec::new();
        for kind in grid_kinds() {
            for (slashes, body) in [("plain", &kind.text), ("slashed", &kind.slashed)] {
                for lead in leading {
                    for trail in trailing {
                        for escape in ["", "\\/", "\\u002f"] {
                            for (host, shape) in [
                                ("comment", "{} /* X */\n"),
                                ("string", "{\"k\":\"X\"}\n"),
                                ("backtick", "{k:`X`}\n"),
                            ] {
                                let cell = format!(
                                    "{}{}{}",
                                    lead.unwrap_or(""),
                                    body,
                                    trail.unwrap_or("")
                                );
                                let cell = spell_slashes(&cell, escape);
                                let label = format!(
                                    "{} | {slashes} | lead={lead:?} | trail={trail:?} | esc={escape:?} | {host}",
                                    kind.name
                                );
                                cells.push((kind.name, label, shape.replace('X', &cell)));
                            }
                        }
                    }
                }
            }
        }
        cells
    }

    #[test]
    fn the_word_edge_trim_example_of_cx_exp7_is_excluded() {
        // Counter-example of cx-exp7: 4b-1 cuts the value at its `//` to the 4
        // characters `Q9v3`, 4b-2 keeps `//Bearer`, which is not the context
        // word. Trimming the markers off the edges of each word leaves
        // `Bearer` and the whole value.
        let text = "{} /* //Bearer Q9v3//LmW2pR7xTz5KaB8c */\n";
        for path in ["a.json", "a.jsonc", "A.JSON5", "a.jsonl"] {
            for bom in ["", "\u{feff}"] {
                let text = format!("{bom}{text}");
                assert!(file_secret(path, text.as_bytes()), "{path}: {text:?}");
            }
        }
    }

    #[test]
    fn a_marker_glued_to_either_end_of_any_secret_hides_nothing_in_the_json_family() {
        // The 4b-3 grid: marker position {none, leading, trailing, both}
        // (`//` or `/*` before the first word, `*/`, `/*` or `//` after the
        // last), interior `//` {absent, present}, every kind of
        // `grid_kinds`, three hosts (block comment, string, backtick string),
        // slashes spelled raw, `\/` and `/`, the four extensions and a
        // BOM or none.
        let cells = grid_cells();
        let mut missed: Vec<String> = Vec::new();
        let mut total = 0;
        for (_, label, text) in &cells {
            for path in ["a.json", "A.JSONC", "a.json5", "a.jsonl"] {
                for bom in ["", "\u{feff}"] {
                    total += 1;
                    let text = format!("{bom}{text}");
                    if !file_secret(path, text.as_bytes()) {
                        missed.push(format!("{path}: bom={} {label}", !bom.is_empty()));
                    }
                }
            }
        }
        eprintln!("grid cells: {total}, missed: {}", missed.len());
        // Missed cells counted per kind, slashes, leading and trailing marker.
        let mut by_cell = std::collections::BTreeMap::new();
        for m in &missed {
            let label = m.split_once(' ').map_or("", |(_, rest)| rest);
            let key: Vec<&str> = label.split(" | ").take(4).collect();
            *by_cell.entry(key.join(" | ")).or_insert(0) += 1;
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped ({} of {total}), by cell {by_cell:#?}: {:#?}",
            missed.len(),
            &missed[..missed.len().min(10)]
        );
    }

    #[test]
    fn the_grid_controls_are_seen_by_the_raw_rules_and_the_hidden_kinds_are_not() {
        // A control is a cell the raw rules (`secret_shaped` on the text as
        // written) see whatever is glued to it. For the other kinds, some
        // glued marker hides it from the raw rules.
        let kinds = grid_kinds();
        assert!(kinds.iter().any(|k| k.hidden) && kinds.iter().any(|k| !k.hidden));
        for kind in &kinds {
            for body in [&kind.text, &kind.slashed] {
                for lead in ["", "//", "/*"] {
                    for trail in ["", "*/", "/*", "//"] {
                        let text = format!("{lead}{body}{trail}");
                        let raw = secret_shaped(&text).is_some()
                            || text.lines().any(|l| secret_shaped(l).is_some());
                        if !kind.hidden {
                            assert!(raw, "control {} not seen raw: {text:?}", kind.name);
                        }
                    }
                }
            }
            if kind.hidden {
                let some_glue_hides = ["", "//", "/*"].into_iter().any(|lead| {
                    ["", "*/", "/*", "//"].into_iter().any(|trail| {
                        let text = format!("{lead}{}{trail}", kind.slashed);
                        secret_shaped(&text).is_none()
                            && text.lines().all(|l| secret_shaped(l).is_none())
                    })
                });
                assert!(some_glue_hides, "{} is hidden by no marker", kind.name);
            }
        }
    }

    #[test]
    fn the_word_edge_trimmed_copy_trims_markers_at_the_edges_of_words_only() {
        assert_eq!(
            word_edge_trimmed("{} /* //Bearer Q9v3//LmW2pR7xTz5KaB8c */\n"),
            "Bearer Q9v3//LmW2pR7xTz5KaB8c\n"
        );
        assert_eq!(
            word_edge_trimmed("{\"k\":\"Bearer Q9v3//LmW2pR7xTz5KaB8c/*\"}\n"),
            "k Bearer Q9v3//LmW2pR7xTz5KaB8c\n"
        );
        // Interior markers and a lone `/` or `*` inside stay.
        assert_eq!(word_edge_trimmed("a/b*c //x/*"), "a/b*c x");
        // Line breaks stay; blank lines stay blank.
        assert_eq!(word_edge_trimmed("a\n\n  */ b"), "a\n\nb");
    }

    #[test]
    fn a_marker_glued_to_the_end_of_a_value_that_holds_a_marker_is_excluded() {
        // Was the documented unsupported case (4b-1 cuts the value at `//`,
        // 4b-2 sees `*` in it); the word-edge trim of 4b-3 strips the marker.
        for path in ["a.json", "a.jsonc", "a.json5", "a.jsonl"] {
            for text in [
                "/* \"{\"k\":\"Bearer Q9v3//LmW2pR7xTz5KaB8c/*\"}\" */\n",
                "/* \"{\"k\":\"Bearer Q9v3//LmW2pR7xTz5KaB8c*/\"}\" */\n",
                "{\"k\":\"Bearer Q9v3//LmW2pR7xTz5KaB8c/*\"}\n",
            ] {
                assert!(
                    file_secret(path, text.as_bytes()),
                    "exported although secret-shaped: {path}: {text:?}"
                );
            }
        }
    }

    #[test]
    fn a_context_secret_in_a_backtick_string_is_seen_by_the_raw_checks_only_when_both_words_stand_alone()
     {
        // The raw rules split words at whitespace only. A backtick string
        // whose `Bearer` and value both stand between spaces is seen by them
        // (checks 1-3, any file); a backtick glued to either word is not,
        // and only 4b (the four JSON extensions) sees it.
        let alone = "{k: ` Bearer Q9v3LmW2pR7xTz5KaB8c `}\n";
        let multi_line = "{k: `\n Bearer Q9v3LmW2pR7xTz5KaB8c\n`}\n";
        let glued_word = "{k:`Bearer Q9v3LmW2pR7xTz5KaB8c `}\n";
        let glued_value = "{k: ` Bearer Q9v3LmW2pR7xTz5KaB8c`}\n";
        for text in [alone, multi_line] {
            assert!(secret_shaped(text).is_some(), "{text:?}");
            assert!(file_secret("a.js", text.as_bytes()), "{text:?}");
        }
        for text in [glued_word, glued_value] {
            assert!(secret_shaped(text).is_none(), "{text:?}");
            assert!(!file_secret("a.js", text.as_bytes()), "{text:?}");
        }
        for path in ["a.json", "a.jsonc", "a.json5", "a.jsonl"] {
            for text in [alone, multi_line, glued_word, glued_value] {
                assert!(file_secret(path, text.as_bytes()), "{path}: {text:?}");
            }
        }
    }

    #[test]
    fn a_duplicate_key_is_found_on_a_parsing_line_of_a_json_file_that_does_not_parse() {
        // Check 5 tries the whole text AND each line, for `.json` as well as
        // `.jsonl`. Here the text as a whole does not parse (a comment), the
        // second line does. A `.jsonc`/`.json5` gets no check 5 at all.
        let text = "// header\n{\"a\":1,\"a\":2}\n";
        for path in ["a.json", "A.JSON", "a.jsonl"] {
            assert!(file_secret(path, text.as_bytes()), "{path}");
        }
        for path in ["a.jsonc", "a.json5"] {
            assert!(!file_secret(path, text.as_bytes()), "{path}");
        }
        // Without the duplicate key nothing is excluded.
        assert!(!file_secret("a.json", b"// header\n{\"a\":1,\"b\":2}\n"));
    }

    #[test]
    fn harmless_text_with_comment_markers_at_word_edges_stays_exportable() {
        // Control for cx-exp7: markers at the edges of words with no header
        // word before a value are not excluded by the edge trim.
        let mut kept = Vec::new();
        for path in ["a.json", "a.jsonc", "A.JSON5", "a.jsonl"] {
            for bom in ["", "\u{feff}"] {
                for text in [
                    "/* //see */ {\"a\":1}\n",
                    "{\"a\":1} /* **bold** and //note and /*x*/ */\n",
                    "{\"a\":\"Bearer\"} // /*bearer*/ */ // bearer\n",
                    "/* //Basic */ {\"scheme\": \"basic\"}\n",
                    "{\"glob\": \"src/**/*.rs\", \"u\": \"//host/share//dir//\"}\n",
                ] {
                    let text = format!("{bom}{text}");
                    if file_secret(path, text.as_bytes()) {
                        kept.push(format!("{path}: {text:?}"));
                    }
                }
            }
        }
        assert!(kept.is_empty(), "excluded although harmless: {kept:#?}");
    }

    #[test]
    fn harmless_text_with_comment_markers_inside_words_stays_exportable() {
        // Control for cx-exp6: markers inside words (paths, URLs, globs) with
        // no header word before them are not excluded by either 4b variant.
        let mut kept = Vec::new();
        for path in ["a.json", "a.jsonc", "A.JSON5", "a.jsonl"] {
            for text in [
                "// see https://example.com/a//b/c//d; glob src/**/*.rs\n{\"a\":1}\n",
                "/* \"{\"url\":\"https://example.com/very//long//path\"}\" */\n{\"a\":1}\n",
                "{\"scheme\": \"https://host.example/a//b\", \"b\": \"basic usage\"}\n",
            ] {
                if file_secret(path, text.as_bytes()) {
                    kept.push(format!("{path}: {text:?}"));
                }
            }
        }
        assert!(kept.is_empty(), "excluded although harmless: {kept:#?}");
    }

    #[test]
    fn a_zero_width_mark_glued_to_a_context_word_is_seen_in_the_json_family_only() {
        // U+FEFF, U+200B and NUL are not whitespace, so glued to `Bearer` they
        // make another word for the raw rules and 4b (`a.md`, any file but the
        // four JSON extensions: pinned as unsupported in `file_secret`). The
        // context scanner of check 4c (the JSON family) needs only a
        // non-alphanumeric before the word, so it sees `Bearer` there. A mark
        // INSIDE the word splits it and is still not supported.
        let value = "Q9v3LmW2pR7xTz5KaB8c";
        for mark in ["\u{feff}", "\u{200b}", "\0"] {
            let glued = format!("{mark}Bearer {value}\n");
            assert!(
                !file_secret("a.md", glued.as_bytes()),
                "now supported outside the JSON family, update the docs: {glued:?}"
            );
            for path in JSON_FAMILY {
                assert!(file_secret(path, glued.as_bytes()), "{path}: {glued:?}");
                let inside = format!("Bear{mark}er {value}\n");
                assert!(
                    !file_secret(path, inside.as_bytes()),
                    "now supported, update the docs: {path}: {inside:?}"
                );
            }
            for path in ["a.md", "a.json"] {
                let spaced = format!("{mark} Bearer {value}\n");
                assert!(file_secret(path, spaced.as_bytes()), "{path}: {spaced:?}");
            }
            for path in ["a.json", "a.jsonc", "a.json5", "a.jsonl"] {
                let punct = format!("{mark}{{\"k\":\"Bearer {value}\"}}\n");
                assert!(file_secret(path, punct.as_bytes()), "{path}: {punct:?}");
            }
        }
    }

    #[test]
    fn the_punctuation_normalised_copy_replaces_json_punctuation_and_comment_markers() {
        assert_eq!(
            punctuation_normalised("{\"k\":'a',`b`}[x];//c/*d*/\n", true),
            "  k   a   b   x   c d \n"
        );
        // Markers kept: only the punctuation becomes spaces, `//`, `/*` and
        // `*/` stay, also inside a word.
        assert_eq!(
            punctuation_normalised("{\"k\":'a',`b`}[x];//c/*d*/\n", false),
            "  k   a   b   x  //c/*d*/\n"
        );
        assert_eq!(
            punctuation_normalised("Q9v3//Lm/*x*/y", false),
            "Q9v3//Lm/*x*/y"
        );
        assert_eq!(
            punctuation_normalised("Q9v3//Lm/*x*/y", true),
            "Q9v3 Lm x y"
        );
        // Line breaks stay; a lone `/` and `*` stay.
        assert_eq!(punctuation_normalised("a/b*c\r\nd", true), "a/b*c\r\nd");
        assert_eq!(punctuation_normalised("a/b*c\r\nd", false), "a/b*c\r\nd");
    }

    const JSON_FAMILY: [&str; 6] = [
        "a.json",
        "a.jsonc",
        "A.JSON5",
        "a.jsonl",
        "a.JsonC",
        "dir/a.Json5",
    ];

    #[test]
    fn the_context_counter_examples_of_cx_exp8_are_excluded() {
        // B3: the value `Q9//v3//` is exactly 8 token characters; 4b-1 cuts
        // it at each `//`, 4b-2 does not see `//Bearer` as the context word,
        // 4b-3 strips the trailing `//` and leaves 6. B4: 4b-3 restores
        // `Bearer`, but the `:` glued to the value makes it no token.
        for path in JSON_FAMILY {
            for bom in ["", "\u{feff}"] {
                for text in [
                    "{} /* //Bearer Q9//v3// */\n",
                    "{} /* //Bearer Q9v3//LmW2pR7xTz5KaB8c: */\n",
                ] {
                    let text = format!("{bom}{text}");
                    assert!(
                        file_secret(path, text.as_bytes()),
                        "exported although secret-shaped: {path}: {text:?}"
                    );
                }
            }
        }
    }

    /// The context words of check 4c, as written in a file.
    const CONTEXT_WORDS: [&str; 11] = [
        "bearer",
        "Bearer",
        "BEARER",
        "basic",
        "Basic",
        "BASIC",
        "token",
        "Token",
        "TOKEN",
        "authorization",
        "AUTHORIZATION",
    ];

    /// Separator styles between a context word and its value. Every one is a
    /// run of characters of the 4c separator class.
    const SEPARATORS: [&str; 14] = [
        "\n", ": ", " : ", ":", "\": \"", "\":\"", "', '", " /* ", "// ", "*/ ", "`, `", " = ",
        "=", "{[ ",
    ];

    /// Separator runs that end in a `=` right after a space, tab or line
    /// break, with nothing between that `=` and the value (cx-exp9). For
    /// `token`/`authorization` the first `=` is the assignment, so the value
    /// starts after it. For `bearer`/`basic` any `=` is a token character, so
    /// a `=` that follows the first separator already starts the value.
    const EQUALS_SEPARATORS: [&str; 4] = [" =", "\t=", " ==", "\n="];

    /// A value of exactly the minimum length, one shorter, a value with `//`
    /// inside at both lengths.
    const VALUES_MIN: [&str; 3] = ["Q9v3LmW2", "Q9//v3//", "Q9v3//Lm"];
    const VALUES_SHORT: [&str; 3] = ["Q9v3LmW", "Q9//v3/", "Q9v3//L"];

    /// Whether a context word needs a `=` or `:` in its separator run (check
    /// 4c): `token` (an assignment) and `authorization` (a header) do,
    /// `bearer` and `basic` do not.
    fn needs_assignment(word: &str) -> bool {
        let lower = word.to_ascii_lowercase();
        lower == "token" || lower == "authorization"
    }

    /// Whether a separator run holds a `=` or a `:`.
    fn assigns(sep: &str) -> bool {
        sep.contains(['=', ':'])
    }

    #[test]
    fn a_context_word_with_a_value_of_the_minimum_length_is_excluded_for_every_separator_style() {
        let mut missed = Vec::new();
        for path in JSON_FAMILY {
            for word in CONTEXT_WORDS {
                for sep in SEPARATORS.into_iter().chain(EQUALS_SEPARATORS) {
                    if needs_assignment(word) && !assigns(sep) {
                        continue;
                    }
                    for value in VALUES_MIN {
                        for (lead, trail) in [
                            ("", ""),
                            ("//", ""),
                            ("/*", "*/"),
                            ("*/", "/*"),
                            ("", ":"),
                            ("//", "*/"),
                        ] {
                            let text = format!("{{}} /* {lead}{word}{sep}{value}{trail} */\n");
                            if !file_secret(path, text.as_bytes()) {
                                missed.push(format!("{path}: {text:?}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped ({}): {:#?}",
            missed.len(),
            &missed[..missed.len().min(12)]
        );
    }

    #[test]
    fn the_value_right_after_the_first_equals_that_follows_a_space_is_seen() {
        // cx-exp9: the `=` after `token ` is a token character seen before
        // any `=`/`:` was counted, so it was not checked, and the value after
        // it was taken for the continuation of that run and skipped.
        for path in JSON_FAMILY {
            for text in [
                "{\"k\":\"token =Q9v3LmW2\"}\n",
                "{\"k\":\"authorization =Q9v3LmW2\"}\n",
                "{\"k\":\"Authorization\\t=Q9v3LmW2\"}\n",
                "{\"k\":\"TOKEN\\n=Q9v3LmW2\"}\n",
                "{\"k\":\"token ==Q9v3LmW2\"}\n",
                "{\"k\":\"token =Q9//v3//\"}\n",
                "{} /* //token =Q9v3//LmW2pR7xTz5KaB8c: */\n",
            ] {
                assert!(
                    file_secret(path, text.as_bytes()),
                    "exported although secret-shaped: {path}: {text:?}"
                );
            }
        }
        // Every cell has a verdict, none is skipped. The `=` characters that
        // end the separator run and touch the value count toward the 8
        // characters of the value, except the first one for `token` and
        // `authorization`, which is the assignment itself. A short value
        // (7 characters) is therefore caught exactly when one such `=` is
        // left: `bearer`/`basic` with any of the four styles (` =`, `\t=`,
        // `\n=` hold one, ` ==` two), `token`/`authorization` with ` ==` only.
        for word in CONTEXT_WORDS {
            for sep in EQUALS_SEPARATORS {
                let equals = sep.chars().rev().take_while(|c| *c == '=').count();
                let counted = if needs_assignment(word) {
                    equals - 1
                } else {
                    equals
                };
                for (long, short) in VALUES_MIN.into_iter().zip(VALUES_SHORT) {
                    for value in [long, short] {
                        let text = format!("x {word}{sep}{value} y");
                        let expected = value.len() + counted >= HEADER_VALUE_MIN_LEN;
                        assert_eq!(context_secret(&text), expected, "{text:?}");
                    }
                }
            }
        }
        // For `bearer`/`basic` a `=` after the first separator is a token
        // character that starts the value, as in the raw rule (`Bearer
        // =Q9v3LmW` holds the 8-character word `=Q9v3LmW`).
        assert!(secret_shaped("Bearer =Q9v3LmW").is_some());
        assert!(context_secret("Bearer =Q9v3LmW"));
        assert!(context_secret("basic\t=Q9v3LmW"));
        // `token`/`authorization` take the first `=` as the assignment; a
        // short value after it is none, and without any `=`/`:` nothing is.
        assert!(!context_secret("token =Q9v3LmW"));
        assert!(!context_secret("authorization =Q9v3LmW"));
        assert!(!context_secret("token Q9v3LmW2pR7x"));
        assert!(!context_secret("token /Q9v3LmW2pR7x"));
    }

    #[test]
    fn the_second_equals_after_token_or_authorization_is_part_of_the_value() {
        // `token ==Q9v3LmW`: the first `=` is the assignment, the second is
        // the first of the 8 characters `=Q9v3LmW` (7 + `=`). With one
        // character less (`token ==Q9v3Lm`, 7 bytes from the second `=`)
        // there is no value.
        let mut wrong = Vec::new();
        for path in JSON_FAMILY {
            for word in ["token", "Token", "TOKEN", "authorization", "Authorization"] {
                for (value, expected) in [
                    ("Q9v3LmW", true),
                    ("Q9//v3/", true),
                    ("Q9v3LmW2", true),
                    ("Q9v3Lm", false),
                    ("Q9//v3", false),
                    ("Q9v3L", false),
                ] {
                    for shape in [
                        "{} /* W ==V */\n",
                        "{} /* //W ==V */\n",
                        "{} /* /*W ==V*/ */\n",
                        "{} /* */W ==V */\n",
                        "{} /* //W ==V: */\n",
                        "{} /* //W ==V*/ */\n",
                        "{\"k\":\"W ==V\"}\n",
                        "{\"k\":\"W\\t==V\"}\n",
                        "\u{feff}{\"k\":\"W\\n==V\"}\n",
                    ] {
                        let text = shape.replace('W', word).replace('V', value);
                        if file_secret(path, text.as_bytes()) != expected {
                            wrong.push(format!("{path}: expected {expected}: {text:?}"));
                        }
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "wrong verdict: {wrong:#?}");
        // A `/` glued to the end of the value is a token character too: the
        // 6-character value of a trailing `/*` marker is 7, plus the `=`.
        assert!(context_secret("token ==Q9v3Lm/*"));
        assert!(!context_secret("token ==Q9v3Lm*/"));
    }

    #[test]
    fn token_and_authorization_without_an_assignment_separator_are_deliberately_not_caught() {
        // Pinned as documented (unsupported table): 4c makes the existing
        // context rules of `secret_shaped` robust to separators; it adds none.
        // `token` is a context word as `token=<value>` and `authorization` as
        // `authorization:`, so a separator run with neither `=` nor `:`
        // (prose, `["kind", "token"], "properties"`) is not one. The grid of
        // `a_context_word_with_a_value_of_the_minimum_length…` covers every
        // cell WITH `=`/`:`; these are the same cells WITHOUT.
        let mut caught = Vec::new();
        let mut cells = 0;
        for path in JSON_FAMILY {
            for word in CONTEXT_WORDS {
                if !needs_assignment(word) {
                    continue;
                }
                for sep in SEPARATORS {
                    if assigns(sep) {
                        continue;
                    }
                    for value in VALUES_MIN {
                        for (lead, trail) in [("", ""), ("//", ""), ("/*", "*/"), ("//", "*/")] {
                            cells += 1;
                            let text = format!("{{}} /* {lead}{word}{sep}{value}{trail} */\n");
                            if file_secret(path, text.as_bytes()) {
                                caught.push(format!("{path}: {text:?}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(cells > 500, "{cells}");
        assert!(
            caught.is_empty(),
            "now supported, update the docs ({} of {cells}): {:#?}",
            caught.len(),
            &caught[..caught.len().min(12)]
        );
    }

    #[test]
    fn a_marker_before_the_word_inside_the_value_and_at_the_value_end_hides_nothing() {
        let mut missed = Vec::new();
        for path in ["a.json", "a.jsonc", "a.json5", "a.jsonl"] {
            for text in [
                "{} /* //Bearer Q9//v3// */\n",
                "{} /* /*Bearer Q9//v3// */\n",
                "{} /* */Bearer Q9//v3// */\n",
                "{} /* //bearer */ Q9//v3// */\n",
                "{} /* //Basic Q9v3//LmW2pR7xTz5KaB8c:*/\n",
                "{} /* //Basic Q9v3//LmW2pR7xTz5KaB8c/* */\n",
                "{} /* //Basic Q9v3//LmW2pR7xTz5KaB8c: */\n",
                "{} /* //Bearer Q9v3//LmW2pR7xTz5KaB8c) */\n",
                "{} /* //Bearer Q9v3//LmW2pR7xTz5KaB8c* */\n",
                "{} /* //Bearer //Q9v3LmW2pR7xTz5KaB8c */\n",
                "{} /* //Bearer /=Q9v3LmW */\n",
                "{} /* //Bearer ========= */\n",
                "{} /* //Authorization: Zk3//mNp7xTz5: */\n",
                "{} /* //authorization = Zk3//mNp7xTz5: */\n",
                "{\"token\":\"Q9v3LmW2pR7x\"}\n",
                "{\"Authorization\":\"Q9v3LmW2pR7x\"}\n",
                "{} /* //token: Q9v3//LmW2 */\n",
                "token = Q9v3LmW2pR7x\n",
                "{\"k\":\"token =Q9v3LmW2\"}\n",
                "{\"k\":\"authorization =Q9v3LmW2\"}\n",
                "{\"k\":\"Authorization\\t=Q9v3LmW2\"}\n",
                "{\"k\":\"TOKEN ==Q9v3LmW2\"}\n",
                "{} /* //token\n=Q9v3//LmW2 */\n",
                "{\"k\": \"token = Q9v3LmW2pR7x\"}\n",
                "{} /* //\"authorization\":\"Zk3//mNp7xTz5\": */\n",
                "{} /* //Authorization: Bearer Q9//v3// */\n",
                "{} /* //Authorization: Bearer Q9v3//LmW2pR7xTz5KaB8c: */\n",
                "{} /* //Authorization: Basic dXNlcjpwYXNzc2VjcmV0: */\n",
                "{} /* //Authorization:Bearer Q9//v3// */\n",
                "{} /* //\"Authorization\": \"Bearer Q9//v3//\" */\n",
                "{} /* //\"Authorization\":\"Basic\", \"dXNlcjpwYXNzc2VjcmV0\" */\n",
                "{} /* //token: Q9v3//LmW2pR7xTz5KaB8c: */\n",
                "{} /* //\"token\":\"Q9//v3//\" */\n",
                "{\"a\": 1} // //Bearer Q9//v3//\n",
                "{\"a\": 1} // /*Bearer Q9v3//LmW2pR7xTz5KaB8c:\n",
                "/* \"{\"k\":\"//Bearer Q9//v3//\"}\" */\n",
                "{\"k\": \"x\\n//Bearer\\nQ9//v3//\"}\n",
                "{\"k\": \"//Bearer \\u0051\\u0039//v3//\"}\n",
                "{\"k\": \"//\\u0042earer Q9//v3//\"}\n",
            ] {
                for bom in ["", "\u{feff}"] {
                    let text = format!("{bom}{text}");
                    if !file_secret(path, text.as_bytes()) {
                        missed.push(format!("{path}: {text:?}"));
                    }
                }
            }
        }
        assert!(
            missed.is_empty(),
            "exported although secret-shaped ({}): {:#?}",
            missed.len(),
            &missed[..missed.len().min(12)]
        );
    }

    #[test]
    fn a_context_word_with_a_value_one_character_short_is_not_found_by_the_scanner() {
        // Control: the value is the minimum minus one, so no word, separator
        // style or marker makes the scanner fire (and, ending at the first
        // non-token character, a value cut short by `:` or `*/` is short too).
        let mut fired = Vec::new();
        for word in CONTEXT_WORDS {
            for sep in SEPARATORS {
                for value in VALUES_SHORT {
                    for (lead, trail) in
                        [("", ""), ("//", ""), ("/*", "*/"), ("", ":"), ("//", "*/")]
                    {
                        let text = format!("{{}} /* {lead}{word}{sep}{value}{trail} */\n");
                        if context_secret(&text) {
                            fired.push(format!("{text:?}"));
                        }
                    }
                }
            }
        }
        assert!(fired.is_empty(), "fired on a short value: {fired:#?}");
        // Cut by a non-token character after 7: still short. (A trailing `/`
        // is a token character: `Q9v3LmW/*` is 8 characters before the `*`.)
        for text in [
            "bearer Q9v3LmW)",
            "bearer Q9v3LmW<x>",
            "bearer Q9v3L*/mW2",
            "basic Q9v3L/*mW2",
            "token \"Q9v3LmW\"",
            "authorization: Q9v3LmW:",
            "Bearer <redacted:abcdefghijkl>",
            "Authorization: <redacted:abcdefghijkl>",
            "bearer",
            "bearer ",
            "bearer /",
            "bearer \u{a0}",
        ] {
            assert!(!context_secret(text), "{text:?}");
        }
        // And through the whole function, where no other check fires.
        for path in ["a.json", "a.jsonc", "a.json5", "a.jsonl"] {
            for text in [
                "{} /* //Bearer Q9v3LmW */\n",
                "{} /* //Bearer Q9//v3/ */\n",
                "{} /* //Basic Q9v3LmW: */\n",
                "{} /* //token Q9v3LmW */\n",
                "{\"k\": \"token\", \"v\": \"Q9v3LmW\"}\n",
            ] {
                assert!(!file_secret(path, text.as_bytes()), "{path}: {text:?}");
            }
        }
    }

    #[test]
    fn the_value_boundary_is_the_header_rule_for_every_context_word_and_separator() {
        // Exactly the minimum is a value, one less is not, for each word, each
        // separator style and a value with or without `//` in it.
        for word in CONTEXT_WORDS {
            for sep in SEPARATORS {
                if needs_assignment(word) && !assigns(sep) {
                    continue;
                }
                for (long, short) in VALUES_MIN.into_iter().zip(VALUES_SHORT) {
                    for host in ["x {W}{S}{V} y", "{\"k\":\"{W}{S}{V}\"}"] {
                        let make = |v: &str| {
                            host.replace("{W}", word)
                                .replace("{S}", sep)
                                .replace("{V}", v)
                        };
                        assert!(context_secret(&make(long)), "positive: {:?}", make(long));
                        assert!(!context_secret(&make(short)), "control: {:?}", make(short));
                    }
                }
            }
        }
    }

    #[test]
    fn the_word_boundary_and_the_json_family_gate_of_the_scanner() {
        // Not preceded by an alphanumeric or `_`; the start of the text counts;
        // `-`, `.`, a marker or a quote before the word do not hide it.
        for text in [
            "bearer Q9v3LmW2",
            "x\nbearer Q9v3LmW2",
            "x-token: Q9v3LmW2",
            "x.bearer Q9v3LmW2",
            "\"token\":\"Q9v3LmW2\"",
            "//Bearer Q9v3LmW2",
            "*/Bearer Q9v3LmW2",
            "\"Authorization\":\"Zk3mNp7xTz5\"",
            "authorization=Zk3mNp7xTz5",
            "BEARER\u{3000}Q9v3LmW2",
            "Authorization:\nZk3mNp7xTz5",
            "token\u{3000}=\u{3000}Q9v3LmW2",
        ] {
            assert!(context_secret(text), "{text:?}");
        }
        for text in [
            "xbearer Q9v3LmW2",
            "9bearer Q9v3LmW2",
            "_token: Q9v3LmW2",
            "access_token: Q9v3LmW2",
            "mybasic Q9v3LmW2",
            "bearerx Q9v3LmW2",
            "tokens Q9v3LmW2",
            "bearer|Q9v3LmW2",
            "bearer(Q9v3LmW2)",
            "bearer<Q9v3LmW2>",
            "Authorization\nZk3mNp7xTz5",
            "token Q9v3LmW2",
            "token\u{3000}Q9v3LmW2",
        ] {
            assert!(!context_secret(text), "{text:?}");
        }
        // 4c is the JSON family only.
        let text = "{} /* //Bearer Q9//v3// */\n";
        for path in ["a.md", "a.txt", "a.json.bak", "a.js", "a", "a.JSON~"] {
            assert!(!file_secret(path, text.as_bytes()), "{path}");
        }
    }

    #[test]
    fn authorization_forms_with_and_without_a_scheme_are_found() {
        // With a `bearer`/`basic` scheme the scheme word is the context word
        // (any separators). Without one, `authorization` needs a `=` or `:`
        // before the value; the two heads without one are not caught.
        let mut missed = Vec::new();
        for path in ["a.json", "a.jsonc", "A.JSON5", "a.jsonl"] {
            for scheme in [
                "", "Bearer ", "bearer ", "Basic ", "BASIC ", "bearer\n", "Basic: ",
            ] {
                for head in [
                    "Authorization: ",
                    "authorization:",
                    "AUTHORIZATION = ",
                    "\"Authorization\": \"",
                    "\"authorization\":\"",
                    "'Authorization' : '",
                    "`authorization` `",
                    "authorization\n",
                ] {
                    for value in ["Q9v3LmW2pR7xTz5KaB8c", "Q9//v3//", "dXNlcjpwYXNzc2VjcmV0"] {
                        for (lead, trail) in
                            [("", ""), ("//", ""), ("/*", "*/"), ("//", ":"), ("", "*/")]
                        {
                            let text = format!("{{}} /* {lead}{head}{scheme}{value}{trail} */\n");
                            let expected = assigns(head) || !scheme.is_empty();
                            if file_secret(path, text.as_bytes()) != expected {
                                missed.push(format!("{path}: expected {expected}: {text:?}"));
                            }
                        }
                    }
                }
            }
        }
        assert!(
            missed.is_empty(),
            "wrong verdict ({}): {:#?}",
            missed.len(),
            &missed[..missed.len().min(12)]
        );
        // The value of the `Authorization:` rule of the scanner is the header
        // value rule too: a short or redacted value is none.
        for text in [
            "Authorization: Bearer abc",
            "authorization: Basic Zk3mNp7",
            "\"Authorization\": \"<redacted:secret_shaped>\"",
            "Authorization: Bearer <redacted:secret_shaped>",
        ] {
            assert!(!context_secret(text), "{text:?}");
        }
    }

    #[test]
    fn the_scanner_uses_the_character_class_and_minimum_of_the_header_rule() {
        // The class and the minimum are af-core's own items, not copies; this
        // pins the documented class and checks, byte by byte, that the raw
        // rule (`secret_shaped` on `Bearer <8 bytes>`) and the scanner agree.
        assert_eq!(HEADER_VALUE_MIN_LEN, 8);
        for b in 0u8..=255 {
            let documented = b.is_ascii_alphanumeric()
                || matches!(b, b'.' | b'_' | b'~' | b'+' | b'/' | b'=' | b'-');
            assert_eq!(token_char(b), documented, "byte {b:#04x}");
            if b >= 0x80 || b.is_ascii_whitespace() || b == 0x0b {
                continue;
            }
            // Eight copies of the byte after `Bearer `: both agree. A quote,
            // `,` or `;` is trimmed by `credential_like` at the edges, which
            // leaves fewer than the minimum, and is a separator for 4c.
            let value: String = std::iter::repeat_n(b as char, HEADER_VALUE_MIN_LEN).collect();
            let text = format!("Bearer {value}");
            assert_eq!(
                secret_shaped(&text).is_some(),
                token_char(b),
                "raw rule, byte {b:#04x}"
            );
            assert_eq!(
                context_secret(&text),
                token_char(b),
                "scanner, byte {b:#04x}"
            );
        }
        // The minimum: n-1 and n token characters, in the raw rule and 4c.
        for n in 1..=HEADER_VALUE_MIN_LEN + 3 {
            let text = format!("Basic {}", "A".repeat(n));
            let expected = n >= HEADER_VALUE_MIN_LEN;
            assert_eq!(secret_shaped(&text).is_some(), expected, "raw, n={n}");
            assert_eq!(context_secret(&text), expected, "scanner, n={n}");
        }
        // The same exclusions: a redacted marker is no value in either.
        let redacted = format!("Bearer {}x>", af_core::secret::REDACTED_PREFIX);
        assert!(secret_shaped(&redacted).is_none());
        assert!(!context_secret(&redacted));
    }

    #[test]
    fn a_long_run_of_context_words_and_separators_is_judged_in_linear_time() {
        // 256 KiB shaped to hurt a scanner that rescans a run per candidate:
        // many context words, one huge separator run, long token runs holding
        // context words, separators that are also token characters. Wall time
        // only, with a generous bound (debug build).
        let started = std::time::Instant::now();
        let n = 256 << 10;
        let shapes = [
            "bearer //".repeat(n / 9),
            "bearer / ".repeat(n / 9),
            "bearer\n".repeat(n / 7),
            "token=".repeat(n / 6),
            "basic/basic/basic/".repeat(n / 18),
            "authorization/ ".repeat(n / 15),
            format!("bearer{}x", " ".repeat(n)),
            format!("bearer{}", "/ ".repeat(n / 2)),
            format!("bearer{}", "= ".repeat(n / 2)),
            format!("bearer{}", "\"".repeat(n)),
            format!("bearer {}", "/*".repeat(n / 2)),
            "a bearer ".repeat(n / 9),
            "x".repeat(n),
            "bearer".repeat(n / 6),
        ];
        for shape in &shapes {
            // The verdict is not the point (some shapes are secret-shaped),
            // finishing is.
            let _ = file_secret("a.json", shape.as_bytes());
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "{:?}",
            started.elapsed()
        );
        // The scanner alone, which is cheap: well inside a second even in
        // debug on every shape.
        let started = std::time::Instant::now();
        for shape in &shapes {
            let _ = context_secret(shape);
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "scanner alone: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn known_false_positives_of_the_context_scanner_are_pinned() {
        // Documented in `file_secret`: a context word followed, through
        // separators only, by a word of 8+ token characters is a header word
        // with its value, whatever the JSON means by it.
        for text in [
            // Also excluded by 4b before 4c existed.
            "{\"token_type\": \"Bearer\", \"expires_in\": 3600}\n",
            "{\"scheme\": \"bearer\", \"bearerFormat\": \"JWT\"}\n",
            // New with 4c: after `"token":` the next key is read as its value.
            "{\"token\": \"\", \"authorization\": \"\"}\n",
        ] {
            assert!(file_secret("a.json", text.as_bytes()), "{text:?}");
        }
    }

    /// The counts of [`context_secret`] on `text`: `(verdict, value checks,
    /// characters walked in separator runs, positions read)`.
    fn context_counts(text: &str) -> (bool, [u64; 3]) {
        CONTEXT_COUNTS.with(|c| c.set([0; 3]));
        let verdict = context_secret(text);
        (verdict, CONTEXT_COUNTS.with(|c| c.get()))
    }

    #[test]
    fn the_scan_that_matches_nothing_does_linear_work() {
        // The shapes of the other guard match early and stop. These never
        // match, so the scan walks the whole text: long mixed separator
        // blocks and context words repeated with separator runs and values of
        // at most 7 characters. At 256 KiB and 512 KiB the verdict is false
        // and doubling the input at most doubles every count (checks per
        // value, characters walked, positions read), and each count meets an
        // absolute bound (positions == bytes, walked <= bytes, checks <=
        // walked).
        // (name, prefix, repeated unit, suffix)
        let shapes: [(&str, &str, &str, &str); 9] = [
            ("bearer + mixed separators", "bearer", " /*=:,[{\"'", "x"),
            ("token: + mixed separators", "token:", " /*=:,[{\"'", "x"),
            ("bearer + 7 characters", "", "bearer abcdefg ", ""),
            (
                "token = 7 characters",
                "",
                "token = abc /* token: ab */ ",
                "",
            ),
            (
                "mixed words",
                "",
                "token = abc /* token: ab */ bearer //=// x authorization: Q9v3LmW basic /*=/ ",
                "",
            ),
            ("basic + slashes", "", "basic / / / / / ", ""),
            ("token + quotes", "", "token\"\"\"\":\"\"\"\"abcdefg ", ""),
            // A long run of `/` (token characters that are not eligible
            // before a `=`/`:`) before the first `=`, then a short value.
            ("token + long slash run", "token ", "/", "=abc"),
            (
                "authorization + long slash run",
                "authorization\t",
                "/",
                "=abc",
            ),
        ];
        let started = std::time::Instant::now();
        for (name, prefix, unit, suffix) in shapes {
            let build =
                |bytes: usize| format!("{prefix}{}{suffix}", unit.repeat(bytes / unit.len()));
            let (t1, t2) = (build(256 << 10), build(512 << 10));
            let (v1, c1) = context_counts(&t1);
            let (v2, c2) = context_counts(&t2);
            assert!(!v1 && !v2, "{name}: the scan matched ({v1}, {v2})");
            // Absolute bounds: every byte is read once as a position, the
            // walks of two candidates do not overlap, and a value is checked
            // at a walked character only.
            for (text, c) in [(&t1, c1), (&t2, c2)] {
                let bytes = text.len() as u64;
                assert_eq!(c[2], bytes, "{name}: positions {} != bytes {bytes}", c[2]);
                assert!(c[1] <= bytes, "{name}: walked {} > bytes {bytes}", c[1]);
                assert!(c[0] <= c[1], "{name}: checks {} > walked {}", c[0], c[1]);
            }
            for (k, what) in ["value checks", "chars walked", "positions"]
                .iter()
                .enumerate()
            {
                assert!(c1[k] > 0 || k == 0, "{name}: {what} not counted");
                let ratio = c2[k] as f64 / c1[k].max(1) as f64;
                eprintln!(
                    "COUNTS {name:30} {what:13} 256K={:>8} 512K={:>8} ratio={ratio:.3}",
                    c1[k], c2[k]
                );
                assert!(
                    ratio <= 2.1,
                    "{name}: {what} grew by {ratio:.2}x when doubled"
                );
            }
        }
        // `bearer` is always eligible, so a long `/` run after it is a value
        // at its first character: the scan stops after ONE value check.
        for bytes in [256 << 10, 512 << 10] {
            let text = format!("bearer {}=abc", "/".repeat(bytes));
            let (verdict, c) = context_counts(&text);
            eprintln!("COUNTS bearer + long slash run (matches) {bytes}: {c:?}");
            assert!(verdict);
            assert_eq!(c[0], 1, "value checks");
            assert!(c[1] <= 3, "walked {}", c[1]);
        }
        // The whole function too, on two of the shapes (no check of 1-5
        // matches them, so each runs to the end), with a generous bound.
        for unit in [
            "token = abc /* token: ab */ bearer //=// x ",
            "bearer abcdefg ",
        ] {
            let text = unit.repeat((256 << 10) / unit.len());
            assert!(!file_secret("a.json", text.as_bytes()), "{unit:?}");
        }
        assert!(
            started.elapsed() < std::time::Duration::from_secs(120),
            "{:?}",
            started.elapsed()
        );
    }

    #[test]
    fn harmless_json_with_short_values_after_context_words_stays_exportable() {
        // Control: a scheme name, a token type or a short value is no secret.
        let mut kept = Vec::new();
        for path in ["a.json", "a.jsonc", "A.JSON5", "a.jsonl"] {
            for text in [
                "{\"type\": \"http\", \"scheme\": \"bearer\"}\n",
                "{\"token\": 1, \"basic\": true, \"authorization\": null}\n",
                "{\"use\": \"basic\", \"tokens\": [], \"x\": \"basically-fine\"}\n",
                "{\"a\": \"mybearer-token-value-here\", \"b\": \"authorizations-list\"}\n",
                "{\"token\": \"<redacted:secret_shaped>\"}\n",
                // `token` and `authorization` without `=`/`:` are no context
                // (see `token_and_authorization_without_an_assignment_…`).
                "{\"d\": \"The token required to get the next page\"}\n",
                "{\"d\": \"authorization configuration\"}\n",
                "{\"kind\": [\"kind\", \"token\"], \"properties\": {}}\n",
                "{\"d\": \"token rotation schedule\"}\n",
                "{\"headers\": [\"Authorization\", \"Content-Type\"]}\n",
                "// token rotation schedule\n{\"a\": 1}\n",
            ] {
                if file_secret(path, text.as_bytes()) {
                    kept.push(format!("{path}: {text:?}"));
                }
            }
        }
        assert!(kept.is_empty(), "excluded although harmless: {kept:#?}");
    }
}
