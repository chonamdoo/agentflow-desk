use std::fs;
use std::path::{Path, PathBuf};

use af_redact::{
    MarkerStyle, RedactedText, SecretVerdict, core_token_pattern,
    inspect_chat_markdown_for_persistence, inspect_json_for_persistence, inspect_text_clean,
    inspect_text_for_persistence, path_has_sensitive_segment, path_taints_children,
    redact_header_preview, redact_json_path_for_display, redact_location_preview,
    redact_query_string, redact_remote_image_paths, redact_sensitive_text,
    redact_sensitive_text_untruncated, redact_spans, redact_text_secrets_untruncated_json,
    redact_url_userinfo, redact_url_value, scan_secret_spans,
    strip_untrusted_control_and_bidi_chars, truncate_preview,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expect {
    Clean,
    Masked,
    Whole,
}

struct CorpusCase {
    name: String,
    kind: String,
    expect: Expect,
    input: String,
    output: String,
}

fn parse_case(path: &Path) -> CorpusCase {
    let raw = fs::read_to_string(path).expect("read case file");
    let (header, rest) = raw
        .split_once("\n--- input\n")
        .unwrap_or_else(|| panic!("missing '--- input' in {}", path.display()));
    let (input, output_raw) = rest
        .split_once("\n--- output\n")
        .unwrap_or_else(|| panic!("missing '--- output' in {}", path.display()));
    let output = output_raw.strip_suffix('\n').unwrap_or(output_raw);

    let mut kind = None;
    let mut expect = None;
    for line in header.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let (k, v) = trimmed
            .split_once('=')
            .unwrap_or_else(|| panic!("bad header line '{trimmed}' in {}", path.display()));
        match k.trim() {
            "kind" => kind = Some(v.trim().to_string()),
            "expect" => {
                expect = Some(match v.trim() {
                    "clean" => Expect::Clean,
                    "masked" => Expect::Masked,
                    "whole" => Expect::Whole,
                    other => panic!("unknown expect '{other}' in {}", path.display()),
                });
            }
            other => panic!("unknown header key '{other}' in {}", path.display()),
        }
    }

    CorpusCase {
        name: path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("unknown")
            .to_string(),
        kind: kind.unwrap_or_else(|| panic!("missing kind in {}", path.display())),
        expect: expect.unwrap_or_else(|| panic!("missing expect in {}", path.display())),
        input: input.to_string(),
        output: output.to_string(),
    }
}

fn fold_ws_for_recheck(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_space = false;
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if matches!(ch, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}') {
            if ch == '\r' && chars.peek() == Some(&'\n') {
                chars.next();
            }
            out.push('\n');
            prev_space = false;
        } else if ch.is_whitespace()
            || matches!(
                ch,
                '\u{200B}' | '\u{200C}' | '\u{200D}' | '\u{2060}' | '\u{FEFF}'
            )
        {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn load_cases() -> Vec<CorpusCase> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/corpus/cases");
    let mut paths: Vec<PathBuf> = fs::read_dir(&dir)
        .unwrap_or_else(|e| panic!("read corpus dir {}: {e}", dir.display()))
        .filter_map(|entry| {
            let p = entry.ok()?.path();
            (p.extension().and_then(|s| s.to_str()) == Some("case")).then_some(p)
        })
        .collect();
    paths.sort();
    assert!(
        paths.len() >= 50,
        "expected comprehensive corpus (>= 50 cases), found {}",
        paths.len()
    );
    paths.into_iter().map(|p| parse_case(&p)).collect()
}

