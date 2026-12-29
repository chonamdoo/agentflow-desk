#![forbid(unsafe_code)]

#[path = "common/fake_provider.rs"]
pub mod fake_provider;
#[path = "support/pinned_queued_cap.rs"]
mod pinned_queued_cap;
#[path = "common/sandbox_env.rs"]
pub mod sandbox_env;

use std::env;
use std::ffi::OsStr;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_desk_server::features::af_cli::attach::AfAttachConfig;
use af_desk_server::features::af_cli::attach_inbox::{af_action_choice_key, af_action_key};
use af_desk_server::features::af_cli::cli::{
    build_screen_af_op_argv, default_xdg_af_state_root_if_locked_from,
    resolve_af_executable_with_env,
};
use af_desk_server::features::af_cli::compositions::CUSTOM_WORKFLOW_CAPABILITY;
use af_desk_server::features::af_cli::review::{
    AFDESK_AGY_REVIEW_CAPABILITY, AFDESK_REVIEW_CAPABILITY,
};
use af_desk_server::git_env::command_std_without_git_env;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use sandbox_env::SandboxHarness;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

const BASELINE: [&str; 4] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"];
const PINNED_CAPABILITIES: [&str; 5] = ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4", "afdesk/5"];
const PINNED_VERSION: &str = "2.0.0-alpha.2";
const PINNED_MACOS_ARM64_SHA256: &str =
    "acb0c4f586e9a615ca030090017f3e39fdb041fa8f36c77109f6195984642a7f";
const FAKE_PROVIDER_NAMES: [&str; 5] = ["claude", "codex", "agy", "omp", "pi"];
static COPY_SEQ: AtomicU64 = AtomicU64::new(1);

async fn start_without_background_af(label: &str) -> SandboxHarness {
    let attach = AfAttachConfig {
        poll_interval: Duration::from_secs(300),
        ..AfAttachConfig::default()
    };
    SandboxHarness::start_with_attach(label, attach).await
}

fn sha256_hex(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

fn reject_symlink_dir(path: &Path, label: &str) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|err| format!("{label} missing at {}: {err}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{label} must not be a symlink: {}", path.display()));
    }
    if !meta.is_dir() {
        return Err(format!("{label} is not a directory: {}", path.display()));
    }
    Ok(())
}

fn reject_symlink_file(path: &Path, label: &str) -> Result<(), String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|err| format!("{label} missing at {}: {err}", path.display()))?;
    if meta.file_type().is_symlink() {
        return Err(format!("{label} must not be a symlink: {}", path.display()));
    }
    if !meta.is_file() {
        return Err(format!("{label} is not a regular file: {}", path.display()));
    }
    Ok(())
}

fn reject_symlink_components_under(root: &Path, target: &Path) -> Result<(), String> {
    let Ok(rel) = target.strip_prefix(root) else {
        return Ok(());
    };
    let mut cur = root.to_path_buf();
    for component in rel.components() {
        cur.push(component);
        let meta = fs::symlink_metadata(&cur)
            .map_err(|err| format!("locked path component missing at {}: {err}", cur.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "locked path component must not be a symlink: {}",
                cur.display()
            ));
        }
    }
    Ok(())
}

fn read_verified_lock(state: &Path) -> Result<(PathBuf, String, String), String> {
    let lock_path = state.join("tools.lock.json");
    reject_symlink_file(&lock_path, "tools.lock.json")?;
    let locked_path = resolve_af_executable_with_env(state, None, None, None)
        .map_err(|err| format!("{}: {}", err.code, err.message))?;
    reject_symlink_components_under(state, &locked_path)?;
    let raw = fs::read(&lock_path)
        .map_err(|err| format!("failed to read {}: {err}", lock_path.display()))?;
    let lock: Value = serde_json::from_slice(&raw)
        .map_err(|err| format!("invalid JSON in {}: {err}", lock_path.display()))?;
    let expected_sha = lock["af"]["sha256"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing af.sha256 in {}", lock_path.display()))?
        .to_owned();
    let version = lock["af"]["version"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("missing af.version in {}", lock_path.display()))?
        .to_owned();
    Ok((locked_path, expected_sha, version))
}

fn verify_executable_via_temp_lock(dir: &Path, target: &Path, label: &str) -> Result<(), String> {
    let probe_state = dir.join(label);
    fs::create_dir_all(&probe_state)
        .map_err(|err| format!("failed to create {}: {err}", probe_state.display()))?;
    let lock = json!({
        "schema": 1,
        "af": {
            "path": target
        }
    });
    fs::write(
        probe_state.join("tools.lock.json"),
        serde_json::to_vec(&lock).expect("serialize temp tools.lock.json"),
    )
    .map_err(|err| format!("failed to write temp tools.lock.json: {err}"))?;
    let resolved = resolve_af_executable_with_env(&probe_state, None, None, None)
        .map_err(|err| format!("{}: {}", err.code, err.message))?;
    if resolved != target {
        return Err(format!(
            "isolated tools.lock.json resolved {} instead of {}",
            resolved.display(),
            target.display()
        ));
    }
    Ok(())
}

fn atomic_write_executable(dir: &Path, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|err| format!("failed to create {}: {err}", dir.display()))?;
    let dest = dir.join(name);
    let seq = COPY_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{name}.tmp-{}-{seq}", std::process::id()));
    fs::write(&tmp, bytes).map_err(|err| format!("failed to write {}: {err}", tmp.display()))?;
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))
        .map_err(|err| format!("failed to chmod {}: {err}", tmp.display()))?;
    fs::rename(&tmp, &dest).map_err(|err| format!("failed to rename {}: {err}", dest.display()))?;
    Ok(dest)
}

fn stage_isolated_pinned_copy(
    dir: &Path,
    src: &Path,
    expected_sha: &str,
) -> Result<(PathBuf, String), String> {
    verify_executable_via_temp_lock(dir, src, "pinned-src-state")?;
    let bytes = fs::read(src).map_err(|err| format!("failed to read {}: {err}", src.display()))?;
    let digest = sha256_hex(&bytes);
    if digest != expected_sha {
        return Err(format!(
            "pinned macOS arm64 af digest mismatch at {}: expected {expected_sha}, got {digest}",
            src.display()
        ));
    }
    let copy = atomic_write_executable(dir, "af", &bytes)?;
    let pinned_state = dir.join("pinned-af-state");
    fs::create_dir_all(&pinned_state)
        .map_err(|err| format!("failed to create {}: {err}", pinned_state.display()))?;
    let temp_lock = json!({
        "schema": 1,
        "af": {
            "path": copy,
            "sha256": digest,
            "version": PINNED_VERSION
        }
    });
    fs::write(
        pinned_state.join("tools.lock.json"),
        serde_json::to_vec(&temp_lock).expect("serialize temp tools.lock.json"),
    )
    .map_err(|err| format!("failed to write temp tools.lock.json: {err}"))?;
    let resolved = resolve_af_executable_with_env(&pinned_state, None, None, None)
        .map_err(|err| format!("{}: {}", err.code, err.message))?;
    if resolved != copy {
        return Err(format!(
            "isolated tools.lock.json resolved {} instead of {}",
            resolved.display(),
            copy.display()
        ));
    }
    Ok((copy, digest))
}

