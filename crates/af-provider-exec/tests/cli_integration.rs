#![forbid(unsafe_code)]

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use af_provider_exec::json::{self, JsonValue};
use af_provider_exec::sha256;

fn bin_path() -> &'static str {
    env!("CARGO_BIN_EXE_af-provider-exec")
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

#[test]
fn cli_sha256_file_and_stdin() {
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
fn cli_verify_lock_passes_and_rejects_bad_cases() {
    let dir = temp_dir("verify-lock");
    let tool = dir.join("codex-bin");
    let payload = b"#!/bin/sh\nexit 0\n";
    fs::write(&tool, payload).expect("write tool");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&tool).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&tool, perms).expect("chmod");
    }
    let digest = sha256::digest_hex(payload);

    let lock = format!(
        r#"{{"schema":1,"af":{{"path":"/usr/local/bin/af","version":"2.0.1"}},"providers":{{"codex":{{"path":"{}","sha256":"{}"}}}}}}"#,
        tool.display(),
        digest
    );
    fs::write(dir.join("tools.lock.json"), lock).expect("write lock");

    let ok_out = Command::new(bin_path())
        .args(["verify-lock", "--state-root"])
        .arg(&dir)
        .args(["--provider", "codex", "--min-version", "2.0.0"])
        .output()
        .expect("run verify-lock");
    assert!(ok_out.status.success());
    let parsed = json::parse(String::from_utf8_lossy(&ok_out.stdout).trim()).expect("json");
    assert_eq!(
        parsed.as_object().and_then(|m| m.get("verified")),
        Some(&JsonValue::Bool(true))
    );

    let non_exec = dir.join("codex-noexec");
    fs::write(&non_exec, payload).expect("write non-exec");
    #[cfg(unix)]
    {
        let mut perms = fs::metadata(&non_exec).expect("meta").permissions();
        perms.set_mode(0o644);
        fs::set_permissions(&non_exec, perms).expect("chmod");
        let bad_lock = format!(
            r#"{{"schema":1,"af":{{"path":"/usr/local/bin/af"}},"providers":{{"codex":{{"path":"{}","sha256":"{}"}}}}}}"#,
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

    let bad_scoped = Command::new(bin_path())
        .args(["check-scope", "--provider", "gemini", "--scoped"])
        .output()
        .expect("run check-scope gemini");
    assert!(!bad_scoped.status.success());
    let err_json = json::parse(String::from_utf8_lossy(&bad_scoped.stderr).trim()).expect("json");
    assert_eq!(
        err_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("unsupported")
    );

    let bad_external = Command::new(bin_path())
        .args(["check-scope", "--provider", "agy"])
        .output()
        .expect("run check-scope agy");
    assert!(!bad_external.status.success());
    let agy_json = json::parse(String::from_utf8_lossy(&bad_external.stderr).trim()).expect("json");
    assert_eq!(
        agy_json
            .as_object()
            .and_then(|m| m.get("code"))
            .and_then(JsonValue::as_str),
        Some("unsupported")
    );
}

#[test]
fn cli_sanitize_env_and_resolve_harness_and_frame_rpc() {
    let mut env_child = Command::new(bin_path())
        .args([
            "sanitize-env",
            "--stdin",
            "--allow",
            "XAI_API_KEY",
            "--strip",
            "DROP_ME",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn sanitize-env");
    env_child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(br#"{"Z":"1","A":"2","DROP_ME":"3","OPENAI_API_KEY":"s","XAI_API_KEY":"k"}"#)
        .expect("write");
    let env_out = env_child.wait_with_output().expect("wait");
    assert!(env_out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&env_out.stdout).trim(),
        r#"{"A":"2","XAI_API_KEY":"k","Z":"1"}"#
    );

    let harness_out = Command::new(bin_path())
        .args(["resolve-harness", "--harness", "ollama"])
        .output()
        .expect("run resolve-harness");
    assert!(harness_out.status.success());
    let harness_json =
        json::parse(String::from_utf8_lossy(&harness_out.stdout).trim()).expect("json");
    assert_eq!(
        harness_json.as_object().and_then(|m| m.get("spawnable")),
        Some(&JsonValue::Bool(false))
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
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"ping\"}\n")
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
}
