use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::project_config::{
    ALLOWED_PROVIDERS, MAX_PROJECT_CONFIG_BYTES, diagnose_project_config,
    project_config_schema_summary,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-684-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

#[test]
fn valid_codeden_project_config_parses_all_fields() {
    let root = temp_dir("valid");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{
            "setup": ["pnpm install"],
            "devServer": { "command": "pnpm dev", "port": 5173, "cwd": "app" },
            "defaultProvider": "codex",
            "checks": ["pnpm typecheck", { "command": "pnpm test", "timeoutSec": 900 }]
        }"#,
    )
    .expect("write project.json");

    let diag = diagnose_project_config(&root);
    assert!(diag.exists);
    assert_eq!(diag.path, ".codeden/project.json");
    assert!(diag.valid);
    assert!(diag.errors.is_empty());
    assert!(diag.warnings.is_empty());
    let cfg = diag.config.expect("config should be present");
    assert_eq!(cfg.setup, vec!["pnpm install"]);
    assert_eq!(cfg.default_provider.as_deref(), Some("codex"));
    assert_eq!(cfg.checks.len(), 2);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn missing_project_config_reports_exists_false_and_valid_true() {
    let root = temp_dir("missing");
    let diag = diagnose_project_config(&root);
    assert!(!diag.exists);
    assert_eq!(diag.path, ".codeden/project.json");
    assert!(diag.valid);
    assert!(diag.errors.is_empty());
    assert!(diag.warnings.is_empty());
    assert!(diag.config.is_none());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn agentflow_project_json_is_used_only_as_fallback_when_codeden_missing() {
    let root = temp_dir("fallback");
    let af_dir = root.join(".agentflow");
    fs::create_dir_all(&af_dir).expect("mkdir .agentflow");
    fs::write(
        af_dir.join("project.json"),
        r#"{ "setup": ["cargo fetch"], "checks": ["cargo test"] }"#,
    )
    .expect("write fallback project.json");

    let diag = diagnose_project_config(&root);
    assert!(diag.exists);
    assert_eq!(diag.path, ".agentflow/project.json");
    assert!(diag.valid);
    assert!(diag.errors.is_empty());
    let cfg = diag.config.expect("fallback config");
    assert_eq!(cfg.setup, vec!["cargo fetch"]);

    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(codeden_dir.join("project.json"), "{ invalid json")
        .expect("write primary project.json");

    let primary_diag = diagnose_project_config(&root);
    assert!(primary_diag.exists);
    assert_eq!(primary_diag.path, ".codeden/project.json");
    assert!(!primary_diag.valid);
    assert_eq!(primary_diag.errors[0].code, "json_syntax_error");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn unknown_top_level_key_warns_with_typo_suggestion() {
    let root = temp_dir("typo");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{
            "check": ["pnpm test"],
            "provider": "claude",
            "setpu": ["pnpm i"],
            "devServer": { "cmd": "pnpm dev", "command": "pnpm dev" }
        }"#,
    )
    .expect("write project.json");

    let diag = diagnose_project_config(&root);
    assert!(diag.exists);
    assert!(diag.valid);
    assert!(diag.errors.is_empty());

    let check_warn = diag
        .warnings
        .iter()
        .find(|w| w.path == "check")
        .expect("check warning");
    assert_eq!(check_warn.suggestion.as_deref(), Some("checks"));
    assert!(check_warn.message.contains("did you mean 'checks'?"));

    let provider_warn = diag
        .warnings
        .iter()
        .find(|w| w.path == "provider")
        .expect("provider warning");
    assert_eq!(provider_warn.suggestion.as_deref(), Some("defaultProvider"));
    assert!(
        provider_warn
            .message
            .contains("did you mean 'defaultProvider'?")
    );

    let setup_warn = diag
        .warnings
        .iter()
        .find(|w| w.path == "setpu")
        .expect("setpu warning");
    assert_eq!(setup_warn.suggestion.as_deref(), Some("setup"));

    let dev_cmd_warn = diag
        .warnings
        .iter()
        .find(|w| w.path == "devServer.cmd")
        .expect("devServer.cmd warning");
    assert_eq!(dev_cmd_warn.suggestion.as_deref(), Some("command"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invalid_json_syntax_reports_line_and_column() {
    let root = temp_dir("bad-json");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        "{\n  \"setup\": [\"pnpm i\",\n}",
    )
    .expect("write invalid json");

    let diag = diagnose_project_config(&root);
    assert!(diag.exists);
    assert!(!diag.valid);
    assert!(diag.config.is_none());
    assert_eq!(diag.errors.len(), 1);
    let err = &diag.errors[0];
    assert_eq!(err.code, "json_syntax_error");
    assert!(err.line.is_some());
    assert!(err.column.is_some());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invalid_field_types_and_provider_enum_fail_validation() {
    let root = temp_dir("bad-types");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{
            "checks": "pnpm test",
            "defaultProvider": "unknown-provider",
            "devServer": { "command": "", "port": 70000 }
        }"#,
    )
    .expect("write invalid fields");

    let diag = diagnose_project_config(&root);
    assert!(diag.exists);
    assert!(!diag.valid);
    assert!(diag.config.is_none());
    assert!(diag.errors.iter().any(|e| e.path == "checks"));
    let prov_err = diag
        .errors
        .iter()
        .find(|e| e.path == "defaultProvider")
        .expect("defaultProvider error");
    assert_eq!(prov_err.code, "invalid_enum");
    for allowed in ALLOWED_PROVIDERS {
        assert!(prov_err.message.contains(allowed));
    }
    assert!(diag.errors.iter().any(|e| e.path == "devServer.command"));
    assert!(diag.errors.iter().any(|e| e.path == "devServer.port"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn non_object_root_and_oversized_file_are_rejected() {
    let root = temp_dir("root-and-size");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(codeden_dir.join("project.json"), "[\"pnpm test\"]").expect("write array root");

    let diag = diagnose_project_config(&root);
    assert!(!diag.valid);
    assert_eq!(diag.errors[0].code, "invalid_type");
    assert_eq!(diag.errors[0].path, "$");

    let oversized = " ".repeat(MAX_PROJECT_CONFIG_BYTES + 16);
    fs::write(codeden_dir.join("project.json"), oversized).expect("write oversized");
    let size_diag = diagnose_project_config(&root);
    assert!(!size_diag.valid);
    assert_eq!(size_diag.errors[0].code, "file_too_large");

    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[test]
fn symlinks_for_config_dir_or_file_are_rejected() {
    use std::os::unix::fs::symlink;

    let root = temp_dir("symlink");
    let outside = root.join("outside.json");
    fs::write(&outside, r#"{ "checks": ["pnpm test"] }"#).expect("write outside");

    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    symlink(&outside, codeden_dir.join("project.json")).expect("symlink project.json");

    let file_diag = diagnose_project_config(&root);
    assert!(!file_diag.valid);
    assert_eq!(file_diag.errors[0].code, "symlink_rejected");
    assert!(file_diag.config.is_none());

    let root_dir_sym = temp_dir("symlink-dir");
    let real_dir = root_dir_sym.join("real");
    fs::create_dir_all(&real_dir).expect("mkdir real");
    fs::write(real_dir.join("project.json"), "{}").expect("write real");
    symlink(&real_dir, root_dir_sym.join(".codeden")).expect("symlink .codeden");

    let dir_diag = diagnose_project_config(&root_dir_sym);
    assert!(!dir_diag.valid);
    assert_eq!(dir_diag.errors[0].code, "symlink_rejected");

    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&root_dir_sym);
}

#[test]
fn schema_summary_documents_fields_and_example() {
    let summary = project_config_schema_summary();
    assert_eq!(summary["file"], ".codeden/project.json");
    assert!(summary["fields"]["setup"].is_object());
    assert!(summary["fields"]["devServer"].is_object());
    assert!(summary["fields"]["defaultProvider"]["allowedValues"].is_array());
    assert!(summary["fields"]["checks"].is_object());
    assert!(summary["example"].is_object());
}

#[test]
fn whitespace_only_fields_and_unsafe_dev_server_cwd_are_rejected() {
    let root = temp_dir("whitespace-cwd");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{
            "setup": ["   "],
            "devServer": {
                "command": "   ",
                "cwd": "/etc/passwd"
            }
        }"#,
    )
    .expect("write invalid config");

    let diag = diagnose_project_config(&root);
    assert!(!diag.valid);
    assert!(diag.errors.iter().any(|e| e.path == "setup[0]"));
    assert!(diag.errors.iter().any(|e| e.path == "devServer.command"));
    assert!(diag.errors.iter().any(|e| e.path == "devServer.cwd"));

    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "devServer": { "command": "pnpm dev", "cwd": "../escape" } }"#,
    )
    .expect("write traversal cwd");
    let esc = diagnose_project_config(&root);
    assert!(!esc.valid);
    assert!(esc.errors.iter().any(|e| e.path == "devServer.cwd"));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn setup_files_accepts_relative_paths_and_warns_without_blocking_checks() {
    let root = temp_dir("setup-files");
    let codeden_dir = root.join(".codeden");
    fs::create_dir_all(&codeden_dir).expect("mkdir .codeden");
    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "setupFiles": [".tool-versions", "config/tsconfig.local.json"], "checks": ["cargo test"] }"#,
    )
    .expect("write valid setupFiles");

    let valid = diagnose_project_config(&root);
    assert!(valid.valid, "{:?}", valid.errors);
    assert!(valid.warnings.is_empty(), "{:?}", valid.warnings);
    let cfg = valid.config.expect("config");
    assert_eq!(
        cfg.setup_files,
        vec![".tool-versions", "config/tsconfig.local.json"]
    );
    assert_eq!(cfg.checks.len(), 1);

    fs::write(
        codeden_dir.join("project.json"),
        r#"{ "setupFiles": ["../secret", "/etc/hosts", "a\\b", "   ", "ſecrets.json", 42], "checks": ["cargo test"] }"#,
    )
    .expect("write invalid setupFiles");
    let invalid = diagnose_project_config(&root);
    assert!(invalid.valid, "{:?}", invalid.errors);
    assert!(invalid.errors.is_empty());
    assert_eq!(invalid.warnings.len(), 6, "{:?}", invalid.warnings);
    assert_eq!(invalid.warnings[0].path, "setupFiles[0]");
    assert_eq!(invalid.warnings[1].path, "setupFiles[1]");
    assert_eq!(invalid.warnings[2].path, "setupFiles[2]");
    assert_eq!(invalid.warnings[3].path, "setupFiles[3]");
    assert_eq!(invalid.warnings[4].path, "setupFiles[4]");
    assert_eq!(invalid.warnings[5].path, "setupFiles[5]");
    let degraded_cfg = invalid.config.expect("checks must remain valid");
    assert!(degraded_cfg.setup_files.is_empty());
    assert_eq!(degraded_cfg.checks.len(), 1);

    let too_many: Vec<String> = (0..=crate::project_config::MAX_PROJECT_SETUP_FILES)
        .map(|i| format!("file-{i}.txt"))
        .collect();
    fs::write(
        codeden_dir.join("project.json"),
        serde_json::json!({ "setupFiles": too_many, "checks": ["cargo test"] }).to_string(),
    )
    .expect("write too many setupFiles");
    let overflow = diagnose_project_config(&root);
    assert!(overflow.valid, "{:?}", overflow.errors);
    assert!(
        overflow
            .warnings
            .iter()
            .any(|w| w.path == "setupFiles" && w.code == "too_many_items")
    );
    assert_eq!(overflow.config.expect("cfg").checks.len(), 1);

    assert!(project_config_schema_summary()["fields"]["setupFiles"].is_object());
    let _ = fs::remove_dir_all(&root);
}