fn resolve_verified_af_in_state(
    dir: &Path,
    explicit_state_root: Option<&Path>,
    xdg_state_home: Option<&str>,
    user_home: Option<&str>,
) -> Result<(PathBuf, String, String), String> {
    if let Some(state) = explicit_state_root {
        if !state.is_absolute() {
            return Err(format!(
                "AGENT_FLOW_STATE_ROOT must be absolute: {}",
                state.display()
            ));
        }
        let (locked_path, lock_sha, version) = read_verified_lock(state)?;
        let bytes = fs::read(&locked_path)
            .map_err(|err| format!("failed to read {}: {err}", locked_path.display()))?;
        let digest = sha256_hex(&bytes);
        if lock_sha != digest {
            return Err(format!(
                "tools.lock.json af digest mismatch: lock={lock_sha}, actual={digest}"
            ));
        }
        if digest != PINNED_MACOS_ARM64_SHA256 {
            return Err(format!(
                "pinned macOS arm64 af digest mismatch: expected {PINNED_MACOS_ARM64_SHA256}, got {digest}"
            ));
        }
        if version != PINNED_VERSION {
            return Err(format!(
                "unexpected locked af.version: expected {PINNED_VERSION}, got {version}"
            ));
        }
        let (copy, verified_digest) =
            stage_isolated_pinned_copy(dir, &locked_path, PINNED_MACOS_ARM64_SHA256)?;
        return Ok((copy, verified_digest, version));
    }

    let state = default_xdg_af_state_root_if_locked_from(xdg_state_home, user_home)
        .map(PathBuf::from)
        .ok_or_else(|| {
            "pinned af requires tools.lock.json in the agent-flow state root".to_owned()
        })?;
    let (locked_path, lock_sha, version) = read_verified_lock(&state)?;
    let locked_bytes = fs::read(&locked_path)
        .map_err(|err| format!("failed to read {}: {err}", locked_path.display()))?;
    let locked_digest = sha256_hex(&locked_bytes);
    if lock_sha != locked_digest {
        return Err(format!(
            "tools.lock.json af digest mismatch: lock={lock_sha}, actual={locked_digest}"
        ));
    }
    if version != PINNED_VERSION {
        return Err(format!(
            "unexpected locked af.version: expected {PINNED_VERSION}, got {version}"
        ));
    }
    if locked_digest == PINNED_MACOS_ARM64_SHA256 {
        let (copy, verified_digest) =
            stage_isolated_pinned_copy(dir, &locked_path, PINNED_MACOS_ARM64_SHA256)?;
        return Ok((copy, verified_digest, version));
    }

    let install_dir = state.join("install");
    reject_symlink_dir(&install_dir, "pinned af install directory")?;
    let pinned_dir = install_dir.join(format!(
        "{PINNED_VERSION}-{}",
        &PINNED_MACOS_ARM64_SHA256[..8]
    ));
    reject_symlink_dir(&pinned_dir, "pinned af version directory")?;
    let pinned_bin = pinned_dir.join("af");
    reject_symlink_file(&pinned_bin, "pinned af binary")?;
    let (copy, verified_digest) =
        stage_isolated_pinned_copy(dir, &pinned_bin, PINNED_MACOS_ARM64_SHA256)?;
    Ok((copy, verified_digest, PINNED_VERSION.to_owned()))
}

fn verified_af(dir: &Path) -> (PathBuf, String, String) {
    let explicit = env::var_os("AGENT_FLOW_STATE_ROOT").map(PathBuf::from);
    let xdg = env::var("XDG_STATE_HOME").ok();
    let home = env::var("HOME").ok();
    resolve_verified_af_in_state(dir, explicit.as_deref(), xdg.as_deref(), home.as_deref())
        .unwrap_or_else(|err| panic!("{err}"))
}

fn sh_single_quote(raw: &str) -> String {
    format!("'{}'", raw.replace('\'', "'\\''"))
}

fn isolated_af_launcher(
    h: &SandboxHarness,
    real_af: &Path,
    state_root: &Path,
) -> (PathBuf, PathBuf) {
    let fake_bin = h.root.join("fake-provider-bin");
    fs::create_dir_all(&fake_bin).expect("create fake provider bin dir");
    let fake_log = h.root.join("fake-provider-calls.log");
    fs::write(&fake_log, "").expect("init fake provider log");
    let quoted_log = sh_single_quote(&fake_log.display().to_string());
    for name in FAKE_PROVIDER_NAMES {
        let script = format!(
            "#!/bin/sh\nprintf '%s %s\\n' {name} \"$*\" >> {quoted_log}\nif [ \"${{1:-}}\" = \"--version\" ]; then\n  printf '%s 0.0.0-fake\\n' {name}\n  exit 0\nfi\nprintf 'blocked real provider cli: %s %s\\n' {name} \"$*\" >&2\nexit 97\n"
        );
        let path = fake_bin.join(name);
        fs::write(&path, script).expect("write fake provider script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
            .expect("chmod fake provider script");
    }
    let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());
    let launcher_script = format!(
        "#!/bin/sh\nset -eu\nif [ -n \"${{AF_HUMAN_SURFACE+x}}\" ]; then\n  exec env -i HOME={} TMPDIR={} PATH={} AGENT_FLOW_STATE_ROOT={} GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file GIT_TERMINAL_PROMPT=0 AF_HUMAN_SURFACE=\"$AF_HUMAN_SURFACE\" {} \"$@\"\nelse\n  exec env -i HOME={} TMPDIR={} PATH={} AGENT_FLOW_STATE_ROOT={} GIT_CONFIG_NOSYSTEM=1 GIT_ALLOW_PROTOCOL=file GIT_TERMINAL_PROMPT=0 {} \"$@\"\nfi\n",
        sh_single_quote(&h.home_dir.display().to_string()),
        sh_single_quote(&h.root.display().to_string()),
        sh_single_quote(&path_env),
        sh_single_quote(&state_root.display().to_string()),
        sh_single_quote(&real_af.display().to_string()),
        sh_single_quote(&h.home_dir.display().to_string()),
        sh_single_quote(&h.root.display().to_string()),
        sh_single_quote(&path_env),
        sh_single_quote(&state_root.display().to_string()),
        sh_single_quote(&real_af.display().to_string()),
    );
    let launcher = h.root.join("af-isolated-launcher.sh");
    fs::write(&launcher, launcher_script).expect("write isolated af launcher");
    fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755))
        .expect("chmod isolated af launcher");
    (launcher, fake_log)
}

fn run(h: &SandboxHarness, program: impl AsRef<OsStr>, args: &[&str], code: i32) -> String {
    let output = command_std_without_git_env(program)
        .env_clear()
        .env("HOME", &h.home_dir)
        .env("TMPDIR", &h.root)
        .env("PATH", "/usr/bin:/bin")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_ALLOW_PROTOCOL", "file")
        .env("GIT_TERMINAL_PROMPT", "0")
        .current_dir(&h.repo_dir)
        .stdin(Stdio::null())
        .args(args)
        .output()
        .expect("run isolated command");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert_eq!(
        output.status.code(),
        Some(code),
        "{args:?}: {stdout}{stderr}"
    );
    if code == 0 {
        stdout
    } else {
        format!("{stderr}{stdout}")
    }
}