#[test]
fn fixed_regression_corpus_satisfies_all_five_shared_assertions() {
    let cases = load_cases();
    let required_kinds = [
        "pem_block",
        "netrc",
        "api_key_prefix",
        "xoxe",
        "bearer",
        "sensitive_kv",
        "debug_endpoint",
        "jwt",
        "encoded_json_blob",
        "idempotence",
        "whitespace",
        "self_improvement_parity",
    ];
    for req in required_kinds {
        assert!(
            cases.iter().any(|c| c.kind == req),
            "missing required corpus kind '{req}'"
        );
    }

    for case in &cases {
        let out_static = redact_spans(&case.input, MarkerStyle::Static);
        let out_sha = redact_spans(&case.input, MarkerStyle::Sha256);
        let out_redacted_text = RedactedText::redact(&case.input);
        assert_eq!(
            out_sha.as_str(),
            out_redacted_text.as_str(),
            "[{}] RedactedText::redact must match redact_spans(Sha256)",
            case.name
        );

        assert_eq!(
            out_static.as_str(),
            case.output,
            "[{}] exact masked output mismatch",
            case.name
        );

        let inspect_input = inspect_chat_markdown_for_persistence(&case.input);
        let scan_input = scan_secret_spans(&case.input);
        let is_dirty_inspect = inspect_input != SecretVerdict::Clean;
        let is_dirty_scan = !scan_input.spans.is_empty() || scan_input.fail_closed;
        let expected_dirty = case.expect != Expect::Clean;
        assert_eq!(
            is_dirty_inspect, expected_dirty,
            "[{}] inspect(input) dirty mismatch: verdict={inspect_input:?}",
            case.name
        );
        assert_eq!(
            is_dirty_scan, expected_dirty,
            "[{}] scan_secret_spans(input) dirty mismatch: scan={scan_input:?}",
            case.name
        );

        let reredact_static = redact_spans(out_static.as_str(), MarkerStyle::Static);
        assert_eq!(
            reredact_static.as_str(),
            out_static.as_str(),
            "[{}] static redaction must be idempotent",
            case.name
        );
        let reredact_sha = redact_spans(out_sha.as_str(), MarkerStyle::Sha256);
        assert_eq!(
            reredact_sha.as_str(),
            out_sha.as_str(),
            "[{}] sha256 redaction must be idempotent",
            case.name
        );

        assert_eq!(
            inspect_chat_markdown_for_persistence(out_static.as_str()),
            SecretVerdict::Clean,
            "[{}] static output must pass inspect",
            case.name
        );
        assert!(
            inspect_text_clean(out_static.as_str()).is_ok(),
            "[{}] static output must pass inspect_text_clean",
            case.name
        );
        assert!(
            inspect_text_clean(out_sha.as_str()).is_ok(),
            "[{}] sha256 output must pass inspect_text_clean",
            case.name
        );

        for (label, rendered) in [
            ("static", out_static.as_str()),
            ("sha256", out_sha.as_str()),
        ] {
            let folded = fold_ws_for_recheck(rendered);
            let folded_scan = scan_secret_spans(&folded);
            assert!(
                folded_scan.spans.is_empty() && !folded_scan.fail_closed,
                "[{}] {label} whitespace-collapsed recheck was not clean: {folded_scan:?} on '{folded}'",
                case.name
            );
            assert!(
                inspect_text_clean(&folded).is_ok(),
                "[{}] {label} whitespace-collapsed output failed inspect_text_clean",
                case.name
            );
        }

        if case.expect == Expect::Clean {
            assert_eq!(
                out_static.as_str(),
                case.input,
                "[{}] clean input must remain unchanged (static)",
                case.name
            );
            assert_eq!(
                out_sha.as_str(),
                case.input,
                "[{}] clean input must remain unchanged (sha256)",
                case.name
            );
        } else {
            assert!(
                out_sha.as_str().contains("[REDACTED sha256:"),
                "[{}] dirty input must contain sha256 marker: {}",
                case.name,
                out_sha.as_str()
            );
        }
    }
}

#[test]
fn g8a_bearer_span_masking_falls_back_to_whole_marker_when_hidden_bearer_survives() {
    let normal = "Use Bearer\u{00a0}secretToken9999 in header";
    let masked = redact_spans(normal, MarkerStyle::Static);
    assert_eq!(masked.as_str(), "Use Bearer\u{00a0}[REDACTED] in header");

    let encoded = "curl -H Bearer%20hiddenSecret12345 https://example.test";
    let fallback = redact_spans(encoded, MarkerStyle::Static);
    assert_eq!(fallback.as_str(), "[REDACTED]");
    assert!(inspect_text_clean(fallback.as_str()).is_ok());

    let escaped_json = r#"{"h":"Bearer\u0020escapedSecret1234"}"#;
    let escaped_fallback = redact_spans(escaped_json, MarkerStyle::Static);
    assert_eq!(escaped_fallback.as_str(), "[REDACTED]");
    assert!(inspect_text_clean(escaped_fallback.as_str()).is_ok());
}

