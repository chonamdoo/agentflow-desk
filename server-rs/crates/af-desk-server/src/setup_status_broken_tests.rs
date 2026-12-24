use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::MAIN_SEPARATOR;
use std::sync::atomic::{AtomicU64, Ordering};

use super::*;
use crate::providers::drivers::resolve_binary_for_name;

const PROVIDERS: [SupportedProvider; 3] = [
    SupportedProvider::Claude,
    SupportedProvider::Codex,
    SupportedProvider::Agy,
];

static SEQ: AtomicU64 = AtomicU64::new(1);

fn fixture_root(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-broken-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir fixture root");
    dir
}

fn sub_dir(root: &Path, name: &str) -> PathBuf {
    let dir = root.join(name);
    fs::create_dir_all(&dir).expect("mkdir sub dir");
    dir
}

fn write_file(path: &Path, body: &str, mode: u32) {
    fs::write(path, body).expect("write fixture file");
    fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("chmod fixture file");
}

fn marker_script(marker: &Path) -> String {
    format!(
        "#!/bin/sh\necho called >> '{}'\necho '9.9.9'\nexit 0\n",
        marker.display()
    )
}

fn working_cli_script() -> String {
    "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo '9.9.9'; exit 0; fi\nif [ \"$1\" = \"auth\" ]; then echo '{\"loggedIn\":true,\"authMethod\":\"oauth\"}'; exit 0; fi\necho 'Logged in using ChatGPT'\nexit 0\n".to_string()
}

fn sh_shim(marker: &Path, package: &str) -> String {
    format!(
        "#!/bin/sh\necho called >> '{}'\nbasedir=$(dirname \"$(echo \"$0\" | sed -e 's,\\\\,/,g')\")\nif [ -x \"$basedir/node\" ]; then\n  exec \"$basedir/node\"  \"$basedir/node_modules/{package}/cli.js\" \"$@\"\nelse\n  exec node  \"$basedir/node_modules/{package}/cli.js\" \"$@\"\nfi\n",
        marker.display()
    )
}

fn cmd_shim(package: &str) -> String {
    let package = package.replace('/', "\\");
    format!(
        "@ECHO off\r\nGOTO start\r\n:find_dp0\r\nSET dp0=%~dp0\r\nEXIT /b\r\n:start\r\nSETLOCAL\r\nCALL :find_dp0\r\n\r\nIF EXIST \"%dp0%\\node.exe\" (\r\n  SET \"_prog=%dp0%\\node.exe\"\r\n) ELSE (\r\n  SET \"_prog=node\"\r\n  SET PATHEXT=%PATHEXT:;.JS;=;%\r\n)\r\n\r\nendLocal & goto #_undefined_# 2>NUL || title %COMSPEC% & \"%_prog%\"  \"%dp0%\\node_modules\\{package}\\cli.js\" %*\r\n"
    )
}

fn ps1_shim(package: &str) -> String {
    format!(
        "#!/usr/bin/env pwsh\n$basedir=Split-Path $MyInvocation.MyCommand.Definition -Parent\n$exe=\"\"\nif ($PSVersionTable.PSVersion -lt \"6.0\" -or $IsWindows) {{\n  $exe=\".exe\"\n}}\n$ret=0\nif (Test-Path \"$basedir/node$exe\") {{\n  & \"$basedir/node$exe\"  \"$basedir/node_modules/{package}/cli.js\" $args\n  $ret=$LASTEXITCODE\n}} else {{\n  & \"node$exe\"  \"$basedir/node_modules/{package}/cli.js\" $args\n  $ret=$LASTEXITCODE\n}}\nexit $ret\n"
    )
}

fn package_target(dir: &Path, package: &str) -> String {
    let sep = MAIN_SEPARATOR.to_string();
    format!(
        "{}{sep}node_modules{sep}{}{sep}cli.js",
        dir.display(),
        package.replace('/', &sep)
    )
}

fn path_string(path: &Path) -> String {
    path.display().to_string()
}

fn broken(path: &Path, code: BrokenCode, target: Option<String>) -> BrokenExecutable {
    BrokenExecutable {
        path: path_string(path),
        code,
        reason: code.reason().to_string(),
        target,
    }
}

fn probe_env(root: &Path, dirs: &[PathBuf]) -> SetupProbeEnv {
    let home = sub_dir(root, "home");
    let mut env = SetupProbeEnv::for_isolated_path(dirs[0].clone(), home, Duration::from_secs(5))
        .with_class_b_off(true);
    env.path = std::env::join_paths(dirs)
        .expect("join search dirs")
        .to_string_lossy()
        .into_owned();
    env
}

