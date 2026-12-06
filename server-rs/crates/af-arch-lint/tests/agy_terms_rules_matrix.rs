#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::{AdapterInvocation, CheckAdapterViolation, run_check_adapter};

static MATRIX_SEQ: AtomicU64 = AtomicU64::new(1);

fn workspace_repo_root() -> PathBuf {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::canonicalize(manifest_dir.join("../../..")).expect("canonical repo root")
}

fn temp_tree(label: &str) -> PathBuf {
    let n = MATRIX_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-agy-terms-{label}-{}-{n}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn write_file(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create parent");
    }
    fs::write(&full, body).expect("write file");
}

fn run_adapter(
    repo_root: &Path,
    target_dir: &Path,
    rule_id: &str,
    script: &str,
    mode: &str,
) -> Vec<CheckAdapterViolation> {
    let cmd = vec![script.to_string(), "--mode".to_string(), mode.to_string()];
    let payload = run_check_adapter(&AdapterInvocation {
        repo_root,
        target_dir,
        rule_id,
        command: &cmd,
        timeout_sec: 30,
    })
    .expect("run adapter");
    payload.violations
}

#[test]
fn t1_credential_io_each_vector_is_individually_detected() {
    let repo_root = workspace_repo_root();
    let cases: &[(&str, &str, &str)] = &[
        (
            "read-direct",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(".gemini/antigravity-cli/oauth_creds.json")); }"#,
        ),
        (
            "copy-direct",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path, d: &std::path::Path) { let _ = std::fs::copy(h.join(".gemini/antigravity-cli/creds"), d); }"#,
        ),
        (
            "rename-config-agy",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path, d: &std::path::Path) { let _ = std::fs::rename(h.join(".config/agy/token"), d); }"#,
        ),
        (
            "read-dot-agy",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read(h.join(".agy/token")); }"#,
        ),
        (
            "read-isolated-profiles",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(data: &std::path::Path) { let p = data.join("profiles").join("acc1"); let _ = std::fs::read_to_string(p); }"#,
        ),
        (
            "indirect-helper-fn",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"fn agy_dir(h: &std::path::Path) -> std::path::PathBuf { h.join(".gemini").join("antigravity-cli") }
pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h).join("oauth_creds.json")); }"#,
        ),
        (
            "multiline-const",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"const DIR: &str =
    ".gemini/antigravity-cli";
pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(DIR)); }"#,
        ),
        (
            "grouped-use-import",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"use std::{fs::read_to_string, path::Path};
pub fn f(h: &Path) { let _ = read_to_string(h.join(".gemini/oauth_creds.json")); }"#,
        ),
        (
            "aliased-fs-import",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"use std::fs as fmod;
pub fn f(h: &std::path::Path) { let _ = fmod::read(h.join(".gemini/oauth_creds.json")); }"#,
        ),
        (
            "wildcard-fs-import",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"use std::fs::*;
pub fn f(h: &std::path::Path) { let _ = read_to_string(h.join(".gemini/oauth_creds.json")); }"#,
        ),
        (
            "child-process-cp",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"use std::process::Command;
pub fn f(h: &std::path::Path) { let p = h.join(".gemini/antigravity-cli"); let _ = Command::new("cp").arg(p).arg("/tmp/x").status(); }"#,
        ),
        (
            "write-and-symlink",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path) { let _ = std::fs::write(h.join(".gemini/settings.json"), "{}"); }"#,
        ),
        (
            "third-party-walkdir",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path) { let _ = walkdir::WalkDir::new(h.join(".gemini/antigravity-cli")); }"#,
        ),
        (
            "case-insensitive-apfs",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(".Gemini/Antigravity-CLI/token")); }"#,
        ),
        (
            "cfg-test-read-forbidden",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"#[cfg(test)]
mod tests {
    #[test]
    fn t() { let _ = std::fs::read_to_string(std::path::Path::new(".gemini/antigravity-cli/oauth_creds.json")); }
}"#,
        ),
        (
            "src-examples-subdir-not-excluded",
            "server-rs/crates/af-desk-server/src/providers/examples/sneaky.rs",
            r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(".gemini/oauth_creds.json")); }"#,
        ),
        (
            "destructuring-param-fn",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(Cfg { home }: Cfg) {
    let p = home.join(".gemini/antigravity-cli/oauth_creds.json");
    let _ = std::fs::read_to_string(p);
}"#,
        ),
        (
            "probe-outside-allowlist",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f(h: &std::path::Path) -> bool { h.join(".gemini/antigravity-cli").exists() }"#,
        ),
        (
            "static-field-and-const-fn-before-const",
            "server-rs/crates/af-desk-server/src/sample.rs",
            "pub struct Hint { pub command: &'static str }\npub const fn n() -> usize { 1 }\nconst AGY_DIR: &str = \".gemini/antigravity-cli\";\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(AGY_DIR)); }\n",
        ),
        (
            "multiline-config-agy-chain",
            "server-rs/crates/af-desk-server/src/sample.rs",
            "pub fn f(home_dir: &std::path::Path) {\n    let p = home_dir\n        .join(\".config\")\n        .join(\"agy\")\n        .join(\"credentials.json\");\n    let _ = std::fs::read_to_string(p);\n}\n",
        ),
        (
            "dirs-config-dir-join-agy",
            "server-rs/crates/af-desk-server/src/sample.rs",
            "pub fn f() {\n    let p = dirs::config_dir().unwrap().join(\"agy\").join(\"token\");\n    let _ = std::fs::read_to_string(p);\n}\n",
        ),
        (
            "async-helper-fn-taint",
            "server-rs/crates/af-desk-server/src/sample.rs",
            "async fn agy_dir(h: &std::path::Path) -> std::path::PathBuf { h.join(\".gemini\") }\npub async fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h).await.join(\"oauth_creds.json\")); }\n",
        ),
        (
            "cfg-test-remove-without-tempdir",
            "server-rs/crates/af-desk-server/src/sample.rs",
            "#[cfg(test)]\nmod tests {\n    #[test]\n    fn wipes_real_home() { let _ = std::fs::remove_dir_all(dirs::home_dir().unwrap().join(\".gemini\")); }\n}\n",
        ),
    ];

    for (label, rel, body) in cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_adapter(
            &repo_root,
            &dir,
            "agy-no-credential-io",
            ".agent-flow/checks/agy-no-credential-io.sh",
            "fs",
        );
        assert!(
            !v.is_empty(),
            "T1 FS case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn t1_keychain_each_vector_is_individually_detected() {
    let repo_root = workspace_repo_root();
    let cases: &[(&str, &str, &str)] = &[
        (
            "cargo-security-framework",
            "server-rs/crates/af-desk-server/Cargo.toml",
            "[dependencies]\nsecurity-framework.workspace = true\n",
        ),
        (
            "cargo-workspace-root",
            "server-rs/Cargo.toml",
            "[workspace.dependencies]\nkeyring = \"3\"\n",
        ),
        (
            "cargo-renamed-pkg",
            "server-rs/crates/af-desk-server/Cargo.toml",
            "[dependencies]\nkc = { package = \"oo7\", version = \"0.4\" }\n",
        ),
        (
            "cargo-win32-creds",
            "server-rs/crates/af-desk-server/Cargo.toml",
            "[dependencies]\nwindows = { version = \"0.58\", features = [\"Win32_Security_Credentials\"] }\n",
        ),
        (
            "rs-security-cli",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f() { let _ = std::process::Command::new("security").arg("dump-keychain").output(); }"#,
        ),
        (
            "rs-secret-tool",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f() { let _ = std::process::Command::new("secret-tool").arg("lookup").output(); }"#,
        ),
        (
            "rs-security-framework-api",
            "server-rs/crates/af-desk-server/src/sample.rs",
            r#"pub fn f() { let _ = security_framework::passwords::get_generic_password("a", "b"); }"#,
        ),
        (
            "rs-oo7-use",
            "server-rs/crates/af-desk-server/src/sample.rs",
            "use oo7::Keyring;\npub fn f() {}\n",
        ),
    ];

    for (label, rel, body) in cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_adapter(
            &repo_root,
            &dir,
            "agy-no-keychain",
            ".agent-flow/checks/agy-no-credential-io.sh",
            "keychain",
        );
        assert!(
            !v.is_empty(),
            "T1 keychain case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn t2_launch_site_subcommand_and_flags_each_vector_is_individually_detected() {
    let repo_root = workspace_repo_root();
    let launch_cases: &[(&str, &str, &str)] = &[
        (
            "launch-direct-agy",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            r#"pub fn f() { let _ = std::process::Command::new("agy").arg("acp").output(); }"#,
        ),
        (
            "launch-case-and-exe",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            r#"pub fn f() { let _ = std::process::Command::new("Agy.exe").arg("acp").output(); }"#,
        ),
        (
            "launch-aliased-command",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            r#"use std::process::Command as Proc;
pub fn f() { let bin = "agy"; let _ = Proc::new(bin).arg("acp").output(); }"#,
        ),
        (
            "launch-command-builder",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            r#"pub fn f() { let _ = portable_pty::CommandBuilder::new("agy"); }"#,
        ),
        (
            "launch-smuggled-acp-session",
            "server-rs/crates/af-desk-server/src/providers/drivers.rs",
            r#"pub fn f() -> TurnTransport { TurnTransport::AcpSession { spawn, plan } }"#,
        ),
        (
            "launch-in-src-examples",
            "server-rs/crates/af-desk-server/src/providers/examples/rogue.rs",
            r#"pub fn f() { let _ = std::process::Command::new("agy").arg("acp").output(); }"#,
        ),
        (
            "launch-after-static-field-const",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            "pub struct Hint { pub command: &'static str }\nconst BIN: &str = \"agy\";\npub fn f() { let _ = std::process::Command::new(BIN).arg(\"acp\").output(); }\n",
        ),
        (
            "launch-via-tmux-command-string",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            r#"pub fn f() { let _ = std::process::Command::new("tmux").args(["new-window", "agy acp"]).spawn(); }"#,
        ),
        (
            "launch-via-script-command-string",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            r#"pub fn f() { let _ = std::process::Command::new("script").args(["-q", "/dev/null", "agy -p hi"]).output(); }"#,
        ),
        (
            "launch-via-unknown-binary-with-agy-cmd-string",
            "server-rs/crates/af-desk-server/src/rogue.rs",
            "pub fn f() {\n    let cmd = \"agy acp --stdio\";\n    let _ = std::process::Command::new(\"custom_runner\").arg(cmd).spawn();\n}\n",
        ),
    ];

    for (label, rel, body) in launch_cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_adapter(
            &repo_root,
            &dir,
            "agy-argv-allowlist",
            ".agent-flow/checks/agy-argv-allowlist.sh",
            "launch-site",
        );
        assert!(
            !v.is_empty(),
            "T2 launch-site case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    let subcmd_cases: &[(&str, &str, &str)] = &[
        (
            "subcmd-print-flag",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg("-p").output(); }"#,
        ),
        (
            "subcmd-unknown",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg("chat").output(); }"#,
        ),
        (
            "subcmd-bad-acp-const",
            "server-rs/crates/af-desk-server/src/agy_acp.rs",
            r#"pub const AGY_ACP_ARGS: [&str; 2] = ["-p", "--stdio"];"#,
        ),
        (
            "endpoint-googleapis",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn url() -> &'static str { "https://cloudcode-pa.googleapis.com/v1/x" }"#,
        ),
        (
            "endpoint-antigravity-api",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn url() -> &'static str { "https://antigravity.google/api/v1/chat" }"#,
        ),
        (
            "subcmd-login-var",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            "pub fn f(b: &std::path::Path) {\n    let sub = \"login\";\n    let _ = std::process::Command::new(b).arg(sub).output();\n}\n",
        ),
        (
            "subcmd-other-const-array",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"const OTHER_ARGS: [&str; 2] = ["auth", "--stdio"];"#,
        ),
    ];

    for (label, rel, body) in subcmd_cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_adapter(
            &repo_root,
            &dir,
            "agy-subcommand-allowlist",
            ".agent-flow/checks/agy-argv-allowlist.sh",
            "subcommand",
        );
        assert!(
            !v.is_empty(),
            "T2 subcommand case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    let flag_cases: &[(&str, &str, &str)] = &[
        (
            "flag-danger-outside-claude",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn f() -> &'static str { "--dangerously-skip-permissions" }"#,
        ),
        (
            "flag-override-ua",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn f() -> &'static str { "--override_user_agent_name" }"#,
        ),
        (
            "flag-single-dash-endpoint",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            r#"pub fn f() -> &'static str { "-cloud_code_endpoint" }"#,
        ),
        (
            "flag-multiline-raw-string",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            "pub fn f() -> &'static str { r#\"hello\n--worker\nworld\"# }\n",
        ),
        (
            "flag-after-cfg-test-comma-arm",
            "server-rs/crates/af-desk-server/src/providers/agy.rs",
            "pub fn f(p: P) -> &'static str {\n    match p {\n        #[cfg(test)]\n        P::Fake => \"ok\",\n        P::Agy => \"--worker\",\n    }\n}\n",
        ),
        (
            "flag-cli-negated-claude-guard",
            "server-rs/crates/af-desk-server/src/features/af_cli/cli.rs",
            r#"pub fn f(p: SupportedProvider) -> &'static str { if p != SupportedProvider::Claude { "--dangerously-skip-permissions" } else { "" } }"#,
        ),
        (
            "flag-attach-plan-or-arm",
            "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs",
            "pub fn f(p: SupportedProvider) -> bool {\n    match p {\n        SupportedProvider::Agy | SupportedProvider::Claude => {\n            let s = \"--dangerously-skip-permissions\";\n            !s.is_empty()\n        }\n        _ => false,\n    }\n}\n",
        ),
    ];

    for (label, rel, body) in flag_cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_adapter(
            &repo_root,
            &dir,
            "agy-forbidden-flags",
            ".agent-flow/checks/agy-argv-allowlist.sh",
            "forbidden-flags",
        );
        assert!(
            !v.is_empty(),
            "T2 forbidden-flags case '{label}' must trigger violation (got none)"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    let clean_dir = temp_tree("launch-clean-patterns");
    write_file(
        &clean_dir,
        "server-rs/crates/af-desk-server/src/helper.rs",
        "pub fn run_ps() {\n    let _id = \"agy\";\n    let _ = std::process::Command::new(\"ps\").arg(\"-o\").output();\n}\npub fn inspect(t: TurnTransport) -> bool {\n    if let TurnTransport::AcpSession { .. } = t {\n        return true;\n    }\n    false\n}\n",
    );
    let clean_v = run_adapter(
        &repo_root,
        &clean_dir,
        "agy-argv-allowlist",
        ".agent-flow/checks/agy-argv-allowlist.sh",
        "launch-site",
    );
    assert!(
        clean_v.is_empty(),
        "clean helper with bare 'agy' + ps + if-let AcpSession pattern must pass (got {clean_v:?})"
    );
    let _ = fs::remove_dir_all(&clean_dir);
}