fn require_usage(help: &str, command: &str, flags: &[&str]) -> Result<(), String> {
    let usage = help
        .lines()
        .skip_while(|line| !line.starts_with("usage: af "))
        .take_while(|line| {
            !line.trim().is_empty() && (line.starts_with("usage: ") || line.starts_with(' '))
        })
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    let segments = usage
        .trim_start_matches("usage: ")
        .split(" | af ")
        .enumerate()
        .filter_map(|(index, segment)| {
            let invocation = if index == 0 {
                segment.strip_prefix("af ")?
            } else {
                segment
            };
            invocation.strip_prefix(command)?.strip_prefix(' ')
        })
        .collect::<Vec<_>>();
    if segments.is_empty() {
        return Err(format!("missing subcommand: af {command}"));
    }
    for flag in flags {
        if !segments.iter().any(|s| {
            s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
                .any(|word| word == *flag)
        }) {
            return Err(format!("af {command} missing flag {flag}"));
        }
    }
    Ok(())
}

fn require_kit(kit: &Value, digest: &str, version: &str) -> Result<(), String> {
    for (field, expected) in [
        ("/binary/sha256", json!(digest)),
        ("/kit/version", json!(version)),
        ("/kit/capabilities", json!(PINNED_CAPABILITIES)),
    ] {
        if kit.pointer(field) != Some(&expected) {
            return Err(format!(
                "kit.json {field}: expected {expected}, got {:?}",
                kit.pointer(field)
            ));
        }
    }
    Ok(())
}

