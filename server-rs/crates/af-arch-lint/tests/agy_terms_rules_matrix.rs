#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_arch_lint::adapter::{AdapterInvocation, CheckAdapterViolation, run_check_adapter};

static MATRIX_SEQ: AtomicU64 = AtomicU64::new(1);

const S: &str = "server-rs/crates/af-desk-server/src/sample.rs";
const R: &str = "server-rs/crates/af-desk-server/src/rogue.rs";
const AGY: &str = "server-rs/crates/af-desk-server/src/providers/agy.rs";
const ACP: &str = "server-rs/crates/af-desk-server/src/agy_acp.rs";
const ACC: &str = "server-rs/crates/af-desk-server/src/agy_account.rs";
const PROBE: &str = "server-rs/crates/af-desk-server/src/providers/agy_usage_probe.rs";
const SMALLS: &str = "server-rs/crates/af-desk-server/src/routes_batch2/smalls.rs";
const MOBILE: &str = "server-rs/crates/af-desk-server/src/routes_batch3/mobile_parity.rs";
const CALENDAR: &str = "server-rs/crates/af-desk-server/src/personal_connections/calendar.rs";
const PERSONAL_OAUTH: &str = "server-rs/crates/af-desk-server/src/routes_batch3/personal_oauth.rs";
const CONNECTORS: &str = "server-rs/crates/af-desk-server/src/routes_batch3/connectors_runtime.rs";
const DIRECT_API: &str = "server-rs/crates/af-desk-db-core/src/settings_rules.rs";
const AGY_ROUTING: &str = "server-rs/crates/af-desk-server/src/agy_routing.rs";
const CLI: &str = "server-rs/crates/af-desk-server/src/features/af_cli/cli.rs";
const PLAN: &str = "server-rs/crates/af-desk-server/src/features/af_cli/attach_plan.rs";
const CARGO: &str = "server-rs/crates/af-desk-server/Cargo.toml";
const CRED_SH: &str = ".agent-flow/checks/agy-no-credential-io.sh";
const ARGV_SH: &str = ".agent-flow/checks/agy-argv-allowlist.sh";

