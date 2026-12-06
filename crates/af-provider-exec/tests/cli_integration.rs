#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use af_provider_exec::egress_ip;
use af_provider_exec::env;
use af_provider_exec::envelope;
use af_provider_exec::harness;
use af_provider_exec::json::{self, JsonValue};
use af_provider_exec::lock::{self, VerifyLockRequest};
use af_provider_exec::mcp_redact;
use af_provider_exec::rpc;
use af_provider_exec::scope;
use af_provider_exec::sha256;
use af_provider_exec::shim_report;
use af_provider_exec::skill_manifest;

const PARITY_FIXTURE_JSON: &str = include_str!("fixtures/provider-exec-parity.json");

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_af-provider-exec")
}

fn bench_bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_af-provider-exec-bench")
}

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-provider-exec-it-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn write_executable(path: &Path, content: &[u8]) {
    fs::write(path, content).expect("write");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(path).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).expect("chmod");
    }
}

#[test]
fn cli_sha256_file_stdin_and_safety_guards() {
    let dir = temp_dir("sha256");
    let file = dir.join("sample.txt");
    fs::write(&file, b"abc").expect("write");

    let file_out = Command::new(bin_path())
        .args(["sha256", "--file"])
        .arg(&file)
        .output()
        .expect("run sha256 --file");
    assert!(file_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&file_out.stdout).trim(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let secret = dir.join(".env");
    fs::write(&secret, b"SECRET=1").expect("write secret");
    let secret_out = Command::new(bin_path())
        .args(["sha256", "--file"])
        .arg(&secret)
        .output()
        .expect("run sha256 --file secret");
    assert!(!secret_out.status.success());
    let secret_err =
        json::parse(String::from_utf8_lossy(&secret_out.stderr).trim()).expect("error json");
    assert_eq!(
        secret_err
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("forbidden_path")
    );

    #[cfg(unix)]
    {
        let dev_zero = Command::new(bin_path())
            .args(["sha256", "--file", "/dev/zero"])
            .output()
            .expect("run sha256 /dev/zero");
        assert!(!dev_zero.status.success());
        let zero_err =
            json::parse(String::from_utf8_lossy(&dev_zero.stderr).trim()).expect("error json");
        assert_eq!(
            zero_err
                .as_object()
                .and_then(|m| m.get("code"))
                .and_then(JsonValue::as_str),
            Some("not_a_file")
        );

        let fifo = dir.join("pipe.fifo");
        let mkfifo_status = Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("run mkfifo");
        assert!(mkfifo_status.success());
        let fifo_out = Command::new(bin_path())
            .args(["sha256", "--file"])
            .arg(&fifo)
            .output()
            .expect("run sha256 on fifo");
        assert!(!fifo_out.status.success());
        let fifo_err =
            json::parse(String::from_utf8_lossy(&fifo_out.stderr).trim()).expect("error json");
        assert_eq!(
            fifo_err
                .as_object()
                .and_then(|m| m.get("code"))
                .and_then(JsonValue::as_str),
            Some("not_a_file")
        );
    }

    let mut child = Command::new(bin_path())
        .args(["sha256", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn sha256 --stdin");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"abc")
        .expect("write stdin");
    let stdin_out = child.wait_with_output().expect("wait");
    assert!(stdin_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&stdin_out.stdout).trim(),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_verify_lock_passes_and_rejects_min_version_and_bad_cases() {
    let dir = temp_dir("verify-lock");
    let af_bin = dir.join("af-bin");
    write_executable(&af_bin, b"#!/bin/sh\nexit 0\n");

    let tool = dir.join("codex-bin");
    let payload = b"#!/bin/sh\nexit 0\n";
    write_executable(&tool, payload);
    let digest = sha256::digest_hex(payload);

    let lock = format!(
        r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"codex":{{"path":"{}","sha256":"{}"}}}}}}"#,
        af_bin.display(),
        tool.display(),
        digest
    );
    fs::write(dir.join("tools.lock.json"), lock).expect("write lock");

    let ok_out = Command::new(bin_path())
        .args(["verify-lock", "--state-root"])
        .arg(&dir)
        .args(["--provider", "codex"])
        .output()
        .expect("run verify-lock");
    assert!(ok_out.status.success());
    let parsed = json::parse(String::from_utf8_lossy(&ok_out.stdout).trim()).expect("json");
    let obj = parsed.as_object().expect("object");
    assert_eq!(obj.get("verified"), Some(&JsonValue::Bool(true)));
    assert!(obj.contains_key("af_canonical_path"));

    let rejected_flag = Command::new(bin_path())
        .args(["verify-lock", "--state-root"])
        .arg(&dir)
        .args(["--provider", "codex", "--min-version", "2.0.0"])
        .output()
        .expect("run verify-lock --min-version");
    assert!(!rejected_flag.status.success());
    let flag_err =
        json::parse(String::from_utf8_lossy(&rejected_flag.stderr).trim()).expect("error json");
    assert_eq!(
        flag_err
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_args")
    );

    let non_exec = dir.join("codex-noexec");
    fs::write(&non_exec, payload).expect("write non-exec");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&non_exec).expect("meta").permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec, perms).expect("chmod");
        let bad_lock = format!(
            r#"{{"schema":1,"af":{{"path":"{}"}},"providers":{{"codex":{{"path":"{}","sha256":"{}"}}}}}}"#,
            af_bin.display(),
            non_exec.display(),
            digest
        );
        fs::write(dir.join("tools.lock.json"), bad_lock).expect("write lock");
        let bad_out = Command::new(bin_path())
            .args(["verify-lock", "--state-root"])
            .arg(&dir)
            .args(["--provider", "codex"])
            .output()
            .expect("run verify-lock non-exec");
        assert!(!bad_out.status.success());
        let err_json =
            json::parse(String::from_utf8_lossy(&bad_out.stderr).trim()).expect("error json");
        assert_eq!(
            err_json
                .as_object()
                .and_then(|m| m.get("code"))
                .and_then(JsonValue::as_str),
            Some("not_executable")
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_check_scope_enforces_three_tiers() {
    let ok_scoped = Command::new(bin_path())
        .args(["check-scope", "--provider", "claude", "--scoped"])
        .output()
        .expect("run check-scope");
    assert!(ok_scoped.status.success());

    let ok_agy_unscoped = Command::new(bin_path())
        .args(["check-scope", "--provider", "agy"])
        .output()
        .expect("run check-scope agy unscoped");
    assert!(ok_agy_unscoped.status.success());

    let bad_agy_scoped = Command::new(bin_path())
        .args(["check-scope", "--provider", "agy", "--scoped"])
        .output()
        .expect("run check-scope agy scoped");
    assert!(!bad_agy_scoped.status.success());
    let agy_json =
        json::parse(String::from_utf8_lossy(&bad_agy_scoped.stderr).trim()).expect("json");
    assert_eq!(
        agy_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("unsupported")
    );

    let retired_gemini = Command::new(bin_path())
        .args(["check-scope", "--provider", "gemini", "--scoped"])
        .output()
        .expect("run check-scope gemini");
    assert!(!retired_gemini.status.success());
    let err_json =
        json::parse(String::from_utf8_lossy(&retired_gemini.stderr).trim()).expect("json");
    assert_eq!(
        err_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("unknown_provider")
    );
}

#[test]
fn cli_sanitize_env_requires_explicit_mode_and_handles_non_utf8_vars() {
    let missing_mode = Command::new(bin_path())
        .arg("sanitize-env")
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("run sanitize-env without mode");
    assert!(!missing_mode.status.success());
    let mode_err =
        json::parse(String::from_utf8_lossy(&missing_mode.stderr).trim()).expect("error json");
    assert_eq!(
        mode_err
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_args")
    );

    let mut env_child = Command::new(bin_path())
        .args([
            "sanitize-env",
            "--stdin",
            "--allow",
            "xai_api_key",
            "--allow",
            "CUSTOM_KEEP",
            "--strip",
            "lang",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn sanitize-env");
    env_child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(br#"{"PATH":"/bin","LANG":"en_US.UTF-8","CUSTOM_KEEP":"1","OPENAI_API_KEY":"s","XAI_API_KEY":"k","LD_PRELOAD":"/evil.so","PROXY_AUTH":"p","CODEDEN_HOME":"/cd"}"#)
        .expect("write");
    let env_out = env_child.wait_with_output().expect("wait");
    assert!(env_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&env_out.stdout).trim(),
        r#"{"CUSTOM_KEEP":"1","PATH":"/bin","XAI_API_KEY":"k"}"#
    );

    #[cfg(unix)]
    {
        let non_utf8_val = std::ffi::OsStr::from_bytes(b"bad-\xff-\xfe");
        let non_utf8_out = Command::new(bin_path())
            .args(["sanitize-env", "--from-env"])
            .env_clear()
            .env("PATH", "/usr/bin")
            .env("NON_UTF8_VAR", non_utf8_val)
            .env("OPENAI_API_KEY", "secret")
            .output()
            .expect("run sanitize-env --from-env with non-utf8");
        assert!(non_utf8_out.status.success());
        assert_eq!(
            String::from_utf8_lossy(&non_utf8_out.stdout).trim(),
            r#"{"PATH":"/usr/bin"}"#
        );
    }
}

#[test]
fn cli_resolve_harness_and_frame_rpc() {
    let harness_out = Command::new(bin_path())
        .args(["resolve-harness", "--harness", "agy"])
        .output()
        .expect("run resolve-harness");
    assert!(harness_out.status.success());
    let harness_json =
        json::parse(String::from_utf8_lossy(&harness_out.stdout).trim()).expect("json");
    let harness_obj = harness_json.as_object().expect("object");
    assert_eq!(harness_obj.get("spawnable"), Some(&JsonValue::Bool(true)));
    assert_eq!(
        harness_obj.get("kind").and_then(JsonValue::as_str),
        Some("provider")
    );

    let mut rpc_child = Command::new(bin_path())
        .args(["frame-rpc", "--max-line-bytes", "64"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn frame-rpc");
    rpc_child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(b"[noise] starting\n{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
        .expect("write");
    let rpc_out = rpc_child.wait_with_output().expect("wait");
    assert!(rpc_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&rpc_out.stdout).trim(),
        r#"{"id":1,"jsonrpc":"2.0","method":"ping"}"#
    );

    let mut huge_child = Command::new(bin_path())
        .args(["frame-rpc", "--max-line-bytes", "32"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn huge frame-rpc");
    let _ = huge_child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(&[b'x'; 128]);
    let huge_out = huge_child.wait_with_output().expect("wait");
    assert!(!huge_out.status.success());
    let err_json = json::parse(String::from_utf8_lossy(&huge_out.stderr).trim()).expect("json");
    assert_eq!(
        err_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("line_too_long")
    );

    let bad_bound = Command::new(bin_path())
        .args(["frame-rpc", "--max-line-bytes", "999999999"])
        .output()
        .expect("run frame-rpc over max bound");
    assert!(!bad_bound.status.success());
    let bound_err =
        json::parse(String::from_utf8_lossy(&bad_bound.stderr).trim()).expect("error json");
    assert_eq!(
        bound_err
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_args")
    );
}

#[test]
fn cli_http_endpoint_harnesses_resolve_and_refuse_scope() {
    for (input, expected_harness, expected_aliases) in [
        (
            "openai-compat",
            "openai-compat",
            vec!["openai-compat", "openai_compat"],
        ),
        (
            "openai_compat",
            "openai-compat",
            vec!["openai-compat", "openai_compat"],
        ),
        ("http-media", "http-media", vec!["http-media", "http_media"]),
        ("http_media", "http-media", vec!["http-media", "http_media"]),
    ] {
        let out = Command::new(bin_path())
            .args(["resolve-harness", "--harness", input])
            .output()
            .expect("run resolve-harness for http endpoint");
        assert!(out.status.success(), "resolve-harness failed for {input}");
        let parsed = json::parse(String::from_utf8_lossy(&out.stdout).trim()).expect("json");
        let obj = parsed.as_object().expect("object");
        assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
        assert_eq!(
            obj.get("harness").and_then(JsonValue::as_str),
            Some(expected_harness)
        );
        assert_eq!(obj.get("provider_id"), Some(&JsonValue::Null));
        assert_eq!(obj.get("tier"), Some(&JsonValue::Null));
        assert_eq!(obj.get("spawnable"), Some(&JsonValue::Bool(false)));
        assert_eq!(
            obj.get("kind").and_then(JsonValue::as_str),
            Some("http_endpoint")
        );
        let actual_aliases: Vec<&str> = as_array(&parsed, "aliases")
            .iter()
            .map(|v| v.as_str().expect("alias string"))
            .collect();
        assert_eq!(actual_aliases, expected_aliases);
    }

    for provider in ["openai-compat", "http-media"] {
        for args in [
            vec!["check-scope", "--provider", provider],
            vec!["check-scope", "--provider", provider, "--scoped"],
        ] {
            let out = Command::new(bin_path())
                .args(&args)
                .output()
                .expect("run check-scope for http endpoint");
            assert_eq!(
                out.status.code(),
                Some(2),
                "check-scope must refuse {args:?}"
            );
            let err_json =
                json::parse(String::from_utf8_lossy(&out.stderr).trim()).expect("err json");
            let err_obj = err_json.as_object().expect("error object");
            assert_eq!(err_obj.get("ok"), Some(&JsonValue::Bool(false)));
            assert_eq!(
                err_obj.get("code").and_then(JsonValue::as_str),
                Some("unknown_provider")
            );
        }
    }
}

fn as_array<'a>(val: &'a JsonValue, field: &str) -> &'a Vec<JsonValue> {
    match val.as_object().and_then(|m| m.get(field)) {
        Some(JsonValue::Array(arr)) => arr,
        _ => panic!("missing array field {field}"),
    }
}

fn as_string_map(val: &JsonValue) -> BTreeMap<String, String> {
    let obj = val.as_object().expect("json object");
    obj.iter()
        .map(|(k, v)| (k.clone(), v.as_str().expect("string value").to_string()))
        .collect()
}

fn as_string_set(val: Option<&JsonValue>) -> BTreeSet<String> {
    match val {
        Some(JsonValue::Array(items)) => items
            .iter()
            .map(|v| v.as_str().expect("string").to_string())
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn substitute_placeholders(val: &JsonValue, vars: &BTreeMap<String, String>) -> JsonValue {
    match val {
        JsonValue::String(s) => {
            let mut replaced = s.clone();
            for (k, v) in vars {
                replaced = replaced.replace(k, v);
            }
            JsonValue::String(replaced)
        }
        JsonValue::Array(items) => JsonValue::Array(
            items
                .iter()
                .map(|item| substitute_placeholders(item, vars))
                .collect(),
        ),
        JsonValue::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), substitute_placeholders(v, vars));
            }
            JsonValue::Object(out)
        }
        other => other.clone(),
    }
}

#[test]
fn parity_fixture_self_test_matches_env_lock_secret_scope_and_harness() {
    let root = json::parse(PARITY_FIXTURE_JSON).expect("valid parity json");

    for case in as_array(&root, "envCases") {
        let obj = case.as_object().expect("envCase object");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let base = as_string_map(obj.get("base").expect("base"));
        let allow = as_string_set(obj.get("allowKeys"));
        let strip = as_string_set(obj.get("stripKeys"));
        let expected = as_string_map(obj.get("expected").expect("expected"));

        let actual = env::sanitize_map(&base, &allow, &strip);
        assert_eq!(actual, expected, "envCase '{name}' mismatch");
    }

    let dir = temp_dir("parity-lock");
    let state_root = dir.join("state");
    fs::create_dir_all(&state_root).expect("state_root");
    let af_bin = dir.join("af");
    write_executable(&af_bin, b"#!/bin/sh\nexit 0\n");
    let provider_payload = b"#!/bin/sh\nexit 0\n";
    let provider_bin = dir.join("claude");
    write_executable(&provider_bin, provider_payload);
    let provider_sha = sha256::digest_hex(provider_payload);

    let non_exec_payload = b"plain-data";
    let non_exec_bin = dir.join("noexec");
    fs::write(&non_exec_bin, non_exec_payload).expect("write non-exec");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&non_exec_bin).expect("meta").permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec_bin, perms).expect("chmod");
    }
    let non_exec_sha = sha256::digest_hex(non_exec_payload);

    let secret_dir = dir.join(".claude");
    fs::create_dir_all(&secret_dir).expect("secret dir");
    let secret_target = secret_dir.join("auth.json");
    let secret_payload = b"#!/bin/sh\nexit 0\n";
    write_executable(&secret_target, secret_payload);
    let secret_sha = sha256::digest_hex(secret_payload);

    let af_symlink = dir.join("af-link");
    let provider_symlink = dir.join("claude-link");
    let secret_symlink = dir.join("innocent-link");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&af_bin, &af_symlink).expect("af symlink");
        std::os::unix::fs::symlink(&provider_bin, &provider_symlink).expect("provider symlink");
        std::os::unix::fs::symlink(&secret_target, &secret_symlink).expect("secret symlink");
    }
    #[cfg(not(unix))]
    {
        write_executable(&af_symlink, b"#!/bin/sh\nexit 0\n");
        write_executable(&provider_symlink, provider_payload);
        write_executable(&secret_symlink, secret_payload);
    }

    let subdir = dir.join("subdir");
    fs::create_dir_all(&subdir).expect("subdir");

    let vars = BTreeMap::from([
        ("$AF_BIN".to_string(), af_bin.to_string_lossy().into_owned()),
        (
            "$AF_SYMLINK".to_string(),
            af_symlink.to_string_lossy().into_owned(),
        ),
        (
            "$PROVIDER_BIN".to_string(),
            provider_bin.to_string_lossy().into_owned(),
        ),
        (
            "$PROVIDER_SYMLINK".to_string(),
            provider_symlink.to_string_lossy().into_owned(),
        ),
        ("$PROVIDER_SHA256".to_string(), provider_sha),
        (
            "$NON_EXEC_BIN".to_string(),
            non_exec_bin.to_string_lossy().into_owned(),
        ),
        ("$NON_EXEC_SHA256".to_string(), non_exec_sha),
        (
            "$SECRET_SYMLINK".to_string(),
            secret_symlink.to_string_lossy().into_owned(),
        ),
        ("$SECRET_SHA256".to_string(), secret_sha),
        (
            "$DIR_PATH".to_string(),
            subdir.to_string_lossy().into_owned(),
        ),
    ]);

    for case in as_array(&root, "lockCases") {
        let obj = case.as_object().expect("lockCase object");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        #[cfg(not(unix))]
        if name.contains("non_executable") || name.contains("secret_symlink") {
            continue;
        }
        let provider = obj
            .get("provider")
            .and_then(JsonValue::as_str)
            .expect("provider");
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let lock_val = substitute_placeholders(obj.get("lock").expect("lock"), &vars);
        fs::write(
            state_root.join("tools.lock.json"),
            lock_val.to_json_string(),
        )
        .expect("write lock");

        let res = lock::verify_lock(&VerifyLockRequest {
            state_root: state_root.clone(),
            provider: provider.to_string(),
        });
        if expect_ok {
            let receipt = res.unwrap_or_else(|e| panic!("lockCase '{name}' failed: {e:?}"));
            assert_eq!(
                receipt.as_object().and_then(|m| m.get("verified")),
                Some(&JsonValue::Bool(true)),
                "lockCase '{name}'"
            );
        } else {
            let expected_code = obj
                .get("rustErrorCode")
                .and_then(JsonValue::as_str)
                .expect("rustErrorCode");
            let err = res.expect_err(&format!("lockCase '{name}' should fail"));
            assert_eq!(err.code, expected_code, "lockCase '{name}' error code");
        }
    }

    for case in as_array(&root, "secretPathCases") {
        let obj = case.as_object().expect("secretPathCase");
        let path_str = obj.get("path").and_then(JsonValue::as_str).expect("path");
        let forbidden = matches!(obj.get("forbidden"), Some(JsonValue::Bool(true)));
        assert_eq!(
            lock::is_forbidden_secret_path_with_login_dirs(Path::new(path_str), &[]),
            forbidden,
            "secretPathCase '{path_str}'"
        );
    }

    for case in as_array(&root, "scopeCases") {
        let obj = case.as_object().expect("scopeCase");
        let provider = obj
            .get("provider")
            .and_then(JsonValue::as_str)
            .expect("provider");
        let scoped = matches!(obj.get("scoped"), Some(JsonValue::Bool(true)));
        let allowed = matches!(obj.get("allowed"), Some(JsonValue::Bool(true)));
        let expected_tier = obj.get("tier").and_then(JsonValue::as_str).expect("tier");
        assert_eq!(
            scope::tier_for_provider(provider).map(|t| t.as_str()),
            Some(expected_tier),
            "tier for {provider}"
        );
        assert_eq!(
            scope::check_scope(provider, scoped).is_ok(),
            allowed,
            "scopeCase {provider} scoped={scoped}"
        );
    }

    for case in as_array(&root, "harnessCases") {
        let obj = case.as_object().expect("harnessCase");
        let input = obj.get("input").and_then(JsonValue::as_str).expect("input");
        let expected_harness = obj
            .get("harness")
            .and_then(JsonValue::as_str)
            .expect("harness");
        let expected_provider = obj.get("providerId").and_then(JsonValue::as_str);
        let expected_kind = obj.get("kind").and_then(JsonValue::as_str).expect("kind");
        let expected_spawnable = matches!(obj.get("spawnable"), Some(JsonValue::Bool(true)));

        let entry = harness::resolve_harness(input).expect("resolve harness");
        assert_eq!(entry.harness, expected_harness);
        assert_eq!(entry.provider_id, expected_provider);
        assert_eq!(entry.kind, expected_kind);
        assert_eq!(entry.spawnable, expected_spawnable);
    }

    for case in as_array(&root, "scopeUnknownCases") {
        let obj = case.as_object().expect("scopeUnknownCase");
        let provider = obj
            .get("provider")
            .and_then(JsonValue::as_str)
            .expect("provider");
        let scoped = matches!(obj.get("scoped"), Some(JsonValue::Bool(true)));
        let expected_err = obj
            .get("rustErrorCode")
            .and_then(JsonValue::as_str)
            .expect("rustErrorCode");
        let err = scope::check_scope(provider, scoped).expect_err("unknown scope must fail");
        assert_eq!(err.code, expected_err);
    }

    let skill_dir = dir.join("skill");
    fs::create_dir_all(skill_dir.join("references")).expect("skill refs");
    let skill_md = b"# Skill\nBody\n";
    let ref_guide = b"Reference guide\n";
    let outside_txt = b"outside secret";
    let env_txt = b"SECRET=1\n";
    fs::write(skill_dir.join("SKILL.md"), skill_md).expect("SKILL.md");
    fs::write(skill_dir.join("references/guide.md"), ref_guide).expect("guide.md");
    fs::write(skill_dir.join(".env"), env_txt).expect(".env");
    let outside_file = dir.join("outside.txt");
    fs::write(&outside_file, outside_txt).expect("outside");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside_file, skill_dir.join("escape-link.md"))
        .expect("escape symlink");

    let skill_vars = BTreeMap::from([
        ("$SKILL_MD_SHA256".to_string(), sha256::digest_hex(skill_md)),
        ("$SKILL_MD_SIZE".to_string(), skill_md.len().to_string()),
        (
            "$REF_GUIDE_SHA256".to_string(),
            sha256::digest_hex(ref_guide),
        ),
        ("$REF_GUIDE_SIZE".to_string(), ref_guide.len().to_string()),
        (
            "$OUTSIDE_SHA256".to_string(),
            sha256::digest_hex(outside_txt),
        ),
        ("$OUTSIDE_SIZE".to_string(), outside_txt.len().to_string()),
        ("$ENV_SHA256".to_string(), sha256::digest_hex(env_txt)),
        ("$ENV_SIZE".to_string(), env_txt.len().to_string()),
    ]);

    fn coerce_size_numbers(val: JsonValue) -> JsonValue {
        match val {
            JsonValue::Array(items) => {
                JsonValue::Array(items.into_iter().map(coerce_size_numbers).collect())
            }
            JsonValue::Object(map) => {
                let mut out = BTreeMap::new();
                for (k, v) in map {
                    if k == "size"
                        && let Some(raw) = v.as_str()
                        && let Ok(n) = raw.parse::<u64>()
                    {
                        out.insert(k, JsonValue::u64(n));
                        continue;
                    }
                    out.insert(k, coerce_size_numbers(v));
                }
                JsonValue::Object(out)
            }
            other => other,
        }
    }

    for case in as_array(&root, "skillManifestCases") {
        let obj = case.as_object().expect("skillManifestCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        #[cfg(not(unix))]
        if name.contains("symlink") {
            continue;
        }
        let manifest_val = coerce_size_numbers(substitute_placeholders(
            obj.get("manifest").expect("manifest"),
            &skill_vars,
        ));
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let res =
            skill_manifest::verify_skill_manifest_str(&skill_dir, &manifest_val.to_json_string());
        if expect_ok {
            let ok = res.unwrap_or_else(|e| panic!("skillManifestCase '{name}' failed: {e:?}"));
            let verified = as_array(&ok, "verified");
            let actual_uris: Vec<&str> = verified
                .iter()
                .map(|v| {
                    v.as_object()
                        .and_then(|m| m.get("uri"))
                        .and_then(JsonValue::as_str)
                        .expect("uri")
                })
                .collect();
            let expected_uris: Vec<&str> = as_array(case, "expectedUris")
                .iter()
                .map(|v| v.as_str().expect("uri"))
                .collect();
            assert_eq!(actual_uris, expected_uris, "skillManifestCase '{name}'");
        } else {
            let expected_err = obj
                .get("errorCode")
                .and_then(JsonValue::as_str)
                .expect("errorCode");
            let err = res.expect_err(&format!("skillManifestCase '{name}' should fail"));
            assert_eq!(err.code, expected_err, "skillManifestCase '{name}'");
        }
    }

    for case in as_array(&root, "mcpRedactCases") {
        let obj = case.as_object().expect("mcpRedactCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let input = obj.get("input").expect("input").to_json_string();
        let expected = obj.get("expected").expect("expected");
        let actual = mcp_redact::redact_mcp_target_str(&input).expect("redact ok");
        assert_eq!(&actual, expected, "mcpRedactCase '{name}'");
    }

    for case in as_array(&root, "shimReportCases") {
        let obj = case.as_object().expect("shimReportCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let input_obj = obj
            .get("input")
            .and_then(JsonValue::as_object)
            .expect("input");
        let zero_days = input_obj
            .get("zeroDays")
            .and_then(JsonValue::as_i64)
            .expect("zeroDays");
        let input_str = obj.get("input").expect("input").to_json_string();
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let res = shim_report::compute_shim_report(zero_days, &input_str);
        if expect_ok {
            let actual = res.unwrap_or_else(|e| panic!("shimReportCase '{name}' failed: {e:?}"));
            let actual_obj = actual.as_object().expect("obj");
            let expected_obj = obj
                .get("expected")
                .and_then(JsonValue::as_object)
                .expect("expected");
            assert_eq!(
                actual_obj.get("window_days"),
                expected_obj.get("windowDays"),
                "shimReportCase '{name}' window_days"
            );
            assert_eq!(
                actual_obj.get("candidates"),
                expected_obj.get("candidates"),
                "shimReportCase '{name}' candidates"
            );
            assert_eq!(
                actual_obj.get("insufficient_exposure"),
                expected_obj.get("insufficientExposure"),
                "shimReportCase '{name}' insufficient_exposure"
            );
            assert_eq!(
                actual_obj.get("unknown_shims"),
                expected_obj.get("unknownShims"),
                "shimReportCase '{name}' unknown_shims"
            );
        } else {
            let expected_err = obj
                .get("errorCode")
                .and_then(JsonValue::as_str)
                .expect("errorCode");
            let err = res.expect_err(&format!("shimReportCase '{name}' should fail"));
            assert_eq!(err.code, expected_err, "shimReportCase '{name}'");
        }
    }

    for case in as_array(&root, "envelopeValidateCases") {
        let obj = case.as_object().expect("envelopeValidateCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let kind = obj.get("kind").and_then(JsonValue::as_str).expect("kind");
        let input_str = obj.get("input").expect("input").to_json_string();
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let res = envelope::validate_envelope_str(kind, &input_str);
        if expect_ok {
            let actual =
                res.unwrap_or_else(|e| panic!("envelopeValidateCase '{name}' failed: {e:?}"));
            let expected = obj.get("expected").expect("expected");
            assert_eq!(&actual, expected, "envelopeValidateCase '{name}'");
        } else {
            let expected_err = obj
                .get("errorCode")
                .and_then(JsonValue::as_str)
                .expect("errorCode");
            let err = res.expect_err(&format!("envelopeValidateCase '{name}' should fail"));
            assert_eq!(err.code, expected_err, "envelopeValidateCase '{name}'");
        }
    }

    for case in as_array(&root, "subscriptionStepCases") {
        let obj = case.as_object().expect("subscriptionStepCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let state = obj.get("state").and_then(JsonValue::as_str).expect("state");
        let event = obj.get("event").and_then(JsonValue::as_str).expect("event");
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let payload = format!(r#"{{"state":"{state}","event":"{event}"}}"#);
        let res = envelope::subscription_step_str(&payload);
        if expect_ok {
            let actual =
                res.unwrap_or_else(|e| panic!("subscriptionStepCase '{name}' failed: {e:?}"));
            let actual_obj = actual.as_object().expect("obj");
            assert_eq!(
                actual_obj.get("next_state").and_then(JsonValue::as_str),
                obj.get("nextState").and_then(JsonValue::as_str),
                "subscriptionStepCase '{name}' next_state"
            );
            assert_eq!(
                actual_obj.get("action").and_then(JsonValue::as_str),
                obj.get("action").and_then(JsonValue::as_str),
                "subscriptionStepCase '{name}' action"
            );
            assert_eq!(
                actual_obj.get("reason").and_then(JsonValue::as_str),
                obj.get("reason").and_then(JsonValue::as_str),
                "subscriptionStepCase '{name}' reason"
            );
        } else {
            let expected_err = obj
                .get("errorCode")
                .and_then(JsonValue::as_str)
                .expect("errorCode");
            let err = res.expect_err(&format!("subscriptionStepCase '{name}' should fail"));
            assert_eq!(err.code, expected_err, "subscriptionStepCase '{name}'");
        }
    }

    for case in as_array(&root, "frameRpcCases") {
        let obj = case.as_object().expect("frameRpcCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let raw = obj.get("raw").and_then(JsonValue::as_str).expect("raw");
        let max_line_bytes = obj
            .get("maxLineBytes")
            .and_then(JsonValue::as_u64)
            .expect("maxLineBytes") as usize;
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let mut cursor = Cursor::new(raw.as_bytes());
        let mut out = Vec::new();
        let res = rpc::frame_stream(&mut cursor, &mut out, max_line_bytes);
        if expect_ok {
            let count = res.unwrap_or_else(|e| panic!("frameRpcCase '{name}' failed: {e:?}"));
            let out_str = String::from_utf8(out).expect("utf8 rpc output");
            let actual_frames: Vec<JsonValue> = out_str
                .lines()
                .filter(|line| !line.is_empty())
                .map(|line| json::parse(line).expect("valid emitted frame"))
                .collect();
            let expected_frames = obj
                .get("expectedFrames")
                .and_then(|v| match v {
                    JsonValue::Array(items) => Some(items.clone()),
                    _ => None,
                })
                .expect("expectedFrames");
            assert_eq!(
                count as usize,
                expected_frames.len(),
                "frameRpcCase '{name}' count"
            );
            assert_eq!(
                actual_frames, expected_frames,
                "frameRpcCase '{name}' frames"
            );
        } else {
            let expected_err = obj
                .get("errorCode")
                .and_then(JsonValue::as_str)
                .expect("errorCode");
            let err = res.expect_err(&format!("frameRpcCase '{name}' should fail"));
            assert_eq!(err.code, expected_err, "frameRpcCase '{name}'");
        }
    }

    for case in as_array(&root, "envFakeBoundaryCases") {
        let obj = case.as_object().expect("envFakeBoundaryCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let base = as_string_map(obj.get("base").expect("base"));
        let allow = as_string_set(obj.get("allowKeys"));
        let strip = as_string_set(obj.get("stripKeys"));
        let expected = as_string_map(obj.get("expectedRust").expect("expectedRust"));
        let actual = env::sanitize_map(&base, &allow, &strip);
        assert_eq!(actual, expected, "envFakeBoundaryCase '{name}' mismatch");
    }

    for case in as_array(&root, "egressIpCases") {
        let obj = case.as_object().expect("egressIpCase");
        let name = obj.get("name").and_then(JsonValue::as_str).expect("name");
        let ip = obj.get("ip").and_then(JsonValue::as_str).expect("ip");
        let allow_loopback = matches!(obj.get("allowLoopback"), Some(JsonValue::Bool(true)));
        let expect_ok = matches!(obj.get("expectOk"), Some(JsonValue::Bool(true)));
        let res = egress_ip::check_egress_ip(ip, allow_loopback);
        if expect_ok {
            let verdict = res.unwrap_or_else(|e| panic!("egressIpCase '{name}' failed: {e:?}"));
            let expected_addr = obj
                .get("expectedAddress")
                .and_then(JsonValue::as_str)
                .expect("expectedAddress");
            let expected_family = obj
                .get("expectedFamily")
                .and_then(JsonValue::as_u64)
                .expect("expectedFamily") as u8;
            assert_eq!(verdict.address, expected_addr, "egressIpCase '{name}' addr");
            assert_eq!(
                verdict.family, expected_family,
                "egressIpCase '{name}' family"
            );
        } else {
            let expected_err = obj
                .get("errorCode")
                .and_then(JsonValue::as_str)
                .expect("errorCode");
            let err = res.expect_err(&format!("egressIpCase '{name}' should fail"));
            assert_eq!(err.code, expected_err, "egressIpCase '{name}'");
        }
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn cli_p5_subcommands_end_to_end() {
    let dir = temp_dir("p5-cli");
    let skill_bytes = b"# Skill\n";
    fs::write(dir.join("SKILL.md"), skill_bytes).expect("write skill");
    let manifest = format!(
        r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{}","size":{}}}]}}"#,
        sha256::digest_hex(skill_bytes),
        skill_bytes.len()
    );

    let mut skill_child = Command::new(bin_path())
        .args(["verify-skill-manifest", "--root"])
        .arg(&dir)
        .arg("--stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn verify-skill-manifest");
    skill_child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(manifest.as_bytes())
        .expect("write");
    let skill_out = skill_child.wait_with_output().expect("wait");
    assert!(skill_out.status.success());
    let skill_json = json::parse(String::from_utf8_lossy(&skill_out.stdout).trim()).expect("json");
    assert_eq!(
        skill_json.as_object().and_then(|m| m.get("ok")),
        Some(&JsonValue::Bool(true))
    );

    let mut bad_utf8 = Command::new(bin_path())
        .args(["redact-mcp-target", "--stdin"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn redact-mcp-target");
    bad_utf8
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(&[0xff, 0xfe])
        .expect("write");
    let bad_utf8_out = bad_utf8.wait_with_output().expect("wait");
    assert_eq!(bad_utf8_out.status.code(), Some(2));
    let bad_utf8_json =
        json::parse(String::from_utf8_lossy(&bad_utf8_out.stderr).trim()).expect("err json");
    assert_eq!(
        bad_utf8_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_utf8")
    );

    let mut step_child = Command::new(bin_path())
        .args(["subscription-step", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn subscription-step");
    step_child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(br#"{"state":"open","event":"abort"}"#)
        .expect("write");
    let step_out = step_child.wait_with_output().expect("wait");
    assert!(step_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&step_out.stdout).trim(),
        r#"{"action":"close_now","next_state":"closing","reason":"aborted"}"#
    );

    let entry_256 = format!("{}a", "한".repeat(85));
    assert_eq!(entry_256.len(), 256);
    let ok_256 = serde_env_cli(&entry_256);
    assert!(ok_256.status.success());

    let entry_259 = format!("{}abcd", "한".repeat(85));
    assert_eq!(entry_259.chars().count(), 89);
    assert_eq!(entry_259.len(), 259);
    let bad_259 = serde_env_cli(&entry_259);
    assert_eq!(bad_259.status.code(), Some(2));
    let bad_259_json =
        json::parse(String::from_utf8_lossy(&bad_259.stderr).trim()).expect("err json");
    assert_eq!(
        bad_259_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_envelope")
    );

    let removed_bench = Command::new(bin_path())
        .args(["bench", "--iterations", "5"])
        .output()
        .expect("run removed bench subcommand on main binary");
    assert_eq!(removed_bench.status.code(), Some(2));
    let removed_bench_json =
        json::parse(String::from_utf8_lossy(&removed_bench.stderr).trim()).expect("err json");
    assert_eq!(
        removed_bench_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_args")
    );

    let pure_rust_bench = Command::new(bench_bin_path())
        .args(["bench", "--iterations", "5"])
        .env("PATH", "/nonexistent-bin-dir")
        .output()
        .expect("run pure-rust bench without external JS runtimes");
    assert!(pure_rust_bench.status.success());
    let bench_json =
        json::parse(String::from_utf8_lossy(&pure_rust_bench.stdout).trim()).expect("bench json");
    let bench_obj = bench_json.as_object().expect("bench object");
    assert_eq!(bench_obj.get("ok"), Some(&JsonValue::Bool(true)));
    let rust_section = bench_obj
        .get("rust")
        .and_then(JsonValue::as_object)
        .expect("rust section");
    assert!(rust_section.contains_key("startup_ms"));
    assert!(rust_section.contains_key("sha256_cli_wall_ms"));
    assert!(rust_section.contains_key("total_ms"));

    let retired_flag = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--require-runtime", "node"])
        .output()
        .expect("run bench with retired --require-runtime flag");
    assert_eq!(retired_flag.status.code(), Some(2));
    let retired_flag_json =
        json::parse(String::from_utf8_lossy(&retired_flag.stderr).trim()).expect("err json");
    assert_eq!(
        retired_flag_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("invalid_args")
    );

    let egress_ok = Command::new(bin_path())
        .args(["check-egress-ip", "--ip", "93.184.216.34"])
        .output()
        .expect("run check-egress-ip public");
    assert!(egress_ok.status.success());
    assert_eq!(
        String::from_utf8_lossy(&egress_ok.stdout).trim(),
        r#"{"address":"93.184.216.34","allowed":true,"family":4,"ok":true}"#
    );

    let egress_blocked = Command::new(bin_path())
        .args(["check-egress-ip", "--ip", "::ffff:127.0.0.1"])
        .output()
        .expect("run check-egress-ip mapped loopback");
    assert_eq!(egress_blocked.status.code(), Some(2));
    let egress_err =
        json::parse(String::from_utf8_lossy(&egress_blocked.stderr).trim()).expect("egress err");
    assert_eq!(
        egress_err
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("private_ipv6")
    );

    let _ = fs::remove_dir_all(&dir);
}

fn serde_env_cli(entry: &str) -> std::process::Output {
    let payload = format!(
        r#"{{"schema":1,"id":"ext-mcp-tasks","capability":"io.modelcontextprotocol/tasks","entry":"{entry}","shims":["mcp_tasks_polyfill"]}}"#
    );
    let mut child = Command::new(bin_path())
        .args(["validate-envelope", "--kind", "extension", "--stdin"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn validate-envelope");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(payload.as_bytes())
        .expect("write");
    child.wait_with_output().expect("wait")
}

#[cfg(unix)]
#[test]
fn cli_bench_strict_vs_js_enforces_faster_than_js_and_missing_runtime() {
    let dir = temp_dir("strict-vs-js");
    let repo_root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf();

    let missing = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--strict-vs-js", "--repo-root"])
        .arg(&repo_root)
        .env("PATH", "/nonexistent-bin-dir")
        .output()
        .expect("run strict-vs-js with missing runtimes");
    assert!(!missing.status.success());

    let expected_digest = sha256::digest_hex(&vec![b'a'; 4096]);
    let mut env_map = BTreeMap::new();
    env_map.insert("PATH".to_string(), "/usr/bin".to_string());
    for idx in 0..20 {
        env_map.insert(format!("XDG_VAR_{idx}"), format!("value_{idx}"));
    }
    for idx in 0..10 {
        env_map.insert(format!("SVC_{idx}_API_KEY"), format!("secret_{idx}"));
        env_map.insert(format!("SVC_{idx}_TOKEN"), format!("tok_{idx}"));
    }
    let allow = BTreeSet::from(["SVC_0_API_KEY".to_string()]);
    let strip = BTreeSet::from(["XDG_VAR_0".to_string()]);
    let expected_env = env::sanitize_to_json_string(&env_map, &allow, &strip);

    let rpc_sample = concat!(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","method":"session/update","params":{"text":"hello"}}"#,
        "\n",
        r#"{"jsonrpc":"2.0","id":1,"result":{"ok":true}}"#,
        "\n"
    );
    let mut rpc_buf = Vec::new();
    let mut rpc_cursor = Cursor::new(rpc_sample.as_bytes());
    rpc::frame_stream(&mut rpc_cursor, &mut rpc_buf, rpc::DEFAULT_MAX_LINE_BYTES).expect("rpc");
    let expected_rpc = String::from_utf8(rpc_buf).expect("utf8");

    let skill_dir = dir.join("skill-expected");
    fs::create_dir_all(skill_dir.join("references")).expect("mkdir skill");
    let skill_bytes = b"# Benchmark Skill\nRuns deterministic checks.\n";
    let ref_bytes = b"Reference checklist contents for benchmark.\n";
    fs::write(skill_dir.join("SKILL.md"), skill_bytes).expect("write skill");
    fs::write(skill_dir.join("references/guide.md"), ref_bytes).expect("write ref");
    let manifest_json = format!(
        r#"{{"resources":[{{"uri":"SKILL.md","digest":"sha256:{}","size":{}}},{{"uri":"references/guide.md","digest":"sha256:{}","size":{}}}]}}"#,
        sha256::digest_hex(skill_bytes),
        skill_bytes.len(),
        sha256::digest_hex(ref_bytes),
        ref_bytes.len()
    );
    let mut expected_skill = String::new();
    skill_manifest::verify_skill_manifest_write_json(
        &skill_dir,
        &manifest_json,
        &mut expected_skill,
    )
    .expect("skill");

    let mut expected_redact = String::new();
    mcp_redact::redact_mcp_target_write_json(
        r#"{"capability":"io.modelcontextprotocol/files","event":"upload","bytes":2048,"status_class":"2xx","code":"ok","url":"https://storage.example.com/upload?sig=secret","headers":{"Authorization":"Bearer tok"},"requestState":"state"}"#,
        &mut expected_redact,
    )
    .expect("redact");

    let mut expected_step = String::new();
    envelope::subscription_step_write_json(
        r#"{"state":"open","event":"abort"}"#,
        &mut expected_step,
    )
    .expect("step");

    let provider_sha = sha256::digest_hex(b"#!/bin/sh\nexit 0\n");
    let lock_json_template = format!(
        r#"{{"af_canonical_path":"$CANON_ROOT/af","af_path":"$AF_BENCH_LOCK_ROOT/af","canonical_path":"$CANON_ROOT/claude","declared_path":"$AF_BENCH_LOCK_ROOT/claude","ok":true,"provider":"claude","schema":1,"sha256":"{provider_sha}","verified":true}}"#
    );
    let escaped_lock_template = JsonValue::string(&lock_json_template).to_json_string();
    let escaped_lock_escaped_vars = escaped_lock_template
        .replace("$CANON_ROOT", "${CANON_ROOT}")
        .replace("$AF_BENCH_LOCK_ROOT", "${AF_BENCH_LOCK_ROOT}");

    let make_fake_js = |timing_ms: &str,
                        step_timing_ms: &str,
                        drop_step_output: bool,
                        corrupt_env: bool| {
        let env_out = if corrupt_env {
            "\"{}\"".to_string()
        } else {
            JsonValue::string(&expected_env).to_json_string()
        };
        let step_entry = if drop_step_output {
            String::new()
        } else {
            format!(
                r#","subscription_step":{}"#,
                JsonValue::string(&expected_step).to_json_string()
            )
        };
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then\n  /bin/sleep 0.05\n  echo 1.0.0\n  exit 0\nfi\nCANON_ROOT=\"$(cd \"$AF_BENCH_LOCK_ROOT\" && pwd -P)\"\ncat <<EOF\n{{\"timings\":{{\"sha256\":{timing_ms},\"sanitize_env\":{timing_ms},\"frame_rpc\":{timing_ms},\"verify_lock\":{timing_ms},\"verify_skill_manifest\":{timing_ms},\"redact_mcp_target\":{timing_ms},\"subscription_step\":{step_timing_ms}}},\"outputs\":{{\"sha256\":{},\"sanitize_env\":{env_out},\"frame_rpc\":{},\"verify_lock\":{escaped_lock_escaped_vars},\"verify_skill_manifest\":{},\"redact_mcp_target\":{}{step_entry}}}}}\nEOF\n",
            JsonValue::string(&expected_digest).to_json_string(),
            JsonValue::string(&expected_rpc).to_json_string(),
            JsonValue::string(&expected_skill).to_json_string(),
            JsonValue::string(&expected_redact).to_json_string(),
        )
    };

    let fake_bin = dir.join("bin");
    fs::create_dir_all(&fake_bin).expect("mkdir bin");
    let path_env = format!("{}:/bin:/usr/bin", fake_bin.display());

    let fast_js = make_fake_js("0.0001", "0.0001", false, false);
    for prog in ["bun", "node"] {
        write_executable(&fake_bin.join(prog), fast_js.as_bytes());
    }
    let fail_out = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--strict-vs-js", "--repo-root"])
        .arg(&repo_root)
        .env("PATH", &path_env)
        .output()
        .expect("run strict-vs-js against faster js");
    assert!(!fail_out.status.success());
    let err_json = json::parse(String::from_utf8_lossy(&fail_out.stderr).trim()).expect("err json");
    assert_eq!(
        err_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("bench_regression")
    );

    let fast_step_only_js = make_fake_js("99999.0", "0.0001", false, false);
    for prog in ["bun", "node"] {
        write_executable(&fake_bin.join(prog), fast_step_only_js.as_bytes());
    }
    let fail_step_out = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--strict-vs-js", "--repo-root"])
        .arg(&repo_root)
        .env("PATH", &path_env)
        .output()
        .expect("run strict-vs-js against faster non-sha subscription_step");
    assert!(!fail_step_out.status.success());
    let fail_step_json =
        json::parse(String::from_utf8_lossy(&fail_step_out.stderr).trim()).expect("step err json");
    assert_eq!(
        fail_step_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("bench_regression")
    );
    assert!(
        fail_step_json
            .as_object()
            .and_then(|m| m.get("message"))
            .and_then(JsonValue::as_str)
            .is_some_and(|m| m.contains("subscription_step")),
        "unexpected message: {:?}",
        fail_step_json
    );

    let missing_entry_js = make_fake_js("99999.0", "99999.0", true, false);
    for prog in ["bun", "node"] {
        write_executable(&fake_bin.join(prog), missing_entry_js.as_bytes());
    }
    let missing_entry_out = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--strict-vs-js", "--repo-root"])
        .arg(&repo_root)
        .env("PATH", &path_env)
        .output()
        .expect("run strict-vs-js with missing hotpath entry");
    assert!(!missing_entry_out.status.success());
    let missing_entry_stderr = String::from_utf8_lossy(&missing_entry_out.stderr);
    assert!(
        missing_entry_stderr.contains("subscription_step"),
        "stderr={missing_entry_stderr}"
    );

    let bad_parity_js = make_fake_js("99999.0", "99999.0", false, true);
    for prog in ["bun", "node"] {
        write_executable(&fake_bin.join(prog), bad_parity_js.as_bytes());
    }
    let bad_parity_out = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--strict-vs-js", "--repo-root"])
        .arg(&repo_root)
        .env("PATH", &path_env)
        .output()
        .expect("run strict-vs-js with parity mismatch");
    assert!(!bad_parity_out.status.success());
    let bad_parity_stderr = String::from_utf8_lossy(&bad_parity_out.stderr);
    assert!(
        bad_parity_stderr.contains("parity mismatch"),
        "stderr={bad_parity_stderr}"
    );

    let slow_js = make_fake_js("99999.0", "99999.0", false, false);
    for prog in ["bun", "node"] {
        write_executable(&fake_bin.join(prog), slow_js.as_bytes());
    }
    let pass_out = Command::new(bench_bin_path())
        .args(["--iterations", "5", "--strict-vs-js", "--repo-root"])
        .arg(&repo_root)
        .env("PATH", &path_env)
        .output()
        .expect("run strict-vs-js against slower js");
    assert!(
        pass_out.status.success(),
        "expected strict-vs-js pass: {}",
        String::from_utf8_lossy(&pass_out.stderr)
    );
    let pass_json =
        json::parse(String::from_utf8_lossy(&pass_out.stdout).trim()).expect("pass json");
    let obj = pass_json.as_object().expect("pass obj");
    assert_eq!(obj.get("ok"), Some(&JsonValue::Bool(true)));
    assert!(obj.contains_key("bun"));
    assert!(obj.contains_key("node"));
    assert!(obj.contains_key("comparison"));
    let cmp_obj = obj
        .get("comparison")
        .and_then(JsonValue::as_object)
        .expect("comparison");
    for rt in ["bun", "node"] {
        let rt_cmp = cmp_obj
            .get(rt)
            .and_then(JsonValue::as_object)
            .expect("rt cmp");
        assert_eq!(rt_cmp.get("parity_verified"), Some(&JsonValue::Bool(true)));
        for key in [
            "sha256_speedup_x",
            "sanitize_env_speedup_x",
            "frame_rpc_speedup_x",
            "verify_lock_speedup_x",
            "verify_skill_manifest_speedup_x",
            "redact_mcp_target_speedup_x",
            "subscription_step_speedup_x",
            "startup_speedup_x",
        ] {
            assert!(rt_cmp.contains_key(key), "missing {rt} {key}");
        }
    }

    let _ = fs::remove_dir_all(&dir);
}