fn assert_broken_install(provider: SupportedProvider, check: &SetupCheck) {
    let desc = provider.descriptor();
    let first = check.broken.first().expect("broken install lists a copy");
    assert!(!check.installed, "{check:?}");
    assert_eq!(check.state, "error", "{check:?}");
    assert_eq!(check.executable_path, None, "{check:?}");
    assert_eq!(check.version, None, "{check:?}");
    assert_eq!(check.logged_in, None, "{check:?}");
    assert_eq!(check.auth_method, None, "{check:?}");
    assert_eq!(check.account, None, "{check:?}");
    assert_eq!(check.login_expires_at, None, "{check:?}");
    assert_eq!(check.detail, None, "{check:?}");
    assert_eq!(
        check.message,
        format!(
            "{}가 설치되어 있지만 깨졌습니다: `{}` {}. 다시 설치하거나 남은 shim을 지우세요",
            desc.setup.label, first.path, first.reason
        )
    );
    assert_eq!(
        check.fix,
        Some(fix_cmd(
            "install",
            desc.setup.install.command,
            desc.setup.install.docs_url,
        ))
    );
}

#[tokio::test]
async fn each_provider_selects_working_copy_after_broken_copies_and_lists_them() {
    for provider in PROVIDERS {
        let root = fixture_root("shadow");
        let name = provider.descriptor().binary_name;
        let dangling_dir = sub_dir(&root, "a");
        let noexec_dir = sub_dir(&root, "b");
        let working_dir = sub_dir(&root, "c");
        let dangling = dangling_dir.join(name);
        let noexec = noexec_dir.join(name);
        let working = working_dir.join(name);
        symlink("missing", &dangling).expect("dangling symlink");
        write_file(&noexec, &working_cli_script(), 0o600);
        write_file(&working, &working_cli_script(), 0o755);

        let env = probe_env(&root, &[dangling_dir.clone(), noexec_dir, working_dir]);
        let check = provider.probe_setup(&env).await;

        assert!(check.installed, "{check:?}");
        assert_ne!(check.state, "error", "{check:?}");
        assert_eq!(check.executable_path, Some(path_string(&working)));
        assert_eq!(
            check.broken,
            vec![
                broken(
                    &dangling,
                    BrokenCode::DanglingLink,
                    Some(path_string(&dangling_dir.join("missing")))
                ),
                broken(&noexec, BrokenCode::NotExecutable, None),
            ]
        );
        assert_eq!(find_executable(name, &env), Some(working.clone()));
        let _ = fs::remove_dir_all(&root);
    }
}