#[test]
fn unified_sensitive_key_table_covers_mcp_and_self_improvement_keys_without_id_false_positives() {
    for sensitive in [
        "key",
        "password",
        "passwd",
        "pwd",
        "PWD",
        "OLDPWD",
        "secret",
        "token",
        "api_key",
        "apiKey",
        "access_key",
        "private_key",
        "authorization",
        "bearer",
        "credential",
        "client_secret",
        "signing_key",
        "vault_ref",
        "passphrase",
        "webSocketDebuggerUrl",
    ] {
        assert!(
            af_redact::is_sensitive_key(sensitive),
            "expected sensitive key '{sensitive}'"
        );
        assert!(
            af_redact::is_sensitive_json_key(sensitive),
            "expected sensitive json key '{sensitive}'"
        );
    }

    for safe in [
        "id",
        "botId",
        "noteId",
        "skillId",
        "projectId",
        "sessionId",
        "runId",
        "code",
        "statusCode",
        "reasonCode",
        "inputTokens",
        "outputTokens",
        "estimatedTokens",
        "tokensUsed",
        "tokenBudget",
        "tokenCount",
        "memoryTokenCap",
        "has_token",
        "is_secret_enabled",
    ] {
        assert!(
            !af_redact::is_sensitive_key(safe),
            "unexpected false positive on safe key '{safe}'"
        );
    }

    assert!(!af_redact::is_sensitive_key_value("PWD", "/Users/dev/work"));
    assert!(!af_redact::is_sensitive_key_value("OLDPWD", "/tmp/prev"));
    assert!(af_redact::is_sensitive_key_value("PWD", "not_a_path"));
    assert!(af_redact::is_sensitive_key_value("pwd", "/Users/dev/work"));
    assert!(af_redact::is_sensitive_key_value("oldpwd", "/tmp/prev"));

    let key_json = r#"{"key":"k_live_value_1"}"#;
    assert!(matches!(
        inspect_text_for_persistence(key_json),
        SecretVerdict::Sensitive { .. }
    ));
    assert!(matches!(
        inspect_json_for_persistence(key_json),
        SecretVerdict::Sensitive { .. }
    ));
    let key_scan = scan_secret_spans(key_json);
    assert!(!key_scan.spans.is_empty());
    let key_rt = RedactedText::redact(key_json);
    let key_preview = redact_sensitive_text(key_json);
    let key_untrunc = redact_sensitive_text_untruncated(key_json);
    for out in [key_rt.as_str(), key_preview.as_str(), key_untrunc.as_str()] {
        assert!(!out.contains("k_live_value_1"), "leaked in {out}");
        assert!(out.contains("[REDACTED sha256:"), "missing marker in {out}");
        assert!(inspect_text_clean(out).is_ok(), "dirty output {out}");
    }

    let pwd_path_json = r#"{"PWD":"/Users/dev/work"}"#;
    assert_eq!(
        inspect_text_for_persistence(pwd_path_json),
        SecretVerdict::Clean
    );
    assert_eq!(
        inspect_json_for_persistence(pwd_path_json),
        SecretVerdict::Clean
    );
    assert_eq!(redact_sensitive_text(pwd_path_json), pwd_path_json);
    assert_eq!(RedactedText::redact(pwd_path_json).as_str(), pwd_path_json);
}

