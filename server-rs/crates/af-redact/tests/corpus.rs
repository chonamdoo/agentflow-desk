use std::fs;
use std::path::{Path, PathBuf};

use af_redact::{
    MarkerStyle, RedactedText, SecretVerdict, inspect_chat_markdown_for_persistence,
    inspect_text_clean, redact_spans, scan_secret_spans,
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
}