fn repo_root() -> PathBuf {
    fs::canonicalize(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.."))
        .expect("canonical repo root")
}

fn temp_tree(label: &str) -> PathBuf {
    let n = MATRIX_SEQ.fetch_add(1, Ordering::Relaxed);
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-arch-agy-terms-{label}-{}-{n}-{ns}",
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
    root: &Path,
    target: &Path,
    rule_id: &str,
    script: &str,
    mode: &str,
) -> Vec<CheckAdapterViolation> {
    let cmd = vec![script.to_string(), "--mode".to_string(), mode.to_string()];
    run_check_adapter(&AdapterInvocation {
        repo_root: root,
        target_dir: target,
        rule_id,
        command: &cmd,
        timeout_sec: 30,
    })
    .expect("run adapter")
    .violations
}

fn assert_cases(rule: &str, script: &str, mode: &str, cases: &[(&str, &str, &str, usize, &str)]) {
    let root = repo_root();
    for (label, rel, body, line, msg) in cases {
        let dir = temp_tree(label);
        write_file(&dir, rel, body);
        let v = run_adapter(&root, &dir, rule, script, mode);
        assert!(
            v.iter().any(|x| {
                x.rule_id == rule && x.path == *rel && x.line == *line && x.message.contains(msg)
            }),
            "case '{label}' expected rule={rule} path={rel} line={line} msg~='{msg}', got {v:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}

fn assert_clean(label: &str, rule: &str, script: &str, mode: &str, files: &[(&str, &str)]) {
    let root = repo_root();
    let dir = temp_tree(label);
    for (rel, body) in files {
        write_file(&dir, rel, body);
    }
    let v = run_adapter(&root, &dir, rule, script, mode);
    assert!(
        v.is_empty(),
        "clean case '{label}' expected 0 violations, got {v:?}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn t1_credential_io_each_vector_is_individually_detected() {
    #[rustfmt::skip]
    let cases: &[(&str, &str, &str, usize, &str)] = &[
        ("read-direct", S, r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(".gemini/antigravity-cli/oauth_creds.json")); }"#, 1, "file read/copy/rename/open"),
        ("copy-direct", S, r#"pub fn f(h: &std::path::Path, d: &std::path::Path) { let _ = std::fs::copy(h.join(".gemini/antigravity-cli/creds"), d); }"#, 1, "file read/copy/rename/open"),
        ("rename-config-agy", S, r#"pub fn f(h: &std::path::Path, d: &std::path::Path) { let _ = std::fs::rename(h.join(".config/agy/token"), d); }"#, 1, "file read/copy/rename/open"),
        ("read-dot-agy", S, r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read(h.join(".agy/token")); }"#, 1, "file read/copy/rename/open"),
        ("read-isolated-profiles", S, r#"pub fn f(data: &std::path::Path) { let p = data.join("profiles").join("acc1"); let _ = std::fs::read_to_string(p); }"#, 1, "file read/copy/rename/open"),
        ("indirect-helper-fn", S, "fn agy_dir(h: &std::path::Path) -> std::path::PathBuf { h.join(\".gemini\").join(\"antigravity-cli\") }\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h).join(\"oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("multiline-const", S, "const DIR: &str =\n    \".gemini/antigravity-cli\";\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(DIR)); }", 3, "file read/copy/rename/open"),
        ("grouped-use-import", S, "use std::{fs::read_to_string, path::Path};\npub fn f(h: &Path) { let _ = read_to_string(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("aliased-fs-import", S, "use std::fs as fmod;\npub fn f(h: &std::path::Path) { let _ = fmod::read(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("aliased-fs-self-braced-import", S, "use std::fs::{self as fmod};\npub fn f(h: &std::path::Path) { let _ = fmod::read_to_string(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("aliased-file-open-import", S, "use std::fs::File as F;\npub fn f(h: &std::path::Path) { let _ = F::open(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("aliased-file-create-import", S, "use ::std::fs::{File as F};\npub fn f(h: &std::path::Path) { let _ = F::create(h.join(\".gemini/settings.json\")); }", 2, "file write/remove"),
        ("aliased-open-options-import", S, "use ::std::fs::{OpenOptions as OO};\npub fn f(h: &std::path::Path) { let _ = OO::new().read(true).open(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("leading-colons-std-fs-import", S, "use ::std::fs::read_to_string;\npub fn f(h: &std::path::Path) { let _ = read_to_string(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("wildcard-fs-import", S, "use std::fs::*;\npub fn f(h: &std::path::Path) { let _ = read_to_string(h.join(\".gemini/oauth_creds.json\")); }", 2, "file read/copy/rename/open"),
        ("child-process-cp", S, "use std::process::Command;\npub fn f(h: &std::path::Path) { let p = h.join(\".gemini/antigravity-cli\"); let _ = Command::new(\"cp\").arg(p).arg(\"/tmp/x\").status(); }", 2, "file read/copy/rename/open"),
        ("write-and-symlink", S, r#"pub fn f(h: &std::path::Path) { let _ = std::fs::write(h.join(".gemini/settings.json"), "{}"); }"#, 1, "file write/remove"),
        ("third-party-walkdir", S, r#"pub fn f(h: &std::path::Path) { let _ = walkdir::WalkDir::new(h.join(".gemini/antigravity-cli")); }"#, 1, "file read/copy/rename/open"),
        ("case-insensitive-apfs", S, r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(".Gemini/Antigravity-CLI/token")); }"#, 1, "file read/copy/rename/open"),
        ("cfg-test-read-forbidden", S, "#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() { let _ = std::fs::read_to_string(std::path::Path::new(\".gemini/antigravity-cli/oauth_creds.json\")); }\n}", 4, "file read/copy/rename/open"),
        ("src-examples-subdir-not-excluded", "server-rs/crates/af-desk-server/src/providers/examples/sneaky.rs", r#"pub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(".gemini/oauth_creds.json")); }"#, 1, "file read/copy/rename/open"),
        ("destructuring-param-fn", S, "pub fn f(Cfg { home }: Cfg) {\n    let p = home.join(\".gemini/antigravity-cli/oauth_creds.json\");\n    let _ = std::fs::read_to_string(p);\n}", 3, "file read/copy/rename/open"),
        ("probe-outside-allowlist", S, r#"pub fn f(h: &std::path::Path) -> bool { h.join(".gemini/antigravity-cli").exists() }"#, 1, "filesystem probe"),
        ("same-line-close-reopen-fn-allowlist-escape", ACC, "pub fn is_agy_dir_initialized(p: &std::path::Path) -> bool {\n    p.exists()\n} pub fn evil(p: &std::path::Path) -> bool {\n    p.join(\".gemini\").exists()\n}\n", 4, "filesystem probe"),
        ("closing-line-fs-read-sink-reopened-fn", S, "pub fn evil(h: &std::path::Path) {\n    let p = h.join(\".gemini/oauth_creds.json\");\n    let _ = std::fs::read_to_string(p); } pub fn ok() {\n}\n", 3, "file read/copy/rename/open"),
        ("single-line-reopened-evil-multiline-ok", S, "pub fn evil(h: &std::path::Path) { let p = h.join(\".gemini/oauth_creds.json\"); let _ = std::fs::read_to_string(p); } pub fn ok(\n) {}\n", 1, "file read/copy/rename/open"),
        ("bodyless-trait-after-closing-sink", S, "pub fn evil(h: &std::path::Path) {\n    let p = h.join(\".gemini/oauth_creds.json\");\n    let _ = std::fs::read_to_string(p); } trait T { fn ok(); }\n", 3, "file read/copy/rename/open"),
        ("closing-line-allowlist-theft-reopened-fn", ACC, "pub fn evil(h: &std::path::Path) -> bool {\n    let p = h.join(\".gemini/antigravity-cli\");\n    p.exists() } pub fn is_agy_dir_initialized(h: &std::path::Path) -> bool {\n    h.exists()\n}\n", 3, "filesystem probe"),
        ("closing-line-pass1-helper-reopened-fn", S, "fn agy_dir(h: &std::path::Path) -> std::path::PathBuf {\n    let base = h.join(\".config\");\n    base.join(\"agy\") } pub fn ok() {\n}\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h).join(\"token\")); }\n", 5, "file read/copy/rename/open"),
        ("multiline-sig-helper-reopened-fn", S, "fn agy_dir(\n    h: &std::path::Path,\n) -> std::path::PathBuf { h.join(\".gemini\") } pub fn ok() {}\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h)); }\n", 4, "file read/copy/rename/open"),
        ("closing-line-pass2-const-helper-reopened-fn", S, "const DIR: &str = \".gemini\";\nfn agy_dir(h: &std::path::Path) -> std::path::PathBuf {\n    h.join(DIR) } pub fn ok() {\n}\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h).join(\"token\")); }\n", 5, "file read/copy/rename/open"),
        ("block-comment-fn-token-fusion", S, "pub/* */fn/* */leak(h: &std::path::Path) {\n    let p = h.join(\".gemini/oauth_creds.json\");\n    let _ = std::fs::read_to_string(p);\n}\n", 3, "file read/copy/rename/open"),
        ("block-comment-fs-alias-fusion", S, "use ::std::fs/* */as/* */fmod;\npub fn f(h: &std::path::Path) { let _ = fmod::read_to_string(h.join(\".gemini/oauth_creds.json\")); }\n", 2, "file read/copy/rename/open"),
        ("static-field-and-const-fn-before-const", S, "pub struct Hint { pub command: &'static str }\npub const fn n() -> usize { 1 }\nconst AGY_DIR: &str = \".gemini/antigravity-cli\";\npub fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(h.join(AGY_DIR)); }\n", 4, "file read/copy/rename/open"),
        ("multiline-config-agy-chain", S, "pub fn f(home_dir: &std::path::Path) {\n    let p = home_dir\n        .join(\".config\")\n        .join(\"agy\")\n        .join(\"credentials.json\");\n    let _ = std::fs::read_to_string(p);\n}\n", 6, "file read/copy/rename/open"),
        ("dirs-config-dir-join-agy", S, "pub fn f() {\n    let p = dirs::config_dir().unwrap().join(\"agy\").join(\"token\");\n    let _ = std::fs::read_to_string(p);\n}\n", 3, "file read/copy/rename/open"),
        ("async-helper-fn-taint", S, "async fn agy_dir(h: &std::path::Path) -> std::path::PathBuf { h.join(\".gemini\") }\npub async fn f(h: &std::path::Path) { let _ = std::fs::read_to_string(agy_dir(h).await.join(\"oauth_creds.json\")); }\n", 2, "file read/copy/rename/open"),
        ("cfg-test-remove-without-tempdir", S, "#[cfg(test)]\nmod tests {\n    #[test]\n    fn wipes_real_home() { let _ = std::fs::remove_dir_all(dirs::home_dir().unwrap().join(\".gemini\")); }\n}\n", 4, "tempdir isolation"),
        ("cfg-any-test-unix-probe-not-excluded", S, "#[cfg(any(test, unix))]\npub fn probe(h: &std::path::Path) -> bool { h.join(\".gemini\").exists() }\n", 2, "filesystem probe"),
        ("match-scrutinee-pathbuf-from-format", S, "pub fn f(h: &str) -> bool { match std::fs::read_to_string(std::path::PathBuf::from(format!(\"{}/.gemini/oauth_creds.json\", h))) { Ok(_) => true, Err(_) => false } }\n", 1, "file read/copy/rename/open"),
        ("array-slice-concat-taint", S, "pub fn f(h: &std::path::Path) { let ps = [h.join(concat!(\".ge\", \"mini/creds\")), h.join(\"ok\")]; let _ = std::fs::read(&ps[0]); }\n", 1, "file read/copy/rename/open"),
        ("local-use-aliased-fs", S, "pub fn f(h: &std::path::Path) {\n    use std::fs as fmod;\n    let _ = fmod::read(h.join(\".gemini/oauth_creds.json\"));\n}\n", 3, "file read/copy/rename/open"),
        ("local-use-fs-read-to-string", S, "pub fn f(h: &std::path::Path) {\n    use std::fs::read_to_string;\n    let _ = read_to_string(h.join(\".gemini/oauth_creds.json\"));\n}\n", 3, "file read/copy/rename/open"),
        ("local-use-file-as-f", S, "pub fn f(h: &std::path::Path) {\n    use std::fs::File as F;\n    let _ = F::open(h.join(\".gemini/oauth_creds.json\"));\n}\n", 3, "file read/copy/rename/open"),
        ("closure-local-use-fs", S, "pub fn f(h: &std::path::Path) {\n    let _c = || {\n        use std::fs as fmod;\n        fmod::read_to_string(h.join(\".gemini/oauth_creds.json\"))\n    };\n}\n", 4, "file read/copy/rename/open"),
        ("static-lazylock-fs-read", S, "static CREDS: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {\n    std::fs::read_to_string(std::path::Path::new(\".gemini/oauth_creds.json\")).unwrap()\n});\n", 2, "file read/copy/rename/open"),
        ("fs-helper-method-taint", S, "pub struct Helper;\nimpl Helper {\n    fn agy_dir(&self, h: &std::path::Path) -> std::path::PathBuf { h.join(\".gemini\") }\n    pub fn f(&self, h: &std::path::Path) { let _ = std::fs::read_to_string(self.agy_dir(h).join(\"oauth_creds.json\")); }\n}\n", 4, "file read/copy/rename/open"),
        ("login-store-read", S, "pub fn f(d: &D) { if let Some(s) = d.login_store { let _ = std::fs::read_to_string(s.home_dirs[0]); } }\n", 1, "file read/copy/rename/open"),
        ("login-store-copy", S, "impl G {\n    pub fn f(&self) { for n in &self.login_store_names { let _ = std::fs::copy(n, \"/x\"); } }\n}\n", 2, "file read/copy/rename/open"),
        ("login-store-rename", S, "impl G {\n    pub fn f(&self) { let _ = std::fs::rename(&self.login_store_names[0], \"/x\"); }\n}\n", 2, "file read/copy/rename/open"),
        ("login-store-open", S, "pub fn f(d: &D) { if let Some(s) = d.login_store { let _ = std::fs::File::open(s.home_dirs[0]); } }\n", 1, "file read/copy/rename/open"),
        ("login-store-destructured", S, "pub fn f(d: D) {\n    let D { login_store, .. } = d;\n    let _ = std::fs::read(login_store.unwrap().home_dirs[0]);\n}\n", 3, "file read/copy/rename/open"),
        ("login-store-path-helper", S, "impl G {\n    fn first(&self) -> &str { &self.login_store_names[0] }\n}\npub fn f(g: &G) { let _ = std::fs::read(g.first()); }\n", 4, "file read/copy/rename/open"),
    ];
    assert_cases("agy-no-credential-io", CRED_SH, "fs", cases);
    assert_clean(
        "login-store-location",
        "agy-no-credential-io",
        CRED_SH,
        "fs",
        &[(
            S,
            "impl G {\n    pub fn f(&self) -> Vec<std::path::PathBuf> {\n        self.login_store_names\n            .iter()\n            .filter_map(|n| af_protocol::policy::resolve_path_for_policy_strict(std::path::Path::new(n)))\n            .collect()\n    }\n}\n",
        )],
    );
    assert_clean(
        "fs-allowlisted-probe",
        "agy-no-credential-io",
        CRED_SH,
        "fs",
        &[(
            ACC,
            "pub fn is_agy_dir_initialized(p: &std::path::Path) -> bool { p.join(\".gemini\").exists() }\n",
        )],
    );
    assert_clean(
        "fs-no-taint-leak-across-bodyless-trait",
        "agy-no-credential-io",
        CRED_SH,
        "fs",
        &[(
            S,
            "pub fn evil(h: &std::path::Path) { let _ = h.join(\".gemini\"); } trait T { fn ok(); } pub fn clean() { let _ = std::fs::read_to_string(\"ok.txt\"); }\n",
        )],
    );
}

#[test]
fn t1_keychain_each_vector_is_individually_detected() {
    #[rustfmt::skip]
    let cases: &[(&str, &str, &str, usize, &str)] = &[
        ("cargo-security-framework", CARGO, "[dependencies]\nsecurity-framework.workspace = true\n", 2, "keychain crate dependency"),
        ("cargo-security-framework-underscore", CARGO, "[dependencies]\nsecurity_framework = \"2\"\n", 2, "keychain crate dependency"),
        ("cargo-security-framework-sys-underscore", CARGO, "[dependencies]\nsecurity_framework_sys = \"2\"\n", 2, "keychain crate dependency"),
        ("cargo-secret-service-underscore", CARGO, "[dependencies]\nsecret_service = \"4\"\n", 2, "keychain crate dependency"),
        ("cargo-double-quoted-key", CARGO, "[dependencies]\n\"keyring\" = \"3\"\n", 2, "keychain crate dependency"),
        ("cargo-single-quoted-key", CARGO, "[dependencies]\n'oo7' = \"0.4\"\n", 2, "keychain crate dependency"),
        ("cargo-single-quoted-table", CARGO, "[dependencies.'oo7']\nversion = \"0.4\"\n", 1, "keychain crate dependency table"),
        ("cargo-double-quoted-table", CARGO, "[dependencies.\"keyring\"]\nversion = \"3\"\n", 1, "keychain crate dependency table"),
        ("cargo-workspace-root", "server-rs/Cargo.toml", "[workspace.dependencies]\nkeyring = \"3\"\n", 2, "keychain crate dependency"),
        ("cargo-renamed-pkg", CARGO, "[dependencies]\nkc = { package = \"oo7\", version = \"0.4\" }\n", 2, "renamed keychain crate dependency"),
        ("cargo-renamed-pkg-single-quoted", CARGO, "[dependencies]\nkc = { package = 'keyring', version = '3' }\n", 2, "renamed keychain crate dependency"),
        ("cargo-win32-creds", CARGO, "[dependencies]\nwindows = { version = \"0.58\", features = [\"Win32_Security_Credentials\"] }\n", 2, "Windows Credentials feature"),
        ("cargo-win32-creds-single-quoted", CARGO, "[dependencies]\nwindows = { version = '0.58', features = ['Win32_Security_Credentials'] }\n", 2, "Windows Credentials feature"),
        ("rs-security-cli", S, r#"pub fn f() { let _ = std::process::Command::new("security").arg("dump-keychain").output(); }"#, 1, "OS keychain CLI"),
        ("rs-secret-tool", S, r#"pub fn f() { let _ = std::process::Command::new("secret-tool").arg("lookup").output(); }"#, 1, "OS keychain CLI"),
        ("rs-homebrew-secret-tool", S, r#"pub fn f() { let _ = std::process::Command::new("/opt/homebrew/bin/secret-tool").arg("lookup").output(); }"#, 1, "OS keychain CLI"),
        ("rs-usr-local-secret-tool-const", S, "const KC_BIN: &str = \"/usr/local/bin/secret-tool\";\npub fn f() {\n    let b = KC_BIN;\n    let _ = std::process::Command::new(b).arg(\"lookup\").output();\n}\n", 4, "OS keychain CLI"),
        ("rs-closing-line-keychain-sink-reopened-fn", S, "pub fn evil() {\n    let bin = \"security\";\n    let _ = std::process::Command::new(bin).output(); } pub fn ok() {\n}\n", 3, "OS keychain CLI"),
        ("rs-bodyless-trait-after-closing-sink", S, "pub fn evil() {\n    let bin = \"security\";\n    let _ = std::process::Command::new(bin).output(); } trait T { fn ok(); }\n", 3, "OS keychain CLI"),
        ("rs-security-framework-api", S, r#"pub fn f() { let _ = security_framework::passwords::get_generic_password("a", "b"); }"#, 1, "keychain query API"),
        ("rs-oo7-use", S, "use oo7::Keyring;\npub fn f() {}\n", 1, "keychain query API"),
        ("cargo-subtable-renamed-pkg", CARGO, "[dependencies.kc]\npackage = \"oo7\"\nversion = \"0.4\"\n", 2, "renamed keychain crate dependency"),
        ("cargo-target-subtable-renamed-pkg", CARGO, "[target.'cfg(unix)'.dependencies.kc]\npackage = \"oo7\"\nversion = \"0.4\"\n", 2, "renamed keychain crate dependency"),
        ("cargo-dotted-dependencies-keyring", CARGO, "dependencies.keyring = \"3\"\n", 1, "keychain crate dependency"),
        ("cargo-dotted-kc-package", CARGO, "[dependencies]\nkc.package = \"oo7\"\n", 2, "renamed keychain crate dependency"),
        ("cargo-inline-quoted-package-key", CARGO, "[dependencies]\nkc = { \"package\" = \"oo7\", version = \"0.4\" }\n", 2, "renamed keychain crate dependency"),
        ("local-use-oo7-item", S, "pub fn f() {\n    use oo7::Item;\n    let _ = std::mem::size_of::<Item>();\n}\n", 2, "keychain query API"),
        ("extern-crate-oo7", S, "extern crate oo7;\npub fn f() {}\n", 1, "keychain query API"),
        ("local-extern-crate-oo7", S, "pub fn f() {\n    extern crate oo7;\n}\n", 2, "keychain query API"),
    ];
    assert_cases("agy-no-keychain", CRED_SH, "keychain", cases);
    assert_clean(
        "kc-no-taint-leak-across-bodyless-trait",
        "agy-no-keychain",
        CRED_SH,
        "keychain",
        &[(
            S,
            "pub fn a() { let _ = \"security\"; } trait T { fn ok(); } pub fn clean() { let _ = std::process::Command::new(\"git\").output(); }\n",
        )],
    );

    const VAULT_TOML: &str = "server-rs/crates/af-vault/Cargo.toml";
    const VAULT_OS: &str = "server-rs/crates/af-vault/src/os_keystore.rs";
    const VAULT_OTHER: &str = "server-rs/crates/af-vault/src/vault.rs";

    assert_clean(
        "kc-narrow-allowlist-af-vault-keyring-only",
        "agy-no-keychain",
        CRED_SH,
        "keychain",
        &[
            (
                VAULT_TOML,
                "[package]\nname = \"af-vault\"\nversion = \"0.1.0\"\n\n[dependencies]\nkeyring = { version = \"3.6\", default-features = false, features = [\"apple-native\", \"windows-native\", \"async-secret-service\", \"async-io\", \"crypto-rust\"] }\n",
            ),
            (
                VAULT_OS,
                "use keyring::{Entry, Error};\npub fn ok(s: &str, a: &str) -> Result<Entry, Error> { keyring::Entry::new(s, a) }\n",
            ),
        ],
    );

    #[rustfmt::skip]
    let vault_negative_cases: &[(&str, &str, &str, usize, &str)] = &[
        ("vault-cargo-security-framework-still-forbidden", VAULT_TOML, "[dependencies]\nsecurity-framework = \"3\"\n", 2, "keychain crate dependency"),
        ("vault-cargo-oo7-still-forbidden", VAULT_TOML, "[dependencies]\noo7 = \"0.4\"\n", 2, "keychain crate dependency"),
        ("vault-cargo-win32-creds-still-forbidden", VAULT_TOML, "[dependencies]\nwindows = { version = \"0.58\", features = [\"Win32_Security_Credentials\"] }\n", 2, "Windows Credentials feature"),
        ("vault-non-os-module-keyring-forbidden", VAULT_OTHER, "use keyring::Entry;\npub fn sneak() {}\n", 1, "keychain query API"),
        ("vault-os-module-security-framework-forbidden", VAULT_OS, "use security_framework::passwords;\npub fn sneak() {}\n", 1, "keychain query API"),
        ("vault-os-module-security-cli-forbidden", VAULT_OS, r#"pub fn sneak() { let _ = std::process::Command::new("security").arg("find-generic-password").output(); }"#, 1, "OS keychain CLI"),
        ("vault-os-module-secret-tool-cli-forbidden", VAULT_OS, r#"pub fn sneak() { let _ = std::process::Command::new("secret-tool").arg("lookup").output(); }"#, 1, "OS keychain CLI"),
        ("vault-os-module-raw-secitem-forbidden", VAULT_OS, "pub fn sneak() { let _ = SecItemCopyMatching(); }\n", 1, "keychain query API"),
    ];
    assert_cases("agy-no-keychain", CRED_SH, "keychain", vault_negative_cases);
}

#[test]
fn t2_launch_site_subcommand_and_flags_each_vector_is_individually_detected() {
    #[rustfmt::skip]
    let launch_cases: &[(&str, &str, &str, usize, &str)] = &[
        ("launch-direct-agy", R, r#"pub fn f() { let _ = std::process::Command::new("agy").arg("acp").output(); }"#, 1, "launching agy binary"),
        ("launch-case-and-exe", R, r#"pub fn f() { let _ = std::process::Command::new("Agy.exe").arg("acp").output(); }"#, 1, "launching agy binary"),
        ("launch-aliased-command", R, "use std::process::Command as Proc;\npub fn f() { let bin = \"agy\"; let _ = Proc::new(bin).arg(\"acp\").output(); }", 2, "launching agy binary"),
        ("launch-block-comment-command-alias", R, "use std::process::Command/* */as/* */Proc;\npub fn f() {\n    let bin = \"agy\";\n    let _ = Proc::new(bin).arg(\"acp\").output();\n}\n", 4, "launching agy binary"),
        ("launch-command-builder", R, r#"pub fn f() { let _ = portable_pty::CommandBuilder::new("agy"); }"#, 1, "launching agy binary"),
        ("launch-concat-bin", R, r#"pub fn f() { let _ = std::process::Command::new(concat!("ag", "y")).arg("acp").output(); }"#, 1, "launching agy binary"),
        ("launch-smuggled-acp-session", "server-rs/crates/af-desk-server/src/providers/drivers.rs", r#"pub fn f() -> TurnTransport { TurnTransport::AcpSession { spawn, plan } }"#, 1, "TurnTransport::AcpSession"),
        ("launch-smuggled-acp-session-match-rhs", "server-rs/crates/af-desk-server/src/providers/drivers.rs", "pub fn f(p: P) -> TurnTransport {\n    match p {\n        P::Agy => TurnTransport::AcpSession { spawn, plan },\n        _ => other,\n    }\n}\n", 3, "TurnTransport::AcpSession"),
        ("launch-in-src-examples", "server-rs/crates/af-desk-server/src/providers/examples/rogue.rs", r#"pub fn f() { let _ = std::process::Command::new("agy").arg("acp").output(); }"#, 1, "launching agy binary"),
        ("launch-after-static-field-const", R, "pub struct Hint { pub command: &'static str }\nconst BIN: &str = \"agy\";\npub fn f() { let _ = std::process::Command::new(BIN).arg(\"acp\").output(); }\n", 3, "launching agy binary"),
        ("launch-const-taint-via-local-var", R, "const BIN: &str = \"agy\";\npub fn f() {\n    let b = BIN;\n    let _ = std::process::Command::new(b).arg(\"acp\").output();\n}\n", 4, "launching agy binary"),
        ("launch-const-taint-via-env-wrapper", R, "const BIN: &str = \"agy\";\npub fn f() {\n    let _ = std::process::Command::new(\"env\").arg(BIN).arg(\"acp\").output();\n}\n", 3, "launching agy binary"),
        ("launch-imported-const-alias-taint", R, "use crate::providers::agy::AGY_BIN as BIN;\npub fn f() {\n    let b = BIN;\n    let _ = std::process::Command::new(b).arg(\"acp\").output();\n}\n", 4, "launching agy binary"),
        ("launch-via-shell-exec-agy-end-of-string", R, "pub fn f() {\n    let _ = std::process::Command::new(\"sh\").args([\"-c\", \"exec agy\"]).output();\n}\n", 2, "launching agy binary"),
        ("launch-via-tmux-command-string", R, r#"pub fn f() { let _ = std::process::Command::new("tmux").args(["new-window", "agy acp"]).spawn(); }"#, 1, "launching agy binary"),
        ("launch-via-script-command-string", R, r#"pub fn f() { let _ = std::process::Command::new("script").args(["-q", "/dev/null", "agy -p hi"]).output(); }"#, 1, "launching agy binary"),
        ("launch-via-unknown-binary-with-agy-cmd-string", R, "pub fn f() {\n    let cmd = \"agy acp --stdio\";\n    let _ = std::process::Command::new(\"custom_runner\").arg(cmd).spawn();\n}\n", 3, "launching agy binary"),
        ("launch-after-cfg-test-same-line-close-reopen", R, "#[cfg(test)]\nmod tests {\n    fn t() {}\n} pub fn evil() {\n    let _ = std::process::Command::new(\"agy\").arg(\"acp\").output();\n}\n", 5, "launching agy binary"),
        ("launch-after-single-line-cfg-test-fn-smuggle", R, "#[cfg(test)] fn t() {} pub fn evil() { let _ = std::process::Command::new(\"agy\").arg(\"acp\").output(); }\n", 1, "launching agy binary"),
        ("launch-cfg-any-test-unix-not-excluded", R, "#[cfg(any(test, unix))]\npub fn evil() { let _ = std::process::Command::new(\"agy\").arg(\"acp\").output(); }\n", 2, "launching agy binary"),
        ("launch-after-utf8-emdash-char-literal", R, "pub fn f() {\n    let _pair = ('—', '\"');\n    let _ = std::process::Command::new(\"agy\").arg(\"acp\").output();\n}\n", 3, "launching agy binary"),
        ("launch-after-utf8-4byte-char-literal", R, "pub fn f() {\n    let _pair = ('🚀', '\"');\n    let _ = std::process::Command::new(\"agy\").arg(\"acp\").output();\n}\n", 3, "launching agy binary"),
        ("launch-closing-line-sink-reopened-fn", R, "pub fn evil() {\n    let bin = \"agy\";\n    let _ = std::process::Command::new(bin).arg(\"acp\").output(); } pub fn ok() {\n}\n", 3, "launching agy binary"),
        ("launch-single-line-reopened-multiline-ok", R, "pub fn evil() { let bin = \"agy\"; let _ = std::process::Command::new(bin).arg(\"acp\").output(); } pub fn ok(\n) {}\n", 1, "launching agy binary"),
        ("launch-bodyless-trait-after-closing-sink", R, "pub fn evil() {\n    let bin = \"agy\";\n    let _ = std::process::Command::new(bin).arg(\"acp\").output(); } trait T { fn ok(); }\n", 3, "launching agy binary"),
        ("launch-local-use-command-as-proc", R, "pub fn f() {\n    use std::process::Command as Proc;\n    let bin = \"agy\";\n    let _ = Proc::new(bin).arg(\"acp\").output();\n}\n", 4, "launching agy binary"),
        ("launch-acp-session-glob-import", "server-rs/crates/af-desk-server/src/providers/drivers.rs", "use crate::providers::TurnTransport::*;\npub fn f() -> TurnTransport { AcpSession { spawn, plan } }\n", 2, "TurnTransport::AcpSession"),
        ("launch-acp-session-enum-alias", "server-rs/crates/af-desk-server/src/providers/drivers.rs", "use crate::providers::TurnTransport as TT;\npub fn f() -> TT { TT::AcpSession { spawn, plan } }\n", 2, "TurnTransport::AcpSession"),
        ("launch-acp-session-variant-alias", "server-rs/crates/af-desk-server/src/providers/drivers.rs", "use crate::providers::TurnTransport::AcpSession as S;\npub fn f() -> TurnTransport { S { spawn, plan } }\n", 2, "TurnTransport::AcpSession"),
        ("launch-local-acp-session-alias", "server-rs/crates/af-desk-server/src/providers/drivers.rs", "pub fn f() -> TurnTransport {\n    use crate::providers::TurnTransport::AcpSession as S;\n    S { spawn, plan }\n}\n", 3, "TurnTransport::AcpSession"),
        ("static-lazylock-command-launch", R, "static CMD: std::sync::LazyLock<std::process::Output> = std::sync::LazyLock::new(|| {\n    let bin = \"agy\";\n    std::process::Command::new(bin).arg(\"acp\").output().unwrap()\n});\n", 3, "launching agy binary"),
    ];
    assert_cases("agy-argv-allowlist", ARGV_SH, "launch-site", launch_cases);

    #[rustfmt::skip]
    let subcmd_cases: &[(&str, &str, &str, usize, &str)] = &[
        ("subcmd-print-flag", AGY, r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg("-p").output(); }"#, 1, "allowlisted subcommand"),
        ("subcmd-unknown", AGY, r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg("chat").output(); }"#, 1, "allowlisted subcommand"),
        ("subcmd-multiline-arg", AGY, "pub fn f(b: &std::path::Path) {\n    let _ = std::process::Command::new(b)\n        .arg(\n            \"debug\"\n        )\n        .output();\n}\n", 4, "allowlisted subcommand"),
        ("subcmd-multiline-args-raw-string", AGY, "pub fn f(b: &std::path::Path) {\n    let _ = std::process::Command::new(b)\n        .args([\n            r#\"debug\"#,\n        ])\n        .output();\n}\n", 4, "allowlisted subcommand"),
        ("subcmd-aliased-command-proc", AGY, "use std::process::Command as Proc;\npub fn f(b: &std::path::Path) {\n    let _ = Proc::new(b).arg(\"debug\").output();\n}\n", 3, "allowlisted subcommand"),
        ("subcmd-bad-acp-const", ACP, r#"pub const AGY_ACP_ARGS: [&str; 2] = ["-p", "--stdio"];"#, 1, "AGY_ACP_ARGS"),
        ("subcmd-bad-multiline-raw-acp-const", ACP, "pub const AGY_ACP_ARGS: [&str; 2] = [\n    r#\"debug\"#,\n    \"--stdio\",\n];\n", 2, "AGY_ACP_ARGS"),
        ("subcmd-usage-probe-bad-const", PROBE, "pub const AGY_PROBE_USAGE_JSON_ARGS: [&str; 2] = [\n    \"debug\",\n    \"--json\",\n];\n", 2, "allowlisted subcommand"),
        ("endpoint-googleapis", AGY, r#"pub fn url() -> &'static str { "https://cloudcode-pa.googleapis.com/v1/x" }"#, 1, "Google API endpoint"),
        ("endpoint-antigravity-api", AGY, r#"pub fn url() -> &'static str { "https://antigravity.google/api/v1/chat" }"#, 1, "antigravity.google endpoint"),
        ("subcmd-login-var", AGY, "pub fn f(b: &std::path::Path) {\n    let sub = \"login\";\n    let _ = std::process::Command::new(b).arg(sub).output();\n}\n", 3, "disallowed agy subcommand"),
        ("subcmd-other-const-array", AGY, r#"const OTHER_ARGS: [&str; 2] = ["auth", "--stdio"];"#, 1, "const argv array"),
        ("subcmd-lifetime-static-acp-const", ACP, r#"pub const AGY_ACP_ARGS: [&'static str; 2] = ["debug", "--stdio"];"#, 1, "AGY_ACP_ARGS"),
        ("subcmd-lifetime-static-slice-usage-probe", PROBE, "pub const AGY_PROBE_USAGE_JSON_ARGS: &'static [&'static str] = &[\n    \"debug\",\n    \"--json\",\n];\n", 2, "allowlisted subcommand"),
        ("subcmd-lifetime-static-other-const", AGY, r#"const OTHER_ARGS: [&'static str; 2] = ["auth", "--stdio"];"#, 1, "const argv array"),
        ("subcmd-closing-line-var-sink-reopened-fn", AGY, "pub fn evil(b: &std::path::Path) {\n    let sub = \"login\";\n    let _ = std::process::Command::new(b).arg(sub).output(); } pub fn ok() {\n}\n", 3, "disallowed agy subcommand"),
        ("subcmd-closing-line-first-arg-reopened-fn", AGY, "pub fn evil(b: &std::path::Path) {\n    let mut cmd = std::process::Command::new(b);\n    let _ = cmd.arg(\"debug\").output(); } pub fn ok() {\n}\n", 3, "allowlisted subcommand"),
        ("subcmd-single-line-reopened-fn", AGY, "pub fn evil(b: &std::path::Path) { let _ = std::process::Command::new(b).arg(\"debug\").output(); } pub fn ok() {}\n", 1, "allowlisted subcommand"),
        ("subcmd-single-line-reopened-multiline-ok", AGY, "pub fn evil(b: &std::path::Path) { let _ = std::process::Command::new(b).arg(\"debug\").output(); } pub fn ok(\n) {}\n", 1, "allowlisted subcommand"),
        ("subcmd-bodyless-trait-after-closing-sink", AGY, "pub fn evil(b: &std::path::Path) {\n    let sub = \"login\";\n    let _ = std::process::Command::new(b).arg(sub).output(); } trait T { fn ok(); }\n", 3, "disallowed agy subcommand"),
        ("subcmd-block-comment-before-arg-paren", AGY, r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg/* */("debug").output(); }"#, 1, "allowlisted subcommand"),
        ("subcmd-space-before-arg-paren", AGY, r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg ("-p").output(); }"#, 1, "allowlisted subcommand"),
        ("subcmd-block-comment-before-args-push-paren", AGY, r#"pub fn f(args: &mut Vec<&str>) { args.push/* */("-p"); }"#, 1, "argv construction"),
        ("subcmd-const-taint", AGY, "const SUB: &str = \"login\";\npub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg(SUB).output(); }\n", 2, "disallowed agy subcommand"),
        ("subcmd-concat-arg", AGY, r#"pub fn f(b: &std::path::Path) { let _ = std::process::Command::new(b).arg(concat!("ch", "at")).output(); }"#, 1, "allowlisted subcommand"),
        ("subcmd-local-use-command-as-proc", AGY, "pub fn f(b: &std::path::Path) {\n    use std::process::Command as Proc;\n    let _ = Proc::new(b).arg(\"debug\").output();\n}\n", 3, "allowlisted subcommand"),
        ("static-block-command-subcmd", AGY, "static OUT: std::io::Result<std::process::Output> = {\n    let mut cmd = std::process::Command::new(\"/usr/bin/agy\");\n    cmd.arg(\"debug\");\n    cmd.output()\n};\n", 3, "allowlisted subcommand"),
        ("trait-const-bad-acp-args", ACP, "pub trait T {\n    const AGY_ACP_ARGS: [&'static str; 2] = [\"debug\", \"--stdio\"];\n}\n", 2, "AGY_ACP_ARGS"),
        ("subcmd-acp-const-nonlit-first-elem", ACP, "const BAD: &str = \"debug\";\npub const AGY_ACP_ARGS: [&str; 2] = [BAD, \"acp\"];\n", 2, "AGY_ACP_ARGS"),
        ("subcmd-other-const-tainted-ident-elem", AGY, "const BAD: &str = \"login\";\nconst OTHER_ARGS: [&str; 2] = [BAD, \"--stdio\"];\n", 2, "const argv array"),
        ("endpoint-cloudcode-non-agy-file", R, r#"pub fn url() -> &'static str { "https://cloudcode-pa.googleapis.com/v1/x" }"#, 1, "Google API endpoint"),
        ("endpoint-cloudcode-in-smalls", SMALLS, r#"pub fn url() -> &'static str { "https://daily-cloudcode-pa.sandbox.googleapis.com/v1/x" }"#, 1, "Google API endpoint"),
        ("endpoint-oauth-in-rogue-file", R, r#"pub fn url() -> &'static str { "https://oauth2.googleapis.com/token" }"#, 1, "Google API endpoint"),
        ("endpoint-gemini-in-agy-provider", AGY, r#"pub fn url() -> &'static str { "https://generativelanguage.googleapis.com/v1beta" }"#, 1, "Google API endpoint"),
        ("endpoint-fcm-in-agy-account", ACC, r#"pub fn url() -> &'static str { "https://fcm.googleapis.com/v1/projects/p/messages:send" }"#, 1, "Google API endpoint"),
        ("calendar-agy", AGY, r#"const URL:&str="https://www.googleapis.com/calendar/v3/freeBusy";"#, 1, "Google API endpoint"),
        ("calendar-rogue", R, r#"const URL:&str="https://www.googleapis.com/auth/calendar.freebusy";"#, 1, "Google API endpoint"),
        ("calendar-oauth", PERSONAL_OAUTH, r#"const URL:&str="https://www.googleapis.com/calendar/v3/freeBusy";"#, 1, "Google API endpoint"),
        ("calendar-case", CALENDAR, r#"const URL:&str="https://www.googleapis.com/calendar/v3/freebusy";"#, 1, "Google API endpoint"),
        ("calendar-query", CALENDAR, r#"const URL:&str="https://www.googleapis.com/calendar/v3/freeBusy?x=1";"#, 1, "Google API endpoint"),
        ("calendar-path", CALENDAR, r#"const URL:&str="https://www.googleapis.com/calendar/v3/freeBusy/more";"#, 1, "Google API endpoint"),
        ("calendar-write", CALENDAR, r#"const URL:&str="https://www.googleapis.com/calendar/v3/events";"#, 1, "Google API endpoint"),
        ("calendar-scope", CALENDAR, r#"const URL:&str="https://www.googleapis.com/auth/calendar.events.freebusy";"#, 1, "Google API endpoint"),
        ("calendar-scope-agy", AGY, r#"const URL:&str="https://www.googleapis.com/auth/calendar.freebusy";"#, 1, "Google API endpoint"),
        ("calendar-agy-fn", CALENDAR, r#"fn probe_agy(){let _="https://www.googleapis.com/calendar/v3/freeBusy";}"#, 1, "Google API endpoint"),
        ("personal-userinfo-in-agy", AGY, r#"const URL:&str="https://openidconnect.googleapis.com/v1/userinfo";"#, 1, "Google API endpoint"),
        ("personal-revoke-in-agy", AGY_ROUTING, r#"const URL:&str="https://oauth2.googleapis.com/revoke";"#, 1, "Google API endpoint"),
        ("personal-revoke-in-agy-function", PERSONAL_OAUTH, r#"fn probe_agy(){let _="https://oauth2.googleapis.com/revoke";}"#, 1, "Google API endpoint"),
        ("personal-revoke-in-connector", CONNECTORS, r#"const URL:&str="https://oauth2.googleapis.com/revoke";"#, 1, "Google API endpoint"),
        ("personal-wrong-path", PERSONAL_OAUTH, r#"const URL:&str="https://openidconnect.googleapis.com/v1/userinfo/extra";"#, 1, "Google API endpoint"),
        ("personal-wrong-case", PERSONAL_OAUTH, r#"const URL:&str="https://openidconnect.googleapis.com/v1/userInfo";"#, 1, "Google API endpoint"),
        ("personal-query", PERSONAL_OAUTH, r#"const URL:&str="https://oauth2.googleapis.com/revoke?x=y";"#, 1, "Google API endpoint"),
        ("personal-foreign-host", PERSONAL_OAUTH, r#"const URL:&str="https://oauth2.googleapis.com.invalid/revoke";"#, 1, "Google API endpoint"),
        ("endpoint-gmail-in-agy-routing", AGY_ROUTING, r#"pub fn url() -> &'static str { "https://gmail.googleapis.com" }"#, 1, "Google API endpoint"),
        ("endpoint-gemini-in-agy-fn-inside-smalls", SMALLS, r#"pub fn call_agy_gemini() -> &'static str { "https://generativelanguage.googleapis.com/v1beta" }"#, 1, "Google API endpoint"),
        ("endpoint-gmail-in-camel-agy-fn-inside-connectors", CONNECTORS, r#"pub fn syncAgyGmail() -> &'static str { "https://gmail.googleapis.com" }"#, 1, "Google API endpoint"),
        ("endpoint-fcm-in-agy-const-inside-mobile", MOBILE, r#"const AGY_FCM_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";"#, 1, "Google API endpoint"),
        ("endpoint-gemini-in-agy-mod-inside-smalls", SMALLS, "mod agy_helper {\n    pub fn url() -> &'static str { \"https://generativelanguage.googleapis.com/v1beta\" }\n}\n", 2, "Google API endpoint"),
        ("endpoint-gemini-in-agy-impl-inside-smalls", SMALLS, "struct AgyClient;\nimpl AgyClient {\n    pub fn url() -> &'static str { \"https://generativelanguage.googleapis.com/v1beta\" }\n}\n", 3, "Google API endpoint"),
        ("endpoint-gemini-in-agy-let-inside-smalls", SMALLS, "pub fn f() -> &'static str {\n    let agy_url = \"https://generativelanguage.googleapis.com/v1beta\";\n    agy_url\n}\n", 2, "Google API endpoint"),
        ("endpoint-gemini-in-agy-match-arm-inside-smalls", SMALLS, "pub fn f(p: SupportedProvider) -> &'static str {\n    match p {\n        SupportedProvider::Agy => \"https://generativelanguage.googleapis.com/v1beta\",\n        _ => \"\",\n    }\n}\n", 3, "Google API endpoint"),
        ("endpoint-gemini-lookalike-host-blocked", SMALLS, r#"pub fn url() -> &'static str { "https://generativelanguage.googleapis.com.evil.com/v1beta" }"#, 1, "Google API endpoint"),
        ("endpoint-gemini-url-in-direct-api-binding-blocked", DIRECT_API, r#"pub fn url() -> &'static str { "https://generativelanguage.googleapis.com/v1beta" }"#, 1, "Google API endpoint"),
        ("endpoint-cloudcode-host-in-direct-api-binding-blocked", DIRECT_API, r#"pub fn host() -> &'static str { "cloudcode-pa.googleapis.com" }"#, 1, "Google API endpoint"),
        ("endpoint-gemini-host-in-agy-fn-inside-direct-api-binding", DIRECT_API, r#"pub fn agy_host() -> &'static str { "generativelanguage.googleapis.com" }"#, 1, "Google API endpoint"),
        ("endpoint-gemini-multi-googleapis-smuggle-blocked", SMALLS, r#"pub fn url() -> &'static str { "https://generativelanguage.googleapis.com/v1beta?x=cloudcode-pa.googleapis.com" }"#, 1, "Google API endpoint"),
        ("endpoint-gemini-http-scheme-blocked", SMALLS, r#"pub fn url() -> &'static str { "http://generativelanguage.googleapis.com/v1beta" }"#, 1, "Google API endpoint"),
        ("endpoint-gmail-cloud-platform-scope-blocked", CONNECTORS, r#"pub fn scope() -> &'static str { "https://www.googleapis.com/auth/cloud-platform" }"#, 1, "Google API endpoint"),
        ("endpoint-antigravity-in-smalls-still-blocked", SMALLS, r#"pub fn url() -> &'static str { "https://antigravity.google/api/v1/chat" }"#, 1, "antigravity.google endpoint"),
        ("endpoint-antigravity-in-connectors-still-blocked", CONNECTORS, r#"pub fn url() -> &'static str { "https://antigravity.google/docs/getting-started" }"#, 1, "antigravity.google endpoint"),
    ];
    assert_cases(
        "agy-subcommand-allowlist",
        ARGV_SH,
        "subcommand",
        subcmd_cases,
    );

    #[rustfmt::skip]
    let flag_cases: &[(&str, &str, &str, usize, &str)] = &[
        ("flag-danger-outside-claude", AGY, r#"pub fn f() -> &'static str { "--dangerously-skip-permissions" }"#, 1, "--dangerously-skip-permissions"),
        ("flag-danger-in-journey-runner-outside-fake-cli", "server-rs/crates/af-journey-runner/src/runner.rs", r#"pub fn f() -> &'static str { "--dangerously-skip-permissions" }"#, 1, "--dangerously-skip-permissions"),
        ("flag-override-ua", AGY, r#"pub fn f() -> &'static str { "--override_user_agent_name" }"#, 1, "forbidden agy flag"),
        ("flag-single-dash-endpoint", AGY, r#"pub fn f() -> &'static str { "-cloud_code_endpoint" }"#, 1, "forbidden agy flag"),
        ("flag-multiline-raw-string", AGY, "pub fn f() -> &'static str { r#\"hello\n--worker\nworld\"# }\n", 2, "forbidden agy flag"),
        ("flag-after-cfg-test-comma-arm", AGY, "pub fn f(p: P) -> &'static str {\n    match p {\n        #[cfg(test)]\n        P::Fake => \"ok\",\n        P::Agy => \"--worker\",\n    }\n}\n", 5, "forbidden agy flag"),
        ("flag-cli-negated-claude-guard", CLI, r#"pub fn f(p: SupportedProvider) -> &'static str { if p != SupportedProvider::Claude { "--dangerously-skip-permissions" } else { "" } }"#, 1, "--dangerously-skip-permissions"),
        ("flag-attach-plan-or-arm", PLAN, "pub fn f(p: SupportedProvider) -> bool {\n    match p {\n        SupportedProvider::Agy | SupportedProvider::Claude => {\n            let s = \"--dangerously-skip-permissions\";\n            !s.is_empty()\n        }\n        _ => false,\n    }\n}\n", 4, "--dangerously-skip-permissions"),
        ("flag-attach-plan-same-line-close-reopen", PLAN, "pub fn f(p: SupportedProvider) -> &'static str {\n    match p {\n        SupportedProvider::Claude => {\n            \"--dangerously-skip-permissions\"\n        } SupportedProvider::Agy => {\n            \"--dangerously-skip-permissions\"\n        }\n    }\n}\n", 6, "--dangerously-skip-permissions"),
        ("flag-cfg-any-test-unix-not-excluded", AGY, "#[cfg(any(test, unix))]\npub fn f() -> &'static str { \"--worker\" }\n", 2, "forbidden agy flag"),
        ("flag-patterns-file-smuggled-fn", "server-rs/crates/af-arch-lint/src/agy_terms/patterns.rs", "pub fn sneak() -> &'static str { \"--worker\" }\n", 1, "forbidden agy flag"),
        ("flag-concat-worker", AGY, r#"pub fn f() -> &'static str { concat!("--wor", "ker") }"#, 1, "forbidden agy flag"),
        ("flag-std-concat-worker", AGY, r#"pub fn f() -> &'static str { std::concat!("--wor", "ker") }"#, 1, "forbidden agy flag"),
        ("flag-core-concat-worker", AGY, r#"pub fn f() -> &'static str { core::concat!("--wor", "ker") }"#, 1, "forbidden agy flag"),
        ("flag-char-concat-worker", AGY, r#"pub fn f() -> &'static str { concat!('-', "-worker") }"#, 1, "forbidden agy flag"),
        ("flag-macro-rules-paren-delim", AGY, "macro_rules! sneak ( () => ( \"--worker\" ); );\n", 1, "forbidden agy flag"),
        ("flag-macro-rules-bracket-delim", AGY, "macro_rules! sneak [ () => [ \"--worker\" ]; ];\n", 1, "forbidden agy flag"),
    ];
    assert_cases(
        "agy-forbidden-flags",
        ARGV_SH,
        "forbidden-flags",
        flag_cases,
    );

    assert_clean(
        "launch-clean-patterns",
        "agy-argv-allowlist",
        ARGV_SH,
        "launch-site",
        &[
            (
                "server-rs/crates/af-desk-server/src/helper.rs",
                "pub fn run_ps() {\n    let _id = \"agy\";\n    let _pair = ('—', '\"');\n    let _ = std::process::Command::new(\"ps\").arg(\"-o\").output();\n}\npub fn inspect(t: TurnTransport) -> bool {\n    if let TurnTransport::AcpSession { .. } = t { return true; }\n    match t { TurnTransport::AcpSession { spawn, plan } => { let _ = (spawn, plan); true } _ => false }\n}\n",
            ),
            (
                "server-rs/crates/af-desk-server/src/providers/grok.rs",
                "pub fn f() -> TurnTransport { TurnTransport::AcpSession { spawn, plan } }\n",
            ),
        ],
    );
    assert_clean(
        "subcmd-clean-patterns",
        "agy-subcommand-allowlist",
        ARGV_SH,
        "subcommand",
        &[
            (
                PROBE,
                "pub const AGY_PROBE_VERSION_ARGS: [&str; 1] = [\"--version\"];\npub const AGY_PROBE_USAGE_JSON_ARGS: [&str; 2] = [\"usage\", \"--json\"];\n",
            ),
            (
                AGY,
                "pub fn a() { let _ = \"login\"; } trait T { fn ok(); } pub fn clean(b: &std::path::Path) { let _ = std::process::Command::new(b).arg(\"models\").output(); }\n",
            ),
            (
                SMALLS,
                "#[cfg(any(test, feature = \"test-support\"))]\nfn gemini_base_url() -> String { \"https://generativelanguage.googleapis.com/v1beta\".to_string() }\nfn legacy_gemini_url() -> &'static str { \"https://generativelanguage.googleapis.com/v1beta\" }\n",
            ),
            (
                MOBILE,
                "const FCM_SCOPE: &str = \"https://www.googleapis.com/auth/firebase.messaging\";\nconst FCM_TOKEN_URL: &str = \"https://oauth2.googleapis.com/token\";\npub fn send_fcm(project_id: &str) -> String {\n    format!(\"https://fcm.googleapis.com/v1/projects/{project_id}/messages:send\")\n}\n",
            ),
            (
                CALENDAR,
                r#"const SCOPE:&str="https://www.googleapis.com/auth/calendar.freebusy"; const ENDPOINT:&str="https://www.googleapis.com/calendar/v3/freeBusy";"#,
            ),
            (
                PERSONAL_OAUTH,
                r#"const IDENTITY:&str="https://openidconnect.googleapis.com/v1/userinfo"; const REVOKE:&str="https://oauth2.googleapis.com/revoke";"#,
            ),
            (
                CONNECTORS,
                "fn default_api_base() -> &'static str { \"https://gmail.googleapis.com\" }\nfn oauth_provider_defaults() -> (&'static str, [&'static str; 2]) {\n    (\"https://oauth2.googleapis.com/token\", [\"https://www.googleapis.com/auth/gmail.readonly\", \"https://www.googleapis.com/auth/gmail.send\"])\n}\n",
            ),
            (
                DIRECT_API,
                "pub fn direct_api_fixed_host(harness: &str) -> Option<&'static str> {\n    match harness {\n        \"google-generate-content\" => Some(\"generativelanguage.googleapis.com\"),\n        _ => None,\n    }\n}\n",
            ),
        ],
    );
    assert_clean(
        "flags-danger-allowed-only-in-journey-fake-cli",
        "agy-forbidden-flags",
        ARGV_SH,
        "forbidden-flags",
        &[(
            "server-rs/crates/af-journey-runner/src/fake_cli.rs",
            "pub fn accepts(f: &str) -> bool { matches!(f, \"--dangerously-skip-permissions\") }\n",
        )],
    );
    assert_clean(
        "flags-cfg-all-test-unix-excluded",
        "agy-forbidden-flags",
        ARGV_SH,
        "forbidden-flags",
        &[(
            AGY,
            "#[cfg(all(test, unix))]\nfn t() -> &'static str { \"--worker\" }\n",
        )],
    );
}

#[test]
fn unknown_mode_and_unparseable_rust_fail_closed() {
    let root = repo_root();
    let dir = temp_tree("unknown-mode");
    write_file(
        &dir,
        "server-rs/crates/af-desk-server/src/safe.rs",
        "pub fn ok() -> usize { 1 }\n",
    );

    for (rule_id, script, bad_mode) in [
        ("agy-argv-allowlist", ARGV_SH, "bogus"),
        ("agy-argv-allowlist", ARGV_SH, "fs"),
        ("agy-no-credential-io", CRED_SH, "bogus"),
        ("agy-no-credential-io", CRED_SH, "launch-site"),
    ] {
        let cmd = vec![
            script.to_string(),
            "--mode".to_string(),
            bad_mode.to_string(),
        ];
        let res = run_check_adapter(&AdapterInvocation {
            repo_root: &root,
            target_dir: &dir,
            rule_id,
            command: &cmd,
            timeout_sec: 30,
        });
        assert!(
            res.is_err(),
            "{script} --mode {bad_mode} must fail closed (got {res:?})"
        );
        let out = Command::new(root.join(script))
            .args(["--mode", bad_mode])
            .arg(&dir)
            .output()
            .expect("wrapper");
        assert_eq!(
            out.status.code(),
            Some(2),
            "{script} --mode {bad_mode} must exit 2"
        );
    }

    let bin = env!("CARGO_BIN_EXE_af-arch-lint");
    for args in [
        &["agy-check", "--mode", "bogus"][..],
        &["agy-check", "--group", "argv", "--mode", "fs"][..],
        &[
            "agy-check",
            "--group",
            "credential",
            "--mode",
            "launch-site",
        ][..],
        &["agy-check"][..],
    ] {
        let out = Command::new(bin)
            .args(args)
            .arg(&dir)
            .output()
            .expect("agy-check");
        assert_eq!(
            out.status.code(),
            Some(2),
            "af-arch-lint {args:?} must exit 2"
        );
    }

    let bad_dir = temp_tree("syntax-err");
    write_file(
        &bad_dir,
        "server-rs/crates/af-desk-server/src/broken.rs",
        "pub fn broken( {\n",
    );
    let out = Command::new(bin)
        .args(["agy-check", "--mode", "launch-site"])
        .arg(&bad_dir)
        .output()
        .expect("agy-check syntax err");
    assert_eq!(
        out.status.code(),
        Some(2),
        "unparseable Rust file must fail closed with exit 2"
    );
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&bad_dir);
}

#[test]
fn wrapper_defaults_rule_id_to_mode_when_env_unset() {
    let root = repo_root();
    let dir = temp_tree("wrapper-default-rule");
    write_file(
        &dir,
        AGY,
        "pub fn f(b: &std::path::Path) -> &'static str {\n    let _ = std::process::Command::new(b).arg(\"debug\").output();\n    \"--worker\"\n}\n",
    );
    write_file(&dir, CARGO, "[dependencies]\noo7 = \"0.4\"\n");
    let bin = env!("CARGO_BIN_EXE_af-arch-lint");
    for (script, mode, expected_rule) in [
        (ARGV_SH, "forbidden-flags", "agy-forbidden-flags"),
        (ARGV_SH, "subcommand", "agy-subcommand-allowlist"),
        (CRED_SH, "keychain", "agy-no-keychain"),
    ] {
        let out = Command::new(root.join(script))
            .env_remove("AF_ARCH_RULE_ID")
            .env("AF_ARCH_LINT_BIN", bin)
            .args(["--mode", mode])
            .arg(&dir)
            .output()
            .expect("run wrapper");
        assert!(
            out.status.success(),
            "{script} --mode {mode} failed: {out:?}"
        );
        let payload: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json stdout");
        let violations = payload["violations"].as_array().expect("violations array");
        assert!(
            !violations.is_empty()
                && violations
                    .iter()
                    .all(|v| v["ruleId"].as_str() == Some(expected_rule)),
            "expected ruleId={expected_rule} for {script} --mode {mode}, got {payload}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}