#[test]
fn p1_parity_holds_for_unicode_whitespace_zwsp_splitting_and_benign_prose() {
    for (dirty, leak) in [
        ("password\u{00a0}=\u{00a0}hunter2", "hunter2"),
        ("sk-\u{200b}abcdefghijklmnop1234", "abcdefghijklmnop1234"),
        ("pass\u{200b}word=hunter2", "hunter2"),
        (r#"{"key":"k_live_value_1"}"#, "k_live_value_1"),
        ("{\"pass\u{200b}word\":\"hunter2\"}", "hunter2"),
        (r#"{"pass\u200Bword":"hunter2"}"#, "hunter2"),
        ("Bear\u{200b}er%20abcdefghijklmnop", "abcdefghijklmnop"),
        ("api_key = abc\u{200b}XYZsecret", "XYZsecret"),
        ("api_key: abc\u{200b}XYZsecret", "XYZsecret"),
        ("Bearer abcdefgh\u{200b}XYZsecret", "XYZsecret"),
        (
            "file npm_1234567890abcdef1234567890abcdef1234.tgz done",
            "1234567890abcdef",
        ),
    ] {
        let scan = scan_secret_spans(dirty);
        let verdict = inspect_text_for_persistence(dirty);
        assert!(
            !scan.spans.is_empty() || scan.fail_closed,
            "scan_secret_spans missed '{dirty}'"
        );
        assert_ne!(
            verdict,
            SecretVerdict::Clean,
            "inspect_text_for_persistence missed '{dirty}'"
        );
        if dirty.starts_with('{') {
            assert_ne!(
                inspect_json_for_persistence(dirty),
                SecretVerdict::Clean,
                "inspect_json_for_persistence missed '{dirty}'"
            );
        }
        let redacted = RedactedText::redact(dirty);
        assert!(inspect_text_clean(redacted.as_str()).is_ok());
        assert!(
            !redacted.as_str().contains(leak),
            "RedactedText leaked '{leak}' in '{}'",
            redacted.as_str()
        );
        let preview = redact_sensitive_text_untruncated(dirty);
        assert!(
            !preview.contains(leak),
            "redact_sensitive_text_untruncated leaked '{leak}' in '{preview}'"
        );
    }

    for benign in [
        "the default login password is shown",
        "Use the machine learning login flow",
        "npm_config_registry=foo",
        "aizawa-sensei-was-here",
        "pypi-uploader-tooling",
    ] {
        let scan = scan_secret_spans(benign);
        assert!(
            scan.spans.is_empty() && !scan.fail_closed,
            "false positive in scan_secret_spans on '{benign}': {scan:?}"
        );
        assert_eq!(
            inspect_text_for_persistence(benign),
            SecretVerdict::Clean,
            "false positive in inspect_text_for_persistence on '{benign}'"
        );
        assert_eq!(RedactedText::redact(benign).as_str(), benign);
        assert_eq!(redact_sensitive_text_untruncated(benign), benign);
    }
}

#[test]
fn a_password_followed_by_prose_is_masked_and_the_prose_survives() {
    let redacted = RedactedText::redact(
        "reviewer Password: hunter2-review verified, db_pwd: s3cret then retry",
    );
    assert!(!redacted.as_str().contains("hunter2"));
    assert!(!redacted.as_str().contains("s3cret"));
    assert!(redacted.as_str().contains(" verified, db_pwd: "));
    assert!(redacted.as_str().ends_with(" then retry"));
}

fn static_redaction(input: &str) -> String {
    redact_spans(input, MarkerStyle::Static).into_inner()
}

#[test]
fn a_begin_header_followed_by_multibyte_text_is_still_judged() {
    for pad in ["", "a", "ab"] {
        let tail = format!("{pad}{}", "가".repeat(60));
        let headed = format!("앞 -----BEGIN PRIVATE KEY-----{tail}");
        assert_eq!(static_redaction(&headed), "앞 [REDACTED]");
        let prose = format!("앞 -----BEGIN {tail}");
        assert_eq!(static_redaction(&prose), prose);
    }
    for label_len in [121, 122] {
        let label = format!("{} PRIVATE KEY", "A".repeat(label_len - 12));
        let input = format!("-----BEGIN {label}-----가나다");
        assert_eq!(static_redaction(&input), "[REDACTED]");
    }
}

#[test]
fn an_end_header_followed_by_multibyte_text_is_still_judged() {
    let opened = format!("-----BEGIN PRIVATE KEY-----\n{}\n", "A".repeat(128));
    for pad in ["", "a", "ab"] {
        let tail = format!("{pad}{}", "가".repeat(60));
        let closed = format!("{opened}-----END PRIVATE KEY-----{tail}");
        assert_eq!(static_redaction(&closed), format!("[REDACTED]{tail}"));
        let prose = format!("{opened}-----END {tail}");
        assert_eq!(static_redaction(&prose), "[REDACTED]");
    }
}

#[test]
fn a_debug_endpoint_scan_accepts_multibyte_text() {
    let prose = "/devtools/ 주소를 확인해요";
    assert_eq!(static_redaction(prose), prose);
    assert_eq!(
        static_redaction("한글 ws://127.0.0.1:9222/devtools/page/PAGEID9999 뒤"),
        "한글 ws://127.0.0.1:9222/devtools/page/[REDACTED] 뒤"
    );
}

#[test]
fn header_and_endpoint_results_stay_the_same_where_every_cut_is_a_char_boundary() {
    let longest_label = format!("{} PRIVATE KEY", "A".repeat(111));
    let oversized_label = format!("{} PRIVATE KEY", "A".repeat(112));
    for (input, expected) in [
        (
            "앞 -----BEGIN PRIVATE KEY----- 본문 -----END PRIVATE KEY----- 뒤",
            "앞 [REDACTED] 뒤",
        ),
        ("앞 -----BEGIN RSA PRIVATE KEY-----\n뒤", "앞 [REDACTED]"),
        (
            "-----BEGIN OPENSSH PRIVATE KEY-----\n본문\n-----END OPENSSH PRIVATE KEY-----\n끝",
            "[REDACTED]\n끝",
        ),
        (
            "앞 -----BEGIN ENCRYPTED PRIVATE KEY-----\n본문\n-----END 다른 것-----\n뒤",
            "앞 [REDACTED]",
        ),
        (
            "ws://127.0.0.1:9222/devtools/page/가나다",
            "ws://127.0.0.1:9222/devtools/page/[REDACTED]",
        ),
    ] {
        assert_eq!(static_redaction(input), expected, "{input}");
    }
    for unchanged in [
        "앞 -----BEGIN CERTIFICATE-----\n본문\n-----END CERTIFICATE----- 뒤",
        "앞 -----BEGIN PRIVATE KEY 본문",
        "앞 -----BEGIN PRIVATE KEY\n----- 뒤",
        "앞 -----BEGIN 개인 PRIVATE KEY----- 뒤",
    ] {
        assert_eq!(static_redaction(unchanged), unchanged);
    }

    assert_eq!(
        static_redaction(&format!("-----BEGIN {longest_label}-----\n뒤")),
        "[REDACTED]"
    );
    let oversized_begin = format!("-----BEGIN {oversized_label}-----\n뒤");
    assert_eq!(static_redaction(&oversized_begin), oversized_begin);
    let opened = "-----BEGIN PRIVATE KEY----- 본문 ";
    assert_eq!(
        static_redaction(&format!("{opened}-----END {longest_label}----- 뒤")),
        "[REDACTED] 뒤"
    );
    assert_eq!(
        static_redaction(&format!("{opened}-----END {oversized_label}----- 뒤")),
        "[REDACTED]"
    );
}

const MIXED_FRAGMENTS: &[&str] = &[
    "-----BEGIN ",
    "-----END ",
    "PRIVATE KEY",
    "-----",
    "/devtools/",
    "/devtools/page/",
    "ws://",
    "wss://",
    "https://",
    "//",
    "@",
    "%40",
    "%3D",
    "%",
    "?",
    "&",
    "#",
    "=",
    ": ",
    "token",
    "password",
    "\"",
    "\\",
    "{",
    "}",
    "[",
    "]",
    "[REDACTED]",
    "[REDACTED sha256:0123456789ab]",
    "bearer ",
    "remote-image/",
    "machine ",
    "login ",
    "sk-",
    "eyJ",
    ".",
    "A",
    " ",
    "\n",
    "\t",
    "\u{200b}",
    "\u{3000}",
    "가",
    "비밀 값을 확인해요",
    "秘密鍵",
    "パスワード",
    "é",
    "🙂",
    "👨‍👩‍👧",
];

#[test]
fn mixed_script_inputs_do_not_panic_the_public_entry_points() {
    let mut state = 0x3164_u64;
    let mut pick = move |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % bound as u64) as usize
    };
    for _ in 0..200 {
        let count = pick(60);
        let input: String = (0..count)
            .map(|_| MIXED_FRAGMENTS[pick(MIXED_FRAGMENTS.len())])
            .collect();
        for style in [MarkerStyle::Static, MarkerStyle::Sha256] {
            let _ = redact_spans(&input, style);
        }
        let _ = scan_secret_spans(&input);
        let _ = inspect_text_for_persistence(&input);
        let _ = inspect_chat_markdown_for_persistence(&input);
        let _ = inspect_json_for_persistence(&input);
        let _ = redact_sensitive_text(&input);
        let _ = redact_sensitive_text_untruncated(&input);
        let _ = redact_text_secrets_untruncated_json(&input);
        let _ = redact_location_preview(&input);
        let _ = redact_header_preview("x-request-note", &input);
        let _ = redact_url_userinfo(&input);
        let _ = redact_url_value(&input);
        let _ = redact_query_string(&input);
        let _ = redact_remote_image_paths(&input);
        let _ = redact_json_path_for_display(&input);
        let _ = path_has_sensitive_segment(&input);
        let _ = path_taints_children(&input);
        let _ = truncate_preview(&input, input.chars().count() / 2);
        let _ = core_token_pattern(&input);
        let _ = strip_untrusted_control_and_bidi_chars(&input, true);
    }
}