#[tokio::test]
async fn healthy_and_missing_installs_omit_broken_field() {
    let root = fixture_root("healthy");
    let bin_dir = sub_dir(&root, "bin");
    write_file(&bin_dir.join("claude"), &working_cli_script(), 0o755);
    let env = probe_env(&root, std::slice::from_ref(&bin_dir));

    let healthy = SupportedProvider::Claude.probe_setup(&env).await;
    let missing = SupportedProvider::Codex.probe_setup(&env).await;

    assert!(healthy.installed);
    assert_eq!(missing.state, "missing");
    assert_eq!(
        missing.message,
        format!(
            "{}가 설치되지 않았습니다",
            SupportedProvider::Codex.descriptor().setup.label
        )
    );
    for check in [healthy, missing] {
        let value = serde_json::to_value(&check).expect("serialize check");
        assert!(value.get("broken").is_none(), "{value}");
        let round_trip: SetupCheck = serde_json::from_value(value).expect("parse check");
        assert!(round_trip.broken.is_empty());
    }
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn broken_entry_serializes_closed_code_and_omits_target_for_not_executable() {
    let entry = broken(Path::new("/x/claude"), BrokenCode::NotExecutable, None);
    assert_eq!(
        serde_json::to_value(&entry).expect("serialize"),
        serde_json::json!({
            "path": "/x/claude",
            "code": "not_executable",
            "reason": "실행 권한이 없습니다"
        })
    );
    let shim = broken(
        Path::new("/x/claude.cmd"),
        BrokenCode::ShimTargetMissing,
        Some("/x/cli.js".to_string()),
    );
    assert_eq!(
        serde_json::to_value(&shim).expect("serialize")["code"],
        "shim_target_missing"
    );
    assert_eq!(BrokenCode::DanglingLink.reason(), "없는 파일을 가리킵니다");
    assert_eq!(
        BrokenCode::ShimTargetMissing.reason(),
        "없는 패키지 파일을 가리킵니다"
    );
}

#[test]
fn windows_rules_skip_shims_whose_target_exists_and_never_select_cmd_or_ps1() {
    let root = fixture_root("target-present");
    let dir = sub_dir(&root, "bin");
    let package = "@vendor/claude-cli";
    let target = PathBuf::from(package_target(&dir, package));
    fs::create_dir_all(target.parent().expect("target parent")).expect("mkdir package");
    write_file(&target, "", 0o644);
    write_file(&dir.join("claude.cmd"), &cmd_shim(package), 0o755);
    write_file(&dir.join("claude.ps1"), &ps1_shim(package), 0o755);

    let without_sh = probe_executable("claude", [dir.clone()], ProbeRules::Windows);
    assert_eq!(without_sh, ExecutableProbe::default());

    write_file(
        &dir.join("claude"),
        &sh_shim(&root.join("m"), package),
        0o644,
    );
    let with_sh = probe_executable("claude", [dir.clone()], ProbeRules::Windows);
    assert_eq!(with_sh.executable, Some(dir.join("claude")));
    assert!(with_sh.broken.is_empty(), "{:?}", with_sh.broken);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn unix_rules_do_not_report_permission_not_a_directory_or_directory_candidates() {
    let root = fixture_root("io-errors");
    let locked = sub_dir(&root, "locked");
    write_file(&locked.join("claude"), "#!/bin/sh\n", 0o755);
    let denied_dir = sub_dir(&root, "denied");
    let denied_link = denied_dir.join("claude");
    symlink(locked.join("claude"), &denied_link).expect("link into locked");
    let permission_err = std::io::Error::from(std::io::ErrorKind::PermissionDenied);
    assert!(matches!(
        classify_unix_metadata_error(&denied_dir, &denied_link, &permission_err),
        Verdict::Skip
    ));
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).expect("lock dir");
    let plain_file = root.join("plain");
    write_file(&plain_file, "", 0o644);
    let notdir_dir = sub_dir(&root, "notdir");
    symlink(plain_file.join("claude"), notdir_dir.join("claude")).expect("link through file");
    let dir_dir = sub_dir(&root, "dircand");
    sub_dir(&dir_dir, "claude");
    let empty_dir = sub_dir(&root, "empty");
    let mut search_dirs = Vec::new();
    if fs::metadata(&denied_link)
        .err()
        .is_some_and(|err| err.kind() == std::io::ErrorKind::PermissionDenied)
    {
        search_dirs.push(denied_dir);
    }
    search_dirs.extend([notdir_dir, dir_dir, empty_dir]);

    let probe = probe_executable("claude", search_dirs, ProbeRules::Unix);

    fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).expect("unlock dir");
    assert_eq!(probe, ExecutableProbe::default());
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn duplicate_and_empty_search_dirs_are_probed_once() {
    let root = fixture_root("dupes");
    let dir = sub_dir(&root, "bin");
    symlink("missing", dir.join("claude")).expect("dangling symlink");
    let trailing = PathBuf::from(format!("{}{MAIN_SEPARATOR}", dir.display()));

    let unix = probe_executable(
        "claude",
        [PathBuf::new(), dir.clone(), dir.join("."), trailing],
        ProbeRules::Unix,
    );
    assert_eq!(
        unix.broken,
        vec![broken(
            &dir.join("claude"),
            BrokenCode::DanglingLink,
            Some(path_string(&dir.join("missing")))
        )]
    );

    let mixed = sub_dir(&root, "Shims");
    let lower = sub_dir(&root, "shims");
    write_file(&mixed.join("claude.cmd"), &cmd_shim("pkg"), 0o644);
    write_file(&lower.join("claude.cmd"), &cmd_shim("pkg"), 0o644);
    let windows = probe_executable(
        "claude",
        [mixed.clone(), mixed.join("."), lower],
        ProbeRules::Windows,
    );
    assert_eq!(
        windows.broken,
        vec![broken(
            &mixed.join("claude.cmd"),
            BrokenCode::ShimTargetMissing,
            Some(package_target(&mixed, "pkg"))
        )]
    );
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn broken_copies_are_capped_at_eight_in_search_order() {
    let root = fixture_root("cap");
    let dirs: Vec<PathBuf> = (0..10)
        .map(|i| {
            let dir = sub_dir(&root, &format!("d{i}"));
            symlink("missing", dir.join("codex")).expect("dangling symlink");
            dir
        })
        .collect();

    let probe = probe_executable("codex", dirs.clone(), ProbeRules::Unix);

    let paths: Vec<String> = probe.broken.iter().map(|b| b.path.clone()).collect();
    let expected: Vec<String> = dirs[..8]
        .iter()
        .map(|d| path_string(&d.join("codex")))
        .collect();
    assert_eq!(paths, expected);
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn provider_turning_from_ok_to_broken_install_raises_a_warning() {
    let mut ok = base_check("claude", "Claude Code");
    ok.state = "ok".to_string();
    let previous = SetupStatus {
        checked_at: String::new(),
        setup_completed: false,
        ready: true,
        checks: vec![ok],
        warnings: Vec::new(),
    };
    let mut now_broken = base_check("claude", "Claude Code");
    now_broken.state = "error".to_string();
    now_broken.message = "broken".to_string();
    now_broken.broken = vec![broken(
        Path::new("/x/claude"),
        BrokenCode::DanglingLink,
        None,
    )];

    let warnings = build_warnings(std::slice::from_ref(&now_broken), Some(&previous));
    assert_eq!(
        warnings,
        vec![SetupWarning {
            id: "claude".to_string(),
            message: "broken".to_string(),
        }]
    );
    assert!(build_warnings(std::slice::from_ref(&now_broken), None).is_empty());

    let mut installed_with_broken_shadow = now_broken.clone();
    installed_with_broken_shadow.installed = true;
    assert!(
        build_warnings(&[installed_with_broken_shadow], Some(&previous)).is_empty(),
        "an installed provider with a shadowed broken copy and another error is not a broken install"
    );

    now_broken.broken.clear();
    assert!(
        build_warnings(&[now_broken], Some(&previous)).is_empty(),
        "an error state without broken copies is not a broken install"
    );
}