async fn assert_desk_claims(
    h: &SandboxHarness,
    repo: &Path,
    caps: &[&str],
    missing_expected: &[&str],
) {
    let (status, project) = h
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({"path":repo,"name":"Contract"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{project}");
    let id = project["project"]["id"].as_str().unwrap();
    let (status, composition) = h
        .request(
            Method::GET,
            &format!("/api/af/compositions?project={id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{composition}");
    assert_eq!(composition["kit"]["capabilities"], json!(caps));
    assert_eq!(
        composition["kit"]["supportsCustomWorkflows"],
        caps.contains(&CUSTOM_WORKFLOW_CAPABILITY)
    );
    let (status, review) = h
        .request(
            Method::GET,
            &format!("/api/af/review/status?projectId={id}"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert_eq!(review["kitCapabilities"], json!(caps));
    assert_eq!(review["supportsReviewConfig"], false);
    assert_eq!(review["degradedReason"], "kit_too_old");
    assert_eq!(review["maxParallelCap"], 2);
    assert!(
        review["units"]
            .as_array()
            .unwrap()
            .iter()
            .all(|unit| unit["provider"] != "agy")
    );
    let requirements = [
        CUSTOM_WORKFLOW_CAPABILITY,
        AFDESK_REVIEW_CAPABILITY,
        AFDESK_AGY_REVIEW_CAPABILITY,
    ];
    assert_eq!(requirements, ["afdesk/5", "afdesk/6", "afdesk/8"]);
    let missing: Vec<_> = requirements
        .into_iter()
        .filter(|c| !caps.contains(c))
        .collect();
    assert_eq!(missing, missing_expected);
    println!("kit={caps:?}, missing={missing:?}, Desk API gates matched");
}

#[tokio::test]
async fn installed_kit_matches_desk() {
    let h = SandboxHarness::start("pinned-kit").await;
    let (af, digest, version) = verified_af(&h.root);
    run(&h, "git", &["init", "-q"], 0);
    let actual_version = run(&h, &af, &["--version"], 0);
    assert_eq!(actual_version.trim(), format!("af {version}"));
    run(&h, &af, &["install"], 0);
    let relative = ".git/agent-flow/kit/kit.json";
    let kit: Value = serde_json::from_slice(&fs::read(h.repo_dir.join(relative)).unwrap()).unwrap();
    require_kit(&kit, &digest, &version).unwrap();
    println!("af {version}, sha256={digest}");
    assert_desk_claims(
        &h,
        &h.repo_dir,
        &PINNED_CAPABILITIES,
        &["afdesk/6", "afdesk/8"],
    )
    .await;
    let (status, snapshot) = h.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot["capabilities"]["schema"], 1);
    for id in [
        "af.stage_models",
        "af.parallel_review",
        "af.effort_max",
        "af.unverified_start_models",
    ] {
        assert_eq!(
            snapshot["capabilities"]["items"][id],
            json!({"state":"unavailable","reason":"disabled"}),
            "{id}"
        );
    }
    let old_repo = h.root.join("downgrade-fixture");
    run(&h, "git", &["init", "-q", old_repo.to_str().unwrap()], 0);
    let old_path = old_repo.join(relative);
    fs::create_dir_all(old_path.parent().unwrap()).unwrap();
    let mut old_kit = kit;
    old_kit["kit"]["capabilities"] = json!(BASELINE);
    let error = require_kit(&old_kit, &digest, &version).unwrap_err();
    assert!(error.starts_with("kit.json /kit/capabilities"));
    println!("removed afdesk/5: {error}");
    fs::write(old_path, serde_json::to_vec(&old_kit).unwrap()).unwrap();
    assert_desk_claims(
        &h,
        &old_repo,
        &BASELINE,
        &["afdesk/5", "afdesk/6", "afdesk/8"],
    )
    .await;
    h.shutdown().await;
}

#[tokio::test]
async fn pinned_cli_advertises_desk_commands_and_flags() {
    let h = SandboxHarness::start("pinned-help").await;
    let (af, _, _) = verified_af(&h.root);
    run(&h, "git", &["init", "-q"], 0);
    let help = run(&h, &af, &["--help"], 0);
    for (command, flags) in [
        ("status", &["--board", "--run", "--summary"][..]),
        (
            "scope exec",
            &["--run", "--role", "--task", "--attempt", "--status-file"],
        ),
        ("composition list", &["--routing", "--brief"]),
        ("start", &["--composition", "--managed"]),
        ("abort", &["--run"]),
        ("pause", &["--run"]),
        ("resume", &["--run"]),
        ("merge", &["--run", "--expect"]),
        ("retro", &["--run", "--json"]),
        ("install", &[]),
    ] {
        require_usage(&help, command, flags).unwrap();
    }
    run(&h, &af, &["install"], 0);
    let run_id = "019a1b2c-3d4e-7f80-9123-456789abcdef";
    let target = json!({"project": ".", "run": run_id});
    for (op, body, code, expected) in [
        ("project-add", json!({"path":"."}), 0, r#""added":true"#),
        ("board", json!({}), 0, r#""cards":[]"#),
        ("reconcile", json!({}), 0, r#""converged":true"#),
        (
            "hold-global",
            json!({"mode":"clear"}),
            2,
            "needs_human: global hold",
        ),
        ("hold", json!({"mode":"clear"}), 2, "needs_human: hold"),
        (
            "claim",
            json!({"project":".","card":"test"}),
            0,
            r#""verb":"host.claim""#,
        ),
        (
            "abort",
            json!({"project":".","requestId":run_id}),
            2,
            "request_not_found:",
        ),
        (
            "abort",
            json!({"project":".","card":"test"}),
            2,
            "origin_not_found:",
        ),
        ("abort-run", target.clone(), 2, "no such run:"),
        ("close", target.clone(), 4, r#""why":"run_not_found""#),
        ("publish", target.clone(), 2, "no such run:"),
        ("pause", target.clone(), 2, "needs_human: pause"),
        ("resume", target.clone(), 2, "needs_human: resume"),
        (
            "merge",
            json!({"run":run_id,"expect":"0123456789abcdef0123456789abcdef01234567"}),
            2,
            "merge: active merge requires a human principal",
        ),
        ("retro", target.clone(), 2, "cannot open run"),
        ("project-remove", json!({"id":"."}), 0, r#""removed":true"#),
    ] {
        let (argv, _) = build_screen_af_op_argv(op, &body, &|_, _| None)
            .unwrap()
            .unwrap();
        let args: Vec<_> = argv.iter().map(String::as_str).collect();
        let result = run(&h, &af, &args, code);
        assert!(result.contains(expected), "{op} {args:?}: {result}");
    }
    for op in ["pm-start", "unhold", "approve", "decide"] {
        let (argv, _) = build_screen_af_op_argv(op, &target, &|_, _| None)
            .unwrap()
            .unwrap();
        assert_eq!(argv[0], op);
        let args: Vec<_> = argv.iter().map(String::as_str).collect();
        let refusal = run(&h, &af, &args, 2);
        assert_eq!(
            refusal.lines().next(),
            Some(format!("af: unknown or unsupported command: \"{}\"", args.join(" ")).as_str())
        );
    }
    assert!(
        build_screen_af_op_argv("act", &target, &|_, _| None)
            .unwrap()
            .is_none(),
        "synthetic af act must never be constructed"
    );
    assert_eq!(
        build_screen_af_op_argv("install", &json!({"project": "proj-c13"}), &|_, _| None)
            .unwrap()
            .unwrap(),
        (
            vec![
                "install".to_string(),
                "--project".to_string(),
                "proj-c13".to_string()
            ],
            true
        )
    );
    for (op, body, usage, expected) in [
        (
            "install",
            json!({"path":"."}),
            run(&h, &af, &["install", "--help"], 0),
            vec!["install", "--root", ".", "--remove-v1-registrations"],
        ),
        ("doctor", json!({}), help.clone(), vec!["doctor"]),
    ] {
        let (argv, _) = build_screen_af_op_argv(op, &body, &|_, _| None)
            .unwrap()
            .unwrap();
        assert_eq!(argv, expected);
        let flags: Vec<_> = argv
            .iter()
            .map(String::as_str)
            .filter(|a| a.starts_with("--"))
            .collect();
        require_usage(&usage, op, &flags).unwrap();
    }
    let start = run(&h, &af, &["start", "--help"], 2);
    let composition = json!({
        "composition": "core-stage1", "route": "route.json", "provider": "claude",
        "model": "claude-fable-5-2", "title": "Contract", "spec": "plan.md", "effort": "high",
        "profile": "default", "allowDirty": true, "reuseExistingWorktree": true, "noApproval": true
    });
    let flow = json!({"flow": "test@1", "reason": "Contract"});
    for (body, required) in [
        (
            composition,
            &[
                "--composition",
                "--route",
                "--model",
                "--managed",
                "--effort",
                "--title",
                "--provider",
                "--spec",
                "--profile",
                "--allow-dirty",
                "--reuse-existing-worktree",
                "--no-approval",
            ][..],
        ),
        (flow, &["--flow", "--reason"]),
    ] {
        let (argv, _) = build_screen_af_op_argv("start", &body, &|_, _| None)
            .unwrap()
            .unwrap();
        assert_eq!(argv.first().map(String::as_str), Some("start"));
        let mut probe: Vec<_> = argv.iter().map(String::as_str).collect();
        probe.extend(["--exec-arg", "contract", "--host"]);
        let flags: Vec<_> = probe
            .iter()
            .copied()
            .filter(|arg| arg.starts_with("--") && *arg != "--host")
            .collect();
        for flag in required.iter().chain(["--request-id", "--origin"].iter()) {
            assert!(flags.contains(flag), "Desk omitted {flag}: {argv:?}");
        }
        require_usage(&start, "start", &flags).unwrap();
        let refusal = run(&h, &af, &probe, 2);
        assert!(
            refusal.lines().next() == Some("af: invalid_args: --host needs a value")
                || refusal.lines().next() == Some("af: start: --host needs a value"),
            "{refusal}"
        );
    }
    assert_eq!(
        require_usage(&start.replace("--model", "--models"), "start", &["--model"]),
        Err("af start missing flag --model".into())
    );
    assert_eq!(
        require_usage(
            &help.replace("af scope exec ", "af scope execute "),
            "scope exec",
            &[]
        ),
        Err("missing subcommand: af scope exec".into())
    );
    h.shutdown().await;
}

async fn registered_project(label: &str) -> (SandboxHarness, String) {
    let h = start_without_background_af(label).await;
    let (af, _, _) = verified_af(&h.root);
    run(&h, "git", &["init", "-q"], 0);
    let registration: Value =
        serde_json::from_str(&run(&h, &af, &["project", "add", "."], 0)).unwrap();
    let id = registration["project"]["id"].as_str().unwrap();
    let snapshot = run(&h, &af, &["status", "--all", "--board"], 0);
    assert!(
        af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir)
            .apply_snapshot_json(&snapshot)
            .unwrap()
            .is_complete()
    );
    let state_root_dir = h.home_dir.join(".local/state/agent-flow");
    fs::create_dir_all(&state_root_dir).expect("create isolated state root");
    let (launcher, _) = isolated_af_launcher(&h, &af, &state_root_dir);
    fs::write(
        h.data_dir.join("tools.lock.json"),
        json!({"schema":1,"af":{"path":launcher,"stateRoot":state_root_dir}}).to_string(),
    )
    .unwrap();
    (h, id.to_owned())
}

#[tokio::test]
async fn desk_reconcile_limits_project_selectors_to_registered_repositories() {
    let (h, id) = registered_project("pinned-reconcile").await;
    let repo = h.repo_dir.canonicalize().unwrap();
    let subdir = repo.join("nested folder");
    fs::create_dir(&subdir).unwrap();
    let file = subdir.join("notes.txt");
    fs::write(&file, "notes").unwrap();
    let endpoint = "/api/af/reconcile";
    for body in [
        json!({"project":repo,"all":true}),
        json!({"project":subdir,"all":true}),
        json!({"project":file,"all":true}),
        json!({"project":id,"all":true}),
    ] {
        let calls_before = count_af_calls(&h.data_dir);
        let (status, response) = h.request(Method::POST, endpoint, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["code"], 0, "{response}");
        let result: Value = serde_json::from_str(response["stdout"].as_str().unwrap()).unwrap();
        assert_eq!(result["converged"], true, "{result}");
        af_call_after(
            &h.data_dir,
            calls_before,
            &json!(["reconcile", "--project", id, "--all"]),
        );
    }

    run(&h, "git", &["init", "-q", "other"], 0);
    let escape = repo.join("escape");
    std::os::unix::fs::symlink(&h.home_dir, &escape).unwrap();
    let before = count_af_calls(&h.data_dir);
    for path in [
        h.home_dir.clone(),
        repo.join("other"),
        repo.join("missing"),
        escape,
    ] {
        let (status, response) = h
            .request(
                Method::POST,
                endpoint,
                Some(json!({"project":path,"all":true})),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{path:?}: {response}");
        assert_eq!(response["error"]["code"], "project_not_found");
    }
    let (status, response) = h
        .request(
            Method::POST,
            endpoint,
            Some(json!({"project":id,"argv":["--project",repo,"--all"]})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{response}");
    assert_eq!(response["error"]["code"], "invalid_request");
    assert_eq!(count_af_calls(&h.data_dir), before);
    h.shutdown().await;
}

#[tokio::test]
async fn desk_reconcile_matches_aliases_once_and_rejects_duplicate_registered_roots() {
    let (h, id) = registered_project("pinned-reconcile-alias").await;
    let (af, _, _) = verified_af(&h.root);
    let mut board: Value =
        serde_json::from_str(&run(&h, &af, &["status", "--all", "--board"], 0)).unwrap();
    let repo = h.repo_dir.canonicalize().unwrap();
    let alias = h.root.join("repo-alias");
    std::os::unix::fs::symlink(&repo, &alias).unwrap();
    let mut other = board["projects"][0].clone();
    assert_eq!(other["id"], id);
    other["id"] = json!("second-project");
    board["projects"][0]["path"] = json!(alias);
    let projection = af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir);
    assert!(
        projection
            .apply_snapshot_json(&board.to_string())
            .unwrap()
            .is_complete()
    );
    let request = json!({"project":repo,"all":true});
    let (status, response) = h
        .request(Method::POST, "/api/af/reconcile", Some(request.clone()))
        .await;
    assert_eq!(status, StatusCode::OK, "{response}");
    assert_eq!(response["code"], 0, "{response}");
    board["projects"].as_array_mut().unwrap().push(other);
    assert!(
        projection
            .apply_snapshot_json(&board.to_string())
            .unwrap()
            .is_complete()
    );
    let before = count_af_calls(&h.data_dir);
    let (status, response) = h
        .request(Method::POST, "/api/af/reconcile", Some(request))
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{response}");
    assert_eq!(count_af_calls(&h.data_dir), before);
    h.shutdown().await;
}

#[tokio::test]
async fn desk_diagnostics_argv_reads_pinned_board() {
    let (h, id) = registered_project("pinned-board").await;
    for (endpoint, body) in [
        ("/api/af/diagnostics/compare", json!({"projectId":id})),
        ("/api/af/board", json!({"project":id})),
    ] {
        let calls_before = count_af_calls(&h.data_dir);
        let (status, response) = h.request(Method::POST, endpoint, Some(body)).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["code"], 0, "{response}");
        let board: Value = serde_json::from_str(response["stdout"].as_str().unwrap()).unwrap();
        assert_eq!(board["project"]["id"], id);
        assert_eq!(
            board["project"]["path"],
            json!(h.repo_dir.canonicalize().unwrap())
        );
        assert!(board["cards"].is_array(), "{board}");
        af_call_after(&h.data_dir, calls_before, &json!(["status", "--board"]));
    }
    h.shutdown().await;
}

async fn send_with_bearer(
    port: u16,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    if !payload.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

fn af_call_after(data_dir: &Path, calls_before: usize, argv: &Value) -> Value {
    let audit = fs::read_to_string(data_dir.join("af-calls.jsonl")).unwrap();
    audit
        .lines()
        .filter(|line| !line.trim().is_empty())
        .skip(calls_before)
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .find(|call| &call["argv"] == argv)
        .unwrap_or_else(|| panic!("no new af call {argv} after {calls_before} in {audit}"))
}

fn count_af_calls(data_dir: &Path) -> usize {
    fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

#[tokio::test]
async fn desk_act_and_install_enforce_board_revalidation_human_surface_and_computed_inbox() {
    let h = start_without_background_af("pinned-act-inbox").await;
    let (af, _, _) = verified_af(&h.root);
    run(&h, "git", &["init", "-q"], 0);
    let repo_path = h.repo_dir.canonicalize().unwrap();
    let state_root_dir = h.home_dir.join(".local/state/agent-flow");
    fs::create_dir_all(&state_root_dir).expect("create isolated state root");
    let (launcher, _) = isolated_af_launcher(&h, &af, &state_root_dir);
    fs::write(
        h.data_dir.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": launcher, "stateRoot": state_root_dir }
        })
        .to_string(),
    )
    .unwrap();
    let (st, added) = h
        .request(
            Method::POST,
            "/api/af/project-add",
            Some(json!({ "path": repo_path })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{added}");
    assert_eq!(added["code"], 0, "{added}");
    let registration: Value =
        serde_json::from_str(added["stdout"].as_str().unwrap_or("")).expect("project-add json");
    let project_id = registration["project"]["id"].as_str().unwrap().to_string();

    let approve_argv = json!([
        "continue",
        "--run",
        "019a1b2c-3d4e-7f80-9123-456789abcd01",
        "--approve",
        "appr-tok-1"
    ]);
    let approve_action = json!({
        "op": "approve",
        "label": "작업 승인하기",
        "approval_id": "appr-tok-1",
        "question": "승인 필요 작업",
        "argv": approve_argv
    });
    let approve_key = af_action_key(&approve_action).expect("approve action key");

    let wt_path = repo_path.join("wt/decision").display().to_string();
    let legacy_choice_argv = json!([
        "decision",
        "answer",
        "--worktree",
        wt_path,
        "--run",
        "019a1b2c-3d4e-7f80-9123-456789abcd02",
        "--option",
        "1",
        "--",
        "dec-e2e"
    ]);
    let valid_choice_argv = json!([
        "decision",
        "answer",
        "--worktree",
        wt_path,
        "--run",
        "019a1b2c-3d4e-7f80-9123-456789abcd02",
        "--option",
        "2",
        "--if-unanswered",
        "--",
        "dec-e2e"
    ]);
    let legacy_choice = json!({
        "label": "빠르게 실행",
        "value": "fast",
        "argv": legacy_choice_argv
    });
    let valid_choice = json!({
        "label": "안전하게 실행",
        "value": "safe",
        "argv": valid_choice_argv
    });
    let decide_action = json!({
        "op": "decide",
        "decision": "dec-e2e",
        "question": "실행 방식을 선택하세요",
        "choices": [legacy_choice, valid_choice]
    });
    let decide_key = af_action_key(&decide_action).expect("decide action key");
    let legacy_choice_key = af_action_choice_key(&legacy_choice).expect("legacy choice key");
    let valid_choice_key = af_action_choice_key(&valid_choice).expect("valid choice key");

    let spec_action = json!({
        "op": "spec_approve",
        "label": "규격 승인",
        "rev": 2,
        "delta": "update contract",
        "argv": ["spec", "approve", "--worktree", wt_path, "rev-2"]
    });
    let dup_action = json!({
        "op": "approve",
        "label": "중복 승인",
        "approval_id": "dup-tok",
        "argv": [
            "continue",
            "--run",
            "019a1b2c-3d4e-7f80-9123-456789abcd03",
            "--approve",
            "dup-tok"
        ]
    });
    let dup_key = af_action_key(&dup_action).expect("dup key");

    let seeded_board = json!({
        "schema": "af-board/1",
        "state_root": "/custom/mismatch/state",
        "projects": [{
            "id": project_id,
            "path": repo_path,
            "board": {
                "cards": [
                    {
                        "key": "card-approve",
                        "origin": "card:card-approve",
                        "title": "승인 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-app",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                        "card_state": "NEEDS_YOU"
                    },
                    {
                        "key": "card-decide",
                        "origin": "card:card-decide",
                        "title": "결정 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-dec",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                        "card_state": "NEEDS_YOU"
                    },
                    {
                        "key": "card-dup",
                        "origin": "card:card-dup",
                        "title": "중복 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-dup",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd03",
                        "card_state": "NEEDS_YOU"
                    },
                    {
                        "key": "card-stale",
                        "origin": "card:card-stale",
                        "title": "진행중 카드",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-stale",
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd04",
                        "card_state": "WORKING"
                    }
                ],
                "runs": [
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [approve_action, spec_action]
                    },
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [decide_action]
                    },
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd03",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [dup_action, dup_action]
                    },
                    {
                        "run": "019a1b2c-3d4e-7f80-9123-456789abcd04",
                        "desired": "live",
                        "card_state": "WORKING",
                        "worktree": wt_path,
                        "actions": [approve_action]
                    }
                ]
            }
        }]
    });
    let report = af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir)
        .apply_snapshot_json(&seeded_board.to_string())
        .unwrap();
    assert!(report.is_complete(), "{report:?}");

    let (st, inbox_resp) = h.request(Method::GET, "/api/inbox", None).await;
    assert_eq!(st, StatusCode::OK, "{inbox_resp}");
    let inbox_items = inbox_resp
        .as_array()
        .unwrap_or_else(|| panic!("expected inbox array, got: {inbox_resp}"));
    let ids: Vec<&str> = inbox_items
        .iter()
        .filter_map(|i| i["id"].as_str())
        .collect();
    assert!(
        ids.contains(&format!("af:{project_id}:card-approve:approval:0").as_str()),
        "missing approval inbox item: {ids:?}"
    );
    assert!(
        ids.contains(&format!("af:{project_id}:card-approve:spec_approval:1").as_str()),
        "missing spec_approval inbox item: {ids:?}"
    );
    assert!(
        ids.contains(&format!("af:{project_id}:card-decide:question:0").as_str()),
        "missing question inbox item: {ids:?}"
    );
    let db = af_desk_db::DeskDb::open(
        &h.data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    assert!(
        db.list_inbox(None, None, 100).expect("db inbox").is_empty(),
        "computed af inbox items must never be persisted in DB"
    );

    let calls_before = count_af_calls(&h.data_dir);
    let (st, install_ok) = h
        .request(
            Method::POST,
            "/api/af/install",
            Some(json!({ "project": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_ok}");
    assert_eq!(install_ok["code"], 0, "{install_ok}");
    let install_call = af_call_after(
        &h.data_dir,
        calls_before,
        &json!(["install", "--project", project_id]),
    );
    assert_eq!(install_call["human"], true);
    assert_eq!(install_call["kind"], "write");

    let (st, install_missing) = h
        .request(
            Method::POST,
            "/api/af/install",
            Some(json!({ "project": "unregistered-id-9999" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{install_missing}");
    assert_eq!(install_missing["code"], 2, "{install_missing}");
    assert!(
        install_missing["stderr"]
            .as_str()
            .unwrap_or("")
            .contains("project_not_found"),
        "{install_missing}"
    );

    let calls_before = count_af_calls(&h.data_dir);
    let (st, hold_clear) = h
        .request(
            Method::POST,
            "/api/af/hold",
            Some(json!({ "project": project_id, "mode": "clear" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_clear}");
    assert_eq!(hold_clear["code"], 0, "{hold_clear}");
    let hold_call = af_call_after(&h.data_dir, calls_before, &json!(["hold", "--clear"]));
    assert_eq!(hold_call["human"], true);

    for (endpoint, body, expected_argv) in [
        (
            "/api/af/abort",
            json!({ "project": project_id, "card": "card-approve" }),
            json!(["abort", "--origin", "card:card-approve"]),
        ),
        (
            "/api/af/abort",
            json!({ "project": project_id, "requestId": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["abort", "--request", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
        (
            "/api/af/abort-run",
            json!({ "project": project_id, "run": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["abort", "--run", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
        (
            "/api/af/pause",
            json!({ "project": project_id, "run": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["pause", "--run", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
        (
            "/api/af/resume",
            json!({ "project": project_id, "run": "019a1b2c-3d4e-7f80-9123-456789abcd01" }),
            json!(["resume", "--run", "019a1b2c-3d4e-7f80-9123-456789abcd01"]),
        ),
    ] {
        let calls_before = count_af_calls(&h.data_dir);
        let (st, op_resp) = h.request(Method::POST, endpoint, Some(body)).await;
        assert_eq!(st, StatusCode::OK, "{endpoint}: {op_resp}");
        assert!(
            !op_resp["stderr"]
                .as_str()
                .unwrap_or("")
                .contains("needs_human"),
            "{endpoint} must carry AF_HUMAN_SURFACE=1: {op_resp}"
        );
        let call = af_call_after(&h.data_dir, calls_before, &expected_argv);
        assert_eq!(call["human"], true, "{endpoint}");
        assert_eq!(call["kind"], "write", "{endpoint}");
    }

    let (st, hold_set) = h
        .request(
            Method::POST,
            "/api/af/hold-global",
            Some(json!({ "mode": "pause" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_set}");
    assert_eq!(
        hold_set["code"], 0,
        "real pinned af hold --global --pause must exit 0: {hold_set}"
    );
    let (st, compare_held) = h
        .request(
            Method::POST,
            "/api/af/diagnostics/compare",
            Some(json!({ "projectId": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{compare_held}");
    assert_eq!(compare_held["code"], 0, "{compare_held}");
    let board_held: Value = serde_json::from_str(compare_held["stdout"].as_str().unwrap().trim())
        .expect("held board json");
    assert_eq!(
        board_held["control"]["hold"]["mode"], "pause",
        "real pinned af ledger must reflect active hold: {board_held}"
    );
    let (st, hold_cleared) = h
        .request(
            Method::POST,
            "/api/af/hold-global",
            Some(json!({ "mode": "clear" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_cleared}");
    assert_eq!(
        hold_cleared["code"], 0,
        "real pinned af hold --global --clear must exit 0: {hold_cleared}"
    );
    let (st, compare_cleared) = h
        .request(
            Method::POST,
            "/api/af/diagnostics/compare",
            Some(json!({ "projectId": project_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{compare_cleared}");
    assert_eq!(compare_cleared["code"], 0, "{compare_cleared}");
    let board_cleared: Value =
        serde_json::from_str(compare_cleared["stdout"].as_str().unwrap().trim())
            .expect("cleared board json");
    assert!(
        board_cleared["control"]["hold"].is_null(),
        "real pinned af ledger must reflect cleared hold: {board_cleared}"
    );

    let (st, issued) = h
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let pair_code = issued["code"].as_str().unwrap().to_string();
    let (st, exchanged) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": pair_code,
            "deviceName": "StdActPhone",
            "scope": "mobile:standard"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let std_token = exchanged["sessionToken"].as_str().unwrap().to_string();

    let (st, issued_ro) = h
        .request(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued_ro}");
    let ro_code = issued_ro["code"].as_str().unwrap().to_string();
    let (st, exchanged_ro) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": ro_code,
            "deviceName": "ReadonlyActPhone",
            "scope": "mobile:readonly"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exchanged_ro}");
    let ro_token = exchanged_ro["sessionToken"].as_str().unwrap().to_string();

    let calls_before_rejections = count_af_calls(&h.data_dir);

    let (st, ro_denied) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/af/act",
        Some(&ro_token),
        Some(json!({
            "project": project_id,
            "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
            "op": "approve",
            "index": 0,
            "action_key": approve_key
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_denied}");
    assert_ne!(ro_denied["error"]["code"], "owner_approval_required");

    let (st, phone_stale) = send_with_bearer(
        h.server().port(),
        Method::POST,
        "/api/af/act",
        Some(&std_token),
        Some(json!({
            "project": project_id,
            "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
            "op": "approve",
            "index": 0,
            "action_key": "mismatched-key"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{phone_stale}");
    assert_eq!(phone_stale["error"]["code"], "action_unavailable");

    for (expected_status, expected_code, payload) in [
        (
            StatusCode::BAD_REQUEST,
            "invalid_request",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0
            }),
        ),
        (
            StatusCode::BAD_REQUEST,
            "invalid_request",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0,
                "action_key": approve_key,
                "argv": ["status"]
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0,
                "action_key": "mismatched-key"
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 1,
                "action_key": approve_key
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                "op": "decide",
                "index": 0,
                "action_key": decide_key,
                "choice": "빠르게 실행",
                "choice_key": legacy_choice_key
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd03",
                "op": "approve",
                "index": 0,
                "action_key": dup_key
            }),
        ),
        (
            StatusCode::CONFLICT,
            "action_unavailable",
            json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd04",
                "op": "approve",
                "index": 0,
                "action_key": approve_key
            }),
        ),
    ] {
        let (st, resp) = h.request(Method::POST, "/api/af/act", Some(payload)).await;
        assert_eq!(st, expected_status, "{resp}");
        assert_eq!(resp["error"]["code"], expected_code, "{resp}");
    }

    assert_eq!(
        count_af_calls(&h.data_dir),
        calls_before_rejections,
        "rejected /api/af/act calls must produce 0 CLI invocations"
    );

    let count_write_calls = |dir: &Path| {
        fs::read_to_string(dir.join("af-calls.jsonl"))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<Value>(line).ok())
            .filter(|v| v["kind"] == "write")
            .count()
    };
    let writes_before_forged = count_write_calls(&h.data_dir);

    let (st, forged_approve) = h
        .request(
            Method::POST,
            "/api/af/act",
            Some(json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd01",
                "op": "approve",
                "index": 0,
                "action_key": approve_key
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{forged_approve}");
    assert_eq!(forged_approve["error"]["code"], "action_unavailable");

    let (st, forged_decide) = h
        .request(
            Method::POST,
            "/api/af/act",
            Some(json!({
                "project": project_id,
                "run": "019a1b2c-3d4e-7f80-9123-456789abcd02",
                "op": "decide",
                "index": 0,
                "action_key": decide_key,
                "choice": "안전하게 실행",
                "choice_key": valid_choice_key
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{forged_decide}");
    assert_eq!(forged_decide["error"]["code"], "action_unavailable");
    assert_eq!(
        count_write_calls(&h.data_dir),
        writes_before_forged,
        "stale/forged projection rows absent from real pinned af ledger must produce 0 write CLI calls"
    );

    h.shutdown().await;
}

fn read_af_calls(data_dir: &Path) -> Vec<Value> {
    fs::read_to_string(data_dir.join("af-calls.jsonl"))
        .expect("af-calls.jsonl")
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .collect()
}

fn is_review_or_floor_af_call(call: &Value) -> bool {
    let Some(argv) = call["argv"].as_array() else {
        return false;
    };
    argv.iter()
        .any(|arg| matches!(arg.as_str(), Some("review" | "--review-floor")))
        || argv
            .windows(2)
            .any(|pair| pair[0].as_str() == Some("project") && pair[1].as_str() == Some("set"))
}

#[tokio::test]
async fn pinned_kit_refuses_review_policy_writes_as_kit_too_old_without_af_review_set() {
    let (h, id) = registered_project("pinned-review-policy").await;
    let (af, _, _) = verified_af(&h.root);
    run(&h, &af, &["install"], 0);
    let kit: Value =
        serde_json::from_slice(&fs::read(h.repo_dir.join(".git/agent-flow/kit/kit.json")).unwrap())
            .unwrap();
    assert_eq!(kit["kit"]["capabilities"], json!(PINNED_CAPABILITIES));
    let refused_set = run(
        &h,
        &af,
        &["review", "set", "--project", &id, "--policy-stdin"],
        2,
    );
    assert!(
        refused_set.contains("unknown or unsupported command: \"review set --policy-stdin\""),
        "{refused_set}"
    );
    let refused_floor = run(
        &h,
        &af,
        &["project", "set", &id, "--review-floor", "single"],
        2,
    );
    assert!(
        refused_floor.contains("unknown or unsupported command")
            && (refused_floor.contains("project set") || refused_floor.contains("--review-floor")),
        "{refused_floor}"
    );

    let (board_status, board_response) = h
        .request(Method::POST, "/api/af/board", Some(json!({"project": id})))
        .await;
    assert_eq!(board_status, StatusCode::OK, "{board_response}");
    assert_eq!(board_response["code"], 0, "{board_response}");
    let calls_before = read_af_calls(&h.data_dir);
    assert!(
        calls_before
            .iter()
            .any(|call| call["argv"] == json!(["status", "--board"])),
        "expected read-only af status call in af-calls.jsonl: {calls_before:?}"
    );

    let (status, review) = h
        .request(
            Method::GET,
            &format!("/api/af/review/status?projectId={id}&refresh=1"),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{review}");
    assert_eq!(review["supportsReviewConfig"], false, "{review}");
    assert_eq!(review["supportsPolicyConfig"], false, "{review}");
    assert_eq!(review["degradedReason"], "kit_too_old", "{review}");

    let policy = json!({
        "projectId": id,
        "revision": "rev-1",
        "parallel": true,
        "maxRounds": 2,
        "slots": [{
            "id": "slot-claude-a",
            "primary": {"provider": "claude", "accountId": "acc-c1", "model": "claude-opus-5-5", "effort": "high"},
            "backups": [{"provider": "codex", "accountId": "acc-x1", "model": "gpt-6-3-astra", "effort": "high"}]
        }]
    });
    let legacy = json!({
        "projectId": id,
        "slots": [{"provider": "claude"}, {"provider": "codex"}],
        "maxParallel": 2
    });
    let floor = json!({"projectId": id, "floor": "single", "confirm": true});
    for (method, endpoint, body) in [
        (Method::PUT, "/api/af/review/config", policy),
        (Method::PUT, "/api/af/review/config", legacy),
        (Method::POST, "/api/af/review/floor", floor),
    ] {
        let (status, response) = h.request(method, endpoint, Some(body)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{endpoint}: {response}");
        assert_eq!(
            response["error"]["code"], "kit_too_old",
            "{endpoint}: {response}"
        );
    }
    let all_calls = read_af_calls(&h.data_dir);
    assert_eq!(all_calls.len(), calls_before.len(), "{all_calls:?}");
    assert!(
        all_calls
            .iter()
            .any(|call| call["argv"] == json!(["status", "--board"])),
        "expected recorded read-only status call in af-calls.jsonl: {all_calls:?}"
    );
    let forbidden_calls: Vec<Value> = all_calls
        .into_iter()
        .filter(is_review_or_floor_af_call)
        .collect();
    assert_eq!(forbidden_calls, Vec::<Value>::new());

    let (status, snapshot) = h.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        snapshot["capabilities"]["items"]["af.parallel_review"],
        json!({"state":"unavailable","reason":"disabled"})
    );
    h.shutdown().await;
}

fn write_exec_file(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn write_lock(state: &Path, af_path: &Path, sha256: &str, version: &str) {
    fs::create_dir_all(state).unwrap();
    fs::write(
        state.join("tools.lock.json"),
        json!({
            "schema": 1,
            "af": { "path": af_path, "sha256": sha256, "version": version }
        })
        .to_string(),
    )
    .unwrap();
}

#[test]
fn pinned_af_resolution_enforces_isolation_and_fails_closed() {
    let base = env::temp_dir().join(format!(
        "af-pinned-resolution-{}-{}",
        std::process::id(),
        COPY_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    struct Cleanup(PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let _cleanup = Cleanup(base.clone());
    fs::create_dir_all(&base).unwrap();

    let real_stage = base.join("real-stage");
    let (real_pinned, real_digest, real_version) = verified_af(&real_stage);
    assert_eq!(real_digest, PINNED_MACOS_ARM64_SHA256);
    assert_eq!(real_version, PINNED_VERSION);
    let real_bytes = fs::read(&real_pinned).unwrap();
    let short = &PINNED_MACOS_ARM64_SHA256[..8];
    let dev_bytes = b"#!/bin/sh\necho dev\n";
    let dev_sha = sha256_hex(dev_bytes);

    let missing_state = base.join("missing");
    fs::create_dir_all(&missing_state).unwrap();
    let err =
        resolve_verified_af_in_state(&base.join("out-missing"), Some(&missing_state), None, None)
            .unwrap_err();
    assert!(err.contains("tools.lock.json missing"), "{err}");

    let symlink_lock_state = base.join("symlink-lock");
    fs::create_dir_all(&symlink_lock_state).unwrap();
    let real_lock_target = base.join("real-lock.json");
    fs::write(
        &real_lock_target,
        json!({
            "schema": 1,
            "af": { "path": real_pinned, "sha256": real_digest, "version": PINNED_VERSION }
        })
        .to_string(),
    )
    .unwrap();
    std::os::unix::fs::symlink(
        &real_lock_target,
        symlink_lock_state.join("tools.lock.json"),
    )
    .unwrap();
    let err = resolve_verified_af_in_state(
        &base.join("out-sym-lock"),
        Some(&symlink_lock_state),
        None,
        None,
    )
    .unwrap_err();
    assert!(err.contains("must not be a symlink"), "{err}");

    let explicit_dev_state = base.join("explicit-dev");
    let explicit_dev_bin = explicit_dev_state.join("install/2.0.0-alpha.2-dev/af");
    write_exec_file(&explicit_dev_bin, dev_bytes);
    write_lock(
        &explicit_dev_state,
        &explicit_dev_bin,
        &dev_sha,
        PINNED_VERSION,
    );
    write_exec_file(
        &explicit_dev_state
            .join("install")
            .join(format!("{PINNED_VERSION}-{short}"))
            .join("af"),
        &real_bytes,
    );
    let err = resolve_verified_af_in_state(
        &base.join("out-explicit-dev"),
        Some(&explicit_dev_state),
        None,
        None,
    )
    .unwrap_err();
    assert!(
        err.contains("pinned macOS arm64 af digest mismatch"),
        "{err}"
    );

    let explicit_symlink_dir_state = base.join("explicit-sym-dir");
    let target_dir = base.join("explicit-real-dir");
    let target_bin = target_dir.join("af");
    write_exec_file(&target_bin, &real_bytes);
    fs::create_dir_all(&explicit_symlink_dir_state).unwrap();
    std::os::unix::fs::symlink(&target_dir, explicit_symlink_dir_state.join("linked")).unwrap();
    write_lock(
        &explicit_symlink_dir_state,
        &explicit_symlink_dir_state.join("linked/af"),
        PINNED_MACOS_ARM64_SHA256,
        PINNED_VERSION,
    );
    let err = resolve_verified_af_in_state(
        &base.join("out-explicit-sym-dir"),
        Some(&explicit_symlink_dir_state),
        None,
        None,
    )
    .unwrap_err();
    assert!(err.contains("must not be a symlink"), "{err}");

    let xdg_root = base.join("xdg");
    let default_state = xdg_root.join("agent-flow");
    let dev_bin = default_state.join("install/2.0.0-alpha.2-dev/af");
    write_exec_file(&dev_bin, dev_bytes);
    write_lock(&default_state, &dev_bin, &dev_sha, PINNED_VERSION);

    let err = resolve_verified_af_in_state(
        &base.join("out-fallback-missing"),
        None,
        Some(xdg_root.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(err.contains("missing"), "{err}");

    let pinned_dir = default_state
        .join("install")
        .join(format!("{PINNED_VERSION}-{short}"));
    let pinned_bin = pinned_dir.join("af");
    write_exec_file(&pinned_bin, b"#!/bin/sh\necho tampered\n");
    let err = resolve_verified_af_in_state(
        &base.join("out-fallback-tampered"),
        None,
        Some(xdg_root.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(
        err.contains("pinned macOS arm64 af digest mismatch"),
        "{err}"
    );

    fs::remove_file(&pinned_bin).unwrap();
    std::os::unix::fs::symlink(&real_pinned, &pinned_bin).unwrap();
    let err = resolve_verified_af_in_state(
        &base.join("out-fallback-sym-bin"),
        None,
        Some(xdg_root.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(err.contains("must not be a symlink"), "{err}");

    fs::remove_dir_all(&pinned_dir).unwrap();
    std::os::unix::fs::symlink(&target_dir, &pinned_dir).unwrap();
    let err = resolve_verified_af_in_state(
        &base.join("out-fallback-sym-dir"),
        None,
        Some(xdg_root.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(err.contains("must not be a symlink"), "{err}");

    fs::remove_file(&pinned_dir).unwrap();
    let install_dir = default_state.join("install");
    let real_install_dir = base.join("real-install");
    write_exec_file(
        &real_install_dir
            .join(format!("{PINNED_VERSION}-{short}"))
            .join("af"),
        &real_bytes,
    );
    let sym_install_xdg = base.join("xdg-sym-install");
    let sym_install_state = sym_install_xdg.join("agent-flow");
    let sym_dev_bin = sym_install_state.join("dev/af");
    write_exec_file(&sym_dev_bin, dev_bytes);
    write_lock(&sym_install_state, &sym_dev_bin, &dev_sha, PINNED_VERSION);
    std::os::unix::fs::symlink(&real_install_dir, sym_install_state.join("install")).unwrap();
    let err = resolve_verified_af_in_state(
        &base.join("out-fallback-sym-install"),
        None,
        Some(sym_install_xdg.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(err.contains("must not be a symlink"), "{err}");

    assert!(install_dir.is_dir());
    write_exec_file(&pinned_bin, &real_bytes);

    write_lock(&default_state, &dev_bin, &dev_sha, "2.0.0-alpha.99");
    let err = resolve_verified_af_in_state(
        &base.join("out-version-mismatch"),
        None,
        Some(xdg_root.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(err.contains("unexpected locked af.version"), "{err}");

    write_lock(
        &default_state,
        &dev_bin,
        "0000000000000000000000000000000000000000000000000000000000000000",
        PINNED_VERSION,
    );
    let err = resolve_verified_af_in_state(
        &base.join("out-tampered-dev-lock"),
        None,
        Some(xdg_root.to_str().unwrap()),
        None,
    )
    .unwrap_err();
    assert!(err.contains("tools.lock.json af digest mismatch"), "{err}");

    write_lock(&default_state, &dev_bin, &dev_sha, PINNED_VERSION);
    let fallback_out = base.join("out-fallback-ok");
    let (copy, digest, version) =
        resolve_verified_af_in_state(&fallback_out, None, Some(xdg_root.to_str().unwrap()), None)
            .expect("valid fallback pinned af");
    assert_eq!(copy, fallback_out.join("af"));
    assert_eq!(digest, PINNED_MACOS_ARM64_SHA256);
    assert_eq!(version, PINNED_VERSION);
    assert!(
        fallback_out
            .join("pinned-af-state/tools.lock.json")
            .is_file()
    );
    assert_eq!(
        resolve_af_executable_with_env(&fallback_out.join("pinned-af-state"), None, None, None)
            .unwrap(),
        copy
    );
}
