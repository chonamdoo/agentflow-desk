#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::json;

#[cfg(unix)]
use std::ffi::OsStr;
#[cfg(unix)]
use std::os::unix::ffi::OsStrExt;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = env::temp_dir().join(format!(
            "af-notices-cli-test-{}-{label}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        let path = fs::canonicalize(&path).expect("canonicalize temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../..")
        .canonicalize()
        .expect("resolve repo root")
}

#[cfg(unix)]
fn write_executable(path: &Path, script: &str) {
    fs::write(path, script).expect("write executable");
    let mut perms = fs::metadata(path).expect("stat executable").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod executable");
}

#[cfg(unix)]
fn path_with_stub_bin(stub_bin: &Path) -> std::ffi::OsString {
    let mut entries = vec![stub_bin.to_path_buf()];
    if let Some(existing) = env::var_os("PATH") {
        entries.extend(env::split_paths(&existing));
    }
    env::join_paths(entries).expect("join PATH")
}

#[cfg(unix)]
fn run_notices_bin(
    args: &[&str],
    cwd: &Path,
    stub_bin: &Path,
    agentflow_core_dir_env: Option<&Path>,
) -> Output {
    let bin = env!("CARGO_BIN_EXE_af-desk-tools");
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .current_dir(cwd)
        .env("PATH", path_with_stub_bin(stub_bin));
    match agentflow_core_dir_env {
        Some(dir) => {
            cmd.env("AGENTFLOW_CORE_DIR", dir);
        }
        None => {
            cmd.env_remove("AGENTFLOW_CORE_DIR");
        }
    }
    cmd.output().expect("execute af-desk-tools")
}

#[cfg(unix)]
fn setup_fixture_workspace(root: &Path) -> (PathBuf, PathBuf, PathBuf) {
    let app_dir = root.join("desk").join("app");
    let core_dir = root.join("agentFlow");
    let stub_bin = root.join("stub-bin");
    fs::create_dir_all(&app_dir).expect("mkdir app");
    fs::create_dir_all(&core_dir).expect("mkdir core");
    fs::create_dir_all(&stub_bin).expect("mkdir stub-bin");

    fs::write(app_dir.join("package.json"), "{}\n").expect("write package.json");
    fs::write(
        app_dir.join("LICENSE"),
        "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
    )
    .expect("write app LICENSE");
    fs::write(
        core_dir.join("LICENSE"),
        "MIT License\n\nCopyright (c) 2026 조남두\n",
    )
    .expect("write core LICENSE");
    fs::write(core_dir.join("Cargo.toml"), "[workspace]\n").expect("write core Cargo.toml");

    let npm_json_path = root.join("pnpm-licenses.json");
    let cargo_json_path = root.join("cargo-metadata.json");
    fs::write(
        &npm_json_path,
        concat!(
            r#"{"MIT":["#,
            r#"{"name":"zod","versions":["4.6.7"],"paths":["/Users/local-dev/project/node_modules/zod"],"license":"MIT","homepage":"https://zod.dev"},"#,
            r#"{"name":"@scope/ui","versions":["2.0.0","1.0.0"],"paths":["/private/tmp/leak/node_modules/@scope/ui"],"license":"MIT","author":"UI Team"}"#,
            r#"],"Apache-2.0":[{"name":"bare-pkg","versions":["0.3.1"]}]}"#,
        ),
    )
    .expect("write pnpm fixture");
    fs::write(
        &cargo_json_path,
        concat!(
            r#"{"packages":["#,
            r#"{"name":"af-core","version":"2.0.0","license":"MIT","source":null,"manifest_path":"/Users/local-dev/agentFlow/crates/af-core/Cargo.toml"},"#,
            r#"{"name":"serde","version":"1.0.229","license":"MIT OR Apache-2.0","source":"registry+https://github.com/rust-lang/crates.io-index","repository":"https://github.com/serde-rs/serde","manifest_path":"/Users/local-dev/.cargo/registry/serde/Cargo.toml"},"#,
            r#"{"name":"custom-crate","version":"0.4.0","license":null,"license_file":"LICENSE","source":"registry+https://github.com/rust-lang/crates.io-index","homepage":"https://custom-crate.example"},"#,
            r#"{"name":"no-meta-crate","version":"0.1.0","license":null,"license_file":null,"source":"registry+https://github.com/rust-lang/crates.io-index","authors":["Rust Author <author@example.com>"]}"#,
            r#"]}"#,
        ),
    )
    .expect("write cargo fixture");

    let expected_app = app_dir.display().to_string();
    let expected_manifest = core_dir.join("Cargo.toml").display().to_string();
    write_executable(
        &stub_bin.join("pnpm"),
        &format!(
            "#!/bin/sh\nset -eu\nif [ \"$#\" -ne 5 ] || [ \"$1\" != \"--dir\" ] || [ \"$2\" != \"{expected_app}\" ] || [ \"$3\" != \"licenses\" ] || [ \"$4\" != \"list\" ] || [ \"$5\" != \"--json\" ]; then\n  echo \"unexpected pnpm args: $*\" >&2\n  exit 17\nfi\ncat \"{}\"\n",
            npm_json_path.display()
        ),
    );
    write_executable(
        &stub_bin.join("cargo"),
        &format!(
            "#!/bin/sh\nset -eu\nif [ \"$#\" -ne 7 ] || [ \"$1\" != \"metadata\" ] || [ \"$2\" != \"--format-version\" ] || [ \"$3\" != \"1\" ] || [ \"$4\" != \"--locked\" ] || [ \"$5\" != \"--offline\" ] || [ \"$6\" != \"--manifest-path\" ] || [ \"$7\" != \"{expected_manifest}\" ]; then\n  echo \"unexpected cargo args: $*\" >&2\n  exit 19\nfi\ncat \"{}\"\n",
            cargo_json_path.display()
        ),
    );

    (app_dir, core_dir, stub_bin)
}

#[test]
fn tracked_app_notices_file_meets_m5_and_web_settings_contract() {
    let root = repo_root();
    let notices_path = root.join("app").join("THIRD_PARTY_NOTICES.txt");
    assert!(
        notices_path.is_file(),
        "expected {}",
        notices_path.display()
    );
    let notices = fs::read_to_string(&notices_path).expect("read THIRD_PARTY_NOTICES.txt");
    assert!(notices.starts_with("Nara Third-Party Notices\n==================================\n"));
    assert!(notices.contains("CodeDen Upstream Notice\n-----------------------\n"));
    assert!(notices.contains("Copyright (c) 2026 Leon van Zyl"));
    assert!(notices.contains("agentFlow Core Notice\n---------------------\n"));
    assert!(notices.contains("Copyright (c) 2026 조남두"));
    assert!(notices.contains("JavaScript / Node Packages ("));
    assert!(notices.contains("Rust Crates (agentFlow / af) ("));
    assert!(notices.contains("- serde@"));
    assert!(!notices.contains("/Users/"));
    assert!(!notices.contains("/private/tmp/"));

    let settings_tsx = fs::read_to_string(root.join("app/apps/web/src/routes/settings.tsx"))
        .expect("read settings.tsx");
    assert!(settings_tsx.contains("THIRD_PARTY_NOTICES.txt"));
}

#[cfg(unix)]
#[test]
fn cli_generates_exact_legacy_format_checks_drift_and_supports_auto_discovery() {
    let tmp = TempDir::new("e2e-parity");
    let (app_dir, core_dir, stub_bin) = setup_fixture_workspace(tmp.path());
    let desk_dir = tmp.path().join("desk");

    let expected = concat!(
        "Nara Third-Party Notices\n",
        "==================================\n",
        "\n",
        "This distribution incorporates CodeDen (MIT), agentFlow (MIT), and open-source\n",
        "JavaScript/Node and Rust packages listed below.\n",
        "\n",
        "CodeDen Upstream Notice\n",
        "-----------------------\n",
        "MIT License\n",
        "\n",
        "Copyright (c) 2026 Leon van Zyl\n",
        "\n",
        "agentFlow Core Notice\n",
        "---------------------\n",
        "MIT License\n",
        "\n",
        "Copyright (c) 2026 조남두\n",
        "\n",
        "JavaScript / Node Packages (4)\n",
        "-----------------------------------------\n",
        "- @scope/ui@1.0.0 (MIT) - UI Team\n",
        "- @scope/ui@2.0.0 (MIT) - UI Team\n",
        "- bare-pkg@0.3.1 (Apache-2.0)\n",
        "- zod@4.6.7 (MIT) - https://zod.dev\n",
        "\n",
        "Rust Crates (agentFlow / af) (3)\n",
        "-----------------------------------------------\n",
        "- custom-crate@0.4.0 (see crate license file) - https://custom-crate.example\n",
        "- no-meta-crate@0.1.0 (Unknown) - Rust Author <author@example.com>\n",
        "- serde@1.0.229 (MIT OR Apache-2.0) - https://github.com/serde-rs/serde\n",
    );

    let default_out = app_dir.join("THIRD_PARTY_NOTICES.txt");
    let gen_run = run_notices_bin(&["gen-third-party-notices"], &desk_dir, &stub_bin, None);
    assert!(
        gen_run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&gen_run.stderr)
    );
    let actual = fs::read_to_string(&default_out).expect("read generated notices");
    assert_eq!(actual, expected);
    assert!(!actual.contains("/Users/"));
    assert!(!actual.contains("/private/tmp/"));
    assert!(!actual.contains("af-core@"));

    let check_ok = run_notices_bin(
        &[
            "gen-third-party-notices",
            "--check",
            &format!("--app-root={}", app_dir.display()),
            &format!("--agentflow-dir={}", core_dir.display()),
            &format!("--out={}", default_out.display()),
        ],
        tmp.path(),
        &stub_bin,
        None,
    );
    assert!(
        check_ok.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&check_ok.stderr)
    );

    fs::write(&default_out, format!("{actual}extra\n")).expect("mutate notices");
    let check_drift = run_notices_bin(
        &["gen-third-party-notices", "--check"],
        &app_dir,
        &stub_bin,
        Some(&core_dir),
    );
    assert_eq!(check_drift.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&check_drift.stderr)
            .contains("THIRD_PARTY_NOTICES.txt is out of date")
    );

    fs::remove_file(&default_out).expect("delete notices");
    let check_missing = run_notices_bin(
        &["gen-third-party-notices", "--check"],
        &desk_dir,
        &stub_bin,
        None,
    );
    assert_eq!(check_missing.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&check_missing.stderr).contains("Missing notices file"));
}

#[cfg(unix)]
#[test]
fn cli_discovers_agentflow_via_git_common_dir_in_worktree() {
    let tmp = TempDir::new("worktree-discovery");
    let worktree_app = tmp.path().join("isolated-wt").join("app");
    let main_git_dir = tmp.path().join("workspace").join("desk").join(".git");
    let core_dir = tmp.path().join("workspace").join("agentFlow");
    let stub_bin = tmp.path().join("stub-bin");
    fs::create_dir_all(&worktree_app).expect("mkdir worktree_app");
    fs::create_dir_all(&main_git_dir).expect("mkdir main_git_dir");
    fs::create_dir_all(&core_dir).expect("mkdir core_dir");
    fs::create_dir_all(&stub_bin).expect("mkdir stub_bin");

    fs::write(
        worktree_app.join("LICENSE"),
        "MIT\nCopyright (c) 2026 Leon van Zyl\n",
    )
    .expect("write app LICENSE");
    fs::write(core_dir.join("LICENSE"), "MIT\nCopyright (c) 2026 조남두\n")
        .expect("write core LICENSE");
    fs::write(core_dir.join("Cargo.toml"), "[workspace]\n").expect("write Cargo.toml");

    write_executable(
        &stub_bin.join("git"),
        &format!("#!/bin/sh\necho \"{}\"\n", main_git_dir.display()),
    );
    write_executable(&stub_bin.join("pnpm"), "#!/bin/sh\necho '{}'\n");
    write_executable(
        &stub_bin.join("cargo"),
        "#!/bin/sh\necho '{\"packages\":[{\"name\":\"itoa\",\"version\":\"1.0.18\",\"license\":\"MIT OR Apache-2.0\",\"source\":\"registry+x\"}]}'\n",
    );

    let out_file = tmp.path().join("wt-notices.txt");
    let run = run_notices_bin(
        &[
            "gen-third-party-notices",
            "--app-root",
            &worktree_app.display().to_string(),
            "--out",
            &out_file.display().to_string(),
        ],
        tmp.path(),
        &stub_bin,
        None,
    );
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let content = fs::read_to_string(&out_file).expect("read output");
    assert!(content.contains("- itoa@1.0.18 (MIT OR Apache-2.0)"));
}

#[cfg(unix)]
#[test]
fn cli_reports_errors_and_usage_with_expected_exit_codes() {
    let tmp = TempDir::new("cli-errors");
    let stub_bin = tmp.path().join("stub-bin");
    fs::create_dir_all(&stub_bin).expect("mkdir stub_bin");

    let help_root = run_notices_bin(&["--help"], tmp.path(), &stub_bin, None);
    assert_eq!(help_root.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help_root.stdout).contains("gen-third-party-notices"));

    let help_sub = run_notices_bin(
        &["gen-third-party-notices", "--help"],
        tmp.path(),
        &stub_bin,
        None,
    );
    assert_eq!(help_sub.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&help_sub.stdout).contains("--agentflow-dir"));

    let no_sub = run_notices_bin(&[], tmp.path(), &stub_bin, None);
    assert_eq!(no_sub.status.code(), Some(2));

    let bad_sub = run_notices_bin(&["unknown-cmd"], tmp.path(), &stub_bin, None);
    assert_eq!(bad_sub.status.code(), Some(2));

    let bad_flag = run_notices_bin(
        &["gen-third-party-notices", "--bogus"],
        tmp.path(),
        &stub_bin,
        None,
    );
    assert_eq!(bad_flag.status.code(), Some(2));

    let empty_app = tmp.path().join("app");
    fs::create_dir_all(&empty_app).expect("mkdir empty_app");
    write_executable(&stub_bin.join("git"), "#!/bin/sh\nexit 1\n");
    let missing_core = run_notices_bin(
        &[
            "gen-third-party-notices",
            "--app-root",
            &empty_app.display().to_string(),
        ],
        tmp.path(),
        &stub_bin,
        None,
    );
    assert_eq!(missing_core.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&missing_core.stderr)
            .contains("Could not locate agentFlow checkout")
    );

    let core_dir = tmp.path().join("agentFlow");
    fs::create_dir_all(&core_dir).expect("mkdir core");
    fs::write(empty_app.join("LICENSE"), "MIT\n").expect("write app LICENSE");
    fs::write(core_dir.join("LICENSE"), "MIT\n").expect("write core LICENSE");
    fs::write(core_dir.join("Cargo.toml"), "[workspace]\n").expect("write Cargo.toml");
    write_executable(
        &stub_bin.join("pnpm"),
        "#!/bin/sh\necho 'boom' >&2\nexit 1\n",
    );
    let pnpm_fail = run_notices_bin(
        &[
            "gen-third-party-notices",
            "--app-root",
            &empty_app.display().to_string(),
            "--agentflow-dir",
            &core_dir.display().to_string(),
        ],
        tmp.path(),
        &stub_bin,
        None,
    );
    assert_eq!(pnpm_fail.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&pnpm_fail.stderr).contains("boom"));

    let non_utf8 = Command::new(env!("CARGO_BIN_EXE_af-desk-tools"))
        .arg(OsStr::from_bytes(&[0xff]))
        .output()
        .expect("execute with non-utf8 arg");
    assert_eq!(non_utf8.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&non_utf8.stderr).contains("UTF-8"));
}

#[cfg(unix)]
struct AppFixture {
    tmp: TempDir,
    repo: PathBuf,
    app: PathBuf,
    stub_bin: PathBuf,
}

#[cfg(unix)]
fn write_file(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("parent dir")).expect("mkdir parent");
    fs::write(path, content).expect("write fixture file");
}

#[cfg(unix)]
fn license_text(holder: &str) -> String {
    format!("MIT License\n\nCopyright (c) {holder}\n\nPermission is hereby granted.\n")
}

#[cfg(unix)]
fn cargo_fixture(
    registry: &Path,
    binary: &str,
    name: &str,
    license: Option<&str>,
    files: &[(&str, &str)],
) -> String {
    let source_dir = registry.join(format!("{name}-1.0.0"));
    fs::create_dir_all(&source_dir).expect("mkdir crate source");
    for (file, content) in files {
        write_file(&source_dir.join(file), content);
    }
    let external = |id: &str, name: &str, license: Option<&str>| {
        json!({
            "id": id,
            "name": name,
            "version": "1.0.0",
            "license": license,
            "license_file": null,
            "source": "registry+x",
            "manifest_path": registry.join(format!("{name}-1.0.0")).join("Cargo.toml"),
            "targets": [],
        })
    };
    let member = |id: &str, binary: &str| {
        json!({
            "id": id,
            "name": id,
            "version": "0.1.0",
            "source": null,
            "targets": [{"name": binary, "kind": ["bin"]}],
        })
    };
    let edge = |pkg: &str, kind: Option<&str>| json!({"pkg": pkg, "dep_kinds": [{"kind": kind}]});
    json!({
        "workspace_members": ["root", "lint-tool"],
        "packages": [
            member("root", binary),
            member("lint-tool", "af-lint-only"),
            external("shipped", name, license),
            external("dev", &format!("{name}-test-only"), None),
            external("build", &format!("{name}-build-only"), None),
            external("lint", &format!("{name}-lint-only"), None),
        ],
        "resolve": {"nodes": [
            {"id": "root", "deps": [
                edge("shipped", None),
                edge("dev", Some("dev")),
                edge("build", Some("build")),
            ]},
            {"id": "lint-tool", "deps": [edge("lint", None)]},
            {"id": "shipped", "deps": []},
            {"id": "dev", "deps": []},
            {"id": "build", "deps": []},
            {"id": "lint", "deps": []},
        ]},
    })
    .to_string()
}

#[cfg(unix)]
fn write_npm_fixture(root: &Path) {
    let parts: [(&str, Option<String>); 8] = [
        ("web-part", Some(license_text("2020 Same Author"))),
        (
            "web-twin",
            Some(license_text("2020 Same Author").replace('\n', "\r\n")),
        ),
        ("bare-part", None),
        ("css-kit", Some(license_text("2019 Css Author"))),
        ("vite", Some(license_text("2018 Bundler Author"))),
        ("rolldown", Some(license_text("2017 Runtime Author"))),
        ("test-runner", None),
        ("@types/thing", None),
    ];
    let listed = parts
        .iter()
        .map(|(name, text)| {
            let dir = root.join("node_modules").join(name);
            fs::create_dir_all(&dir).expect("mkdir package");
            if let Some(text) = text {
                write_file(&dir.join("LICENSE"), text);
            }
            json!({"name": name, "versions": ["1.0.0"], "paths": [dir], "license": "MIT"})
        })
        .collect::<Vec<_>>();
    let dev_only = ["css-kit", "vite", "rolldown", "test-runner"];
    let prod = listed
        .iter()
        .filter(|entry| !dev_only.iter().any(|name| entry["name"] == *name))
        .collect::<Vec<_>>();
    write_file(&root.join("npm.json"), &json!({"MIT": listed}).to_string());
    write_file(
        &root.join("npm-prod.json"),
        &json!({"MIT": prod}).to_string(),
    );
}

#[cfg(unix)]
fn write_dep_info(repo: &Path, binary: &str, sources: &[&str]) {
    let escape = |path: PathBuf| path.display().to_string().replace(' ', "\\ ");
    let listed = sources
        .iter()
        .map(|source| escape(repo.join(source)))
        .collect::<Vec<_>>()
        .join(" ");
    let content = format!("{}: {listed}\n", escape(repo.join(binary)));
    write_file(&repo.join(format!("{binary}.d")), &content);
}

const SUPPLEMENT_MANIFEST: &str = "experiments/desk-gpui/third-party-licenses/sources.json";
#[cfg(unix)]
const RUST_STD_NOTICES: [&str; 4] = [
    "COPYRIGHT-library.html",
    "licenses/MIT.txt",
    "licenses/Apache-2.0.txt",
    "licenses/Unicode-3.0.txt",
];

#[cfg(unix)]
fn ship_a_crate_without_a_license_file(fixture: &AppFixture) {
    write_file(
        &fixture.tmp.path().join("gpui.json"),
        &cargo_fixture(
            &fixture.tmp.path().join("registry"),
            "desk-gpui",
            "bare-crate",
            Some("MIT"),
            &[],
        ),
    );
}

#[cfg(unix)]
fn record_supplement(fixture: &AppFixture, gap: Option<&str>) {
    let mut entry = json!({
        "repository": "https://example.com/bare",
        "commit": "0123456789abcdef0123456789abcdef01234567",
        "files": [{"path": "LICENSE", "text": "texts/bare/LICENSE"}],
    });
    if let Some(gap) = gap {
        entry["gap"] = json!(gap);
    }
    write_file(
        &fixture.repo.join(SUPPLEMENT_MANIFEST),
        &json!({ "cargo:bare-crate@1.0.0": entry }).to_string(),
    );
}

#[cfg(unix)]
fn app_fixture(label: &str) -> AppFixture {
    let tmp = TempDir::new(label);
    let repo = tmp.path().join("repo root");
    let app = tmp.path().join("out dir").join("AgentFlow.app");
    let stub_bin = tmp.path().join("stub-bin");
    fs::create_dir_all(&stub_bin).expect("mkdir stub-bin");

    let sources = [
        (
            "app/LICENSE",
            "MIT License\n\nCopyright (c) 2026 Leon van Zyl\n",
        ),
        ("app/apps/web/public/favicon.svg", "<svg/>"),
        ("app/apps/web/src/assets/brands/Chat.svg", "<svg/>"),
        (
            "app/apps/web/src/assets/brands/credits.json",
            r#"{"Chat":{"owner":"Chat Owner","source":"app/chat.svg","license":"Chat mark terms"}}"#,
        ),
        (
            "app/apps/web/src/marks/logos.tsx",
            "/**\n * Inkwell mark.\n * @license MIT\n * Copyright (c) 2023 Inline Mark Author\n */\nexport const a = <svg data-provider-logo=\"inkwell\" />;\nexport const b = <svg data-provider-logo=\"quill\" />;\n",
        ),
        (
            "app/apps/web/src/marks/credits.json",
            r#"{"quill":{"owner":"Quill Owner","source":"app/logos.tsx","license":"Drawn mark terms"}}"#,
        ),
        (
            "app/apps/web/src/index.css",
            "@import \"css-kit/base.css\";\n@import \"./local.css\";\n",
        ),
        ("design/ui/agentflow/assets/profiles/preset-0.svg", "<svg/>"),
        ("design/ui/agentflow/assets/brands/Maker.png", "png"),
        (
            "design/ui/agentflow/assets/brands/credits.json",
            r#"{"Maker":{"owner":"Maker Inc","source":"https://maker.example","license":"Maker mark terms"}}"#,
        ),
        ("design/ui/agentflow/icons/macos/AgentFlow.icns", "icns"),
        ("experiments/desk-gpui/assets/icons/home.svg", "<svg/>"),
        (
            "native/computer-use-macos/Package.swift",
            "let package = Package(name: \"Helper\")\n",
        ),
        (
            "THIRD_PARTY_NOTICES.md",
            "Copyright (c) 2026 Adapted Work Author\n",
        ),
        (SUPPLEMENT_MANIFEST, "{}"),
    ];
    for (relative, content) in sources {
        write_file(&repo.join(relative), content);
    }
    write_dep_info(
        &repo,
        "experiments/desk-gpui/target/release/desk-gpui",
        &[
            "experiments/desk-gpui/crates/desk-gpui/src/main.rs",
            "experiments/desk-gpui/crates/desk-gpui/src/../../../assets/icons/home.svg",
            "design/ui/agentflow/assets/brands/Maker.png",
            "design/ui/agentflow/assets/profiles/preset-0.svg",
        ],
    );
    write_dep_info(
        &repo,
        "server-rs/target/dist/af-desk-server",
        &["server-rs/crates/af-desk-server/src/main.rs"],
    );

    let core = tmp.path().join("agentFlow");
    write_file(
        &core.join("LICENSE"),
        "MIT License\n\nCopyright (c) 2026 조남두\n",
    );
    write_file(&core.join("Cargo.toml"), "[workspace]\n");

    write_file(
        &app.join("Contents/Info.plist"),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
            "<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n",
            "<plist version=\"1.0\">\n",
            "<dict>\n",
            "  <key>CFBundleShortVersionString</key>\n",
            "  <string>0.7.14</string>\n",
            "  <key>CFBundleVersion</key>\n",
            "  <string>6</string>\n",
            "</dict>\n",
            "</plist>\n",
        ),
    );
    for relative in [
        "Contents/MacOS/desk-gpui",
        "Contents/Resources/bin/af-desk-server",
        "Contents/Resources/bin/af",
        "Contents/Resources/bin/af-dictation",
        "Contents/Resources/web/index.html",
        "Contents/Helpers/AgentFlowComputerUse.app/Contents/MacOS/AgentFlowComputerUse",
    ] {
        write_file(&app.join(relative), "");
    }
    std::os::unix::fs::symlink("af", app.join("Contents/Resources/bin/afx")).expect("link afx");

    let registry = tmp.path().join("registry");
    write_file(
        &tmp.path().join("gpui.json"),
        &cargo_fixture(
            &registry,
            "desk-gpui",
            "gpui-part",
            Some("Apache-2.0"),
            &[
                ("LICENSE-APACHE", &license_text("2021 Gpui Author")),
                ("NOTICE", "Gpui part notice line\n"),
            ],
        ),
    );
    write_file(
        &tmp.path().join("server.json"),
        &cargo_fixture(
            &registry,
            "af-desk-server",
            "server-part",
            Some("MIT"),
            &[("LICENSE", &license_text("2022 Server Author"))],
        ),
    );
    write_file(
        &tmp.path().join("core.json"),
        &cargo_fixture(
            &registry,
            "af",
            "core-part",
            Some("MIT"),
            &[("COPYING", &license_text("2016 Core Author"))],
        ),
    );
    write_npm_fixture(tmp.path());
    write_executable(
        &stub_bin.join("pnpm"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  *--prod*) cat \"{0}/npm-prod.json\" ;;\n  *) cat \"{0}/npm.json\" ;;\nesac\n",
            tmp.path().display()
        ),
    );
    write_executable(
        &stub_bin.join("cargo"),
        &format!(
            "#!/bin/sh\ncase \"$7\" in\n  */desk-gpui/Cargo.toml) cat \"{0}/gpui.json\" ;;\n  */server-rs/Cargo.toml) cat \"{0}/server.json\" ;;\n  */agentFlow/Cargo.toml) cat \"{0}/core.json\" ;;\n  *) echo \"unexpected manifest: $7\" >&2; exit 19 ;;\nesac\n",
            tmp.path().display()
        ),
    );

    for relative in RUST_STD_NOTICES {
        write_file(
            &tmp.path().join("sysroot/share/doc/rust").join(relative),
            &format!("Rust standard library notice {relative}\n"),
        );
    }
    write_executable(
        &stub_bin.join("rustc"),
        &format!("#!/bin/sh\necho \"{}/sysroot\"\n", tmp.path().display()),
    );

    AppFixture {
        tmp,
        repo,
        app,
        stub_bin,
    }
}

#[cfg(unix)]
fn run_add_notices(fixture: &AppFixture) -> Output {
    Command::new("sh")
        .arg(repo_root().join("experiments/desk-gpui/scripts/add-macos-notices.sh"))
        .arg(&fixture.app)
        .arg(env!("CARGO_BIN_EXE_af-desk-tools"))
        .arg(&fixture.repo)
        .arg(fixture.repo.join("app"))
        .current_dir(fixture.tmp.path())
        .env("PATH", path_with_stub_bin(&fixture.stub_bin))
        .env_remove("AGENTFLOW_CORE_DIR")
        .output()
        .expect("execute add-macos-notices.sh")
}

#[cfg(unix)]
fn bundled_notices(fixture: &AppFixture) -> String {
    let run = run_add_notices(fixture);
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    fs::read_to_string(
        fixture
            .app
            .join("Contents/Resources/THIRD_PARTY_NOTICES.txt"),
    )
    .expect("read bundled notices")
}

#[cfg(unix)]
fn assert_refused(fixture: &AppFixture, names: &[&str]) {
    let run = run_add_notices(fixture);
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(!run.status.success(), "stderr: {stderr}");
    for name in names {
        assert!(stderr.contains(name), "missing {name}: {stderr}");
    }
    assert!(
        !fixture
            .app
            .join("Contents/Resources/THIRD_PARTY_NOTICES.txt")
            .exists()
    );
}

#[cfg(unix)]
#[test]
fn mac_app_carries_license_and_notices_built_from_the_shipped_parts() {
    let fixture = app_fixture("app-notices");
    let notices = bundled_notices(&fixture);
    let notices_mode = fs::metadata(
        fixture
            .app
            .join("Contents/Resources/THIRD_PARTY_NOTICES.txt"),
    )
    .expect("stat bundled notices")
    .permissions()
    .mode()
        & 0o777;
    assert_eq!(
        notices_mode, 0o644,
        "unexpected notices mode: {notices_mode:o}"
    );
    assert!(
        notices.starts_with(
            "Nara Third-Party Notices\n==================================\nDistribution version: 0.7.14 (6)\n"
        ),
        "missing version header\n{notices}"
    );
    let license = fs::read_to_string(fixture.app.join("Contents/Resources/LICENSE"))
        .expect("read bundled LICENSE");
    assert!(license.contains("Copyright (c) 2026 Leon van Zyl"));
    for expected in [
        "Copyright (c) 2026 Leon van Zyl",
        "Copyright (c) 2026 조남두",
        "Copyright (c) 2026 Adapted Work Author",
        "Copyright (c) 2023 Inline Mark Author",
        "- web-part@1.0.0 (MIT)",
        "- css-kit@1.0.0 (MIT)",
        "- vite@1.0.0 (MIT)",
        "- gpui-part@1.0.0 (Apache-2.0)",
        "- server-part@1.0.0 (MIT)",
        "- core-part@1.0.0 (MIT)",
        "- experiments/desk-gpui/assets/icons/home.svg (project artwork)",
        "- design/ui/agentflow/icons/macos/AgentFlow.icns (project artwork)",
        "- design/ui/agentflow/assets/profiles/preset-0.svg (project artwork)",
        "- app/apps/web/public/favicon.svg (project artwork)",
        "- design/ui/agentflow/assets/brands/Maker.png (Maker mark terms) - Maker Inc, https://maker.example",
        "- app/apps/web/src/assets/brands/Chat.svg (Chat mark terms) - Chat Owner, app/chat.svg",
        "- app/apps/web/src/marks/logos.tsx#inkwell (license notice in the same file)",
        "- app/apps/web/src/marks/logos.tsx#quill (Drawn mark terms) - Quill Owner, app/logos.tsx",
    ] {
        assert!(notices.contains(expected), "missing {expected}\n{notices}");
    }
    for absent in [
        "test-runner",
        "@types/thing",
        "-test-only",
        "-build-only",
        "-lint-only",
    ] {
        assert!(!notices.contains(absent), "unexpected {absent}\n{notices}");
    }
    assert!(!notices.contains(&fixture.tmp.path().display().to_string()));
}

#[cfg(unix)]
#[test]
fn mac_app_notices_carry_the_license_text_of_every_shipped_part() {
    let fixture = app_fixture("app-notices-texts");
    let notices = bundled_notices(&fixture);
    for holder in [
        "2016 Core Author",
        "2017 Runtime Author",
        "2018 Bundler Author",
        "2019 Css Author",
        "2020 Same Author",
        "2021 Gpui Author",
        "2022 Server Author",
    ] {
        let text = license_text(holder);
        assert!(
            notices.contains(text.trim_end()),
            "missing text of {holder}\n{notices}"
        );
    }
    assert_eq!(notices.matches("Copyright (c) 2020 Same Author").count(), 1);
    for expected in [
        "- npm:web-part@1.0.0 (LICENSE)\n- npm:web-twin@1.0.0 (LICENSE)\n",
        "- cargo:gpui-part@1.0.0 (NOTICE)",
        "Gpui part notice line",
        "Parts Without a License Text File (1)",
        "- npm:bare-part@1.0.0 (MIT)",
    ] {
        assert!(notices.contains(expected), "missing {expected}\n{notices}");
    }
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_and_name_every_part_without_a_known_license() {
    let fixture = app_fixture("app-notices-unknown");
    write_file(
        &fixture.tmp.path().join("gpui.json"),
        &cargo_fixture(
            &fixture.tmp.path().join("registry"),
            "desk-gpui",
            "mystery-crate",
            None,
            &[],
        ),
    );
    for name in ["npm.json", "npm-prod.json"] {
        let path = fixture.tmp.path().join(name);
        let listed = fs::read_to_string(&path).expect("read npm fixture");
        write_file(
            &path,
            &listed.replacen("\"license\":\"MIT\"", "\"license\":\"Unknown\"", 1),
        );
    }
    write_file(
        &fixture
            .repo
            .join("experiments/desk-gpui/assets/Mystery.ttf"),
        "font",
    );
    write_file(
        &fixture
            .repo
            .join("design/ui/agentflow/assets/brands/Stranger.png"),
        "png",
    );
    write_dep_info(
        &fixture.repo,
        "experiments/desk-gpui/target/release/desk-gpui",
        &[
            "experiments/desk-gpui/assets/Mystery.ttf",
            "design/ui/agentflow/assets/brands/Stranger.png",
        ],
    );
    write_file(
        &fixture.repo.join("app/apps/web/src/marks/more.tsx"),
        "export const c = <svg data-provider-logo=\"stranger-mark\" />;\n",
    );
    write_file(&fixture.app.join("Contents/Resources/bin/mystery-tool"), "");
    write_dep_info(
        &fixture.repo,
        "server-rs/target/dist/mystery-tool",
        &["server-rs/crates/mystery-tool/src/main.rs"],
    );

    assert_refused(
        &fixture,
        &[
            "npm:web-part@1.0.0",
            "cargo:mystery-crate@1.0.0",
            "program:mystery-tool",
            "asset:experiments/desk-gpui/assets/Mystery.ttf",
            "asset:design/ui/agentflow/assets/brands/Stranger.png",
            "asset:app/apps/web/src/marks/more.tsx#stranger-mark",
        ],
    );
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_when_a_shipped_part_has_no_source_on_disk() {
    let fixture = app_fixture("app-notices-no-source");
    fs::remove_dir_all(fixture.tmp.path().join("node_modules/web-part")).expect("remove package");
    assert_refused(&fixture, &["npm:web-part@1.0.0"]);
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_when_bundled_af_has_no_source_to_read() {
    let fixture = app_fixture("app-notices-no-core");
    fs::remove_dir_all(fixture.tmp.path().join("agentFlow")).expect("remove agentFlow");
    assert_refused(&fixture, &["cannot bundle: af"]);
}

#[cfg(unix)]
#[test]
fn mac_app_without_web_or_af_lists_only_what_it_ships() {
    let fixture = app_fixture("app-notices-minimal");
    fs::remove_dir_all(fixture.app.join("Contents/Resources/web")).expect("remove web");
    fs::remove_file(fixture.app.join("Contents/Resources/bin/afx")).expect("remove afx");
    fs::remove_file(fixture.app.join("Contents/Resources/bin/af")).expect("remove af");
    fs::remove_dir_all(fixture.tmp.path().join("agentFlow")).expect("remove agentFlow");
    write_executable(&fixture.stub_bin.join("pnpm"), "#!/bin/sh\nexit 1\n");

    let notices = bundled_notices(&fixture);
    assert!(notices.contains("- server-part@1.0.0 (MIT)"));
    assert!(notices.contains("assets/profiles/preset-0.svg (project artwork)"));
    for absent in [
        "JavaScript / Node Packages",
        "agentFlow Core Notice",
        "core-part",
        "web-part",
        "favicon.svg",
        "Inline Mark Author",
    ] {
        assert!(!notices.contains(absent), "unexpected {absent}\n{notices}");
    }
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_on_a_swift_package_dependency() {
    let fixture = app_fixture("app-notices-swift");
    write_file(
        &fixture.repo.join("native/computer-use-macos/Package.swift"),
        ".package(url: \"https://example.com/mystery-swift.git\", from: \"1.0.0\")\n",
    );
    assert_refused(&fixture, &["mystery-swift"]);
}

#[test]
fn every_recorded_license_file_names_its_source_and_exists() {
    let manifest = repo_root().join(SUPPLEMENT_MANIFEST);
    let base = manifest.parent().expect("manifest dir");
    let recorded: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&manifest).expect("read sources.json"))
            .expect("parse sources.json");
    let entries = recorded.as_object().expect("sources.json object");
    assert!(!entries.is_empty());
    let mut referenced = std::collections::BTreeSet::new();
    for (part, entry) in entries {
        assert!(
            part.starts_with("cargo:") || part.starts_with("npm:"),
            "{part}"
        );
        let repository = entry["repository"].as_str().expect("repository");
        assert!(repository.starts_with("https://"), "{part}: {repository}");
        let commit = entry["commit"].as_str().expect("commit");
        assert_eq!(commit.len(), 40, "{part}: {commit}");
        assert!(
            commit.chars().all(|ch| ch.is_ascii_hexdigit()),
            "{part}: {commit}"
        );
        let files = entry["files"].as_array().expect("files");
        assert!(!files.is_empty(), "{part}");
        for file in files {
            assert!(!file["path"].as_str().expect("path").is_empty(), "{part}");
            let text = base.join(file["text"].as_str().expect("text"));
            assert!(
                fs::metadata(&text).is_ok_and(|found| found.len() > 0),
                "{part}: {}",
                text.display()
            );
            referenced.insert(text);
        }
    }

    let mut pending = vec![base.join("texts")];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(&dir).expect("read texts") {
            let path = entry.expect("texts entry").path();
            if path.is_dir() {
                pending.push(path);
            } else {
                assert!(referenced.contains(&path), "unused {}", path.display());
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn mac_app_notices_take_a_missing_license_text_from_the_recorded_repository_file() {
    let fixture = app_fixture("app-notices-supplement");
    ship_a_crate_without_a_license_file(&fixture);
    write_file(
        &fixture
            .tmp
            .path()
            .join("registry/bare-crate-1.0.0/LICENSE-MIT"),
        "../LICENSE-MIT",
    );
    record_supplement(&fixture, None);
    let text = license_text("2015 Bare Author");
    write_file(
        &fixture
            .repo
            .join(SUPPLEMENT_MANIFEST)
            .with_file_name("texts/bare/LICENSE"),
        &text,
    );

    let notices = bundled_notices(&fixture);
    for expected in [
        text.trim_end(),
        "- cargo:bare-crate@1.0.0 (LICENSE from https://example.com/bare at 0123456789)",
    ] {
        assert!(notices.contains(expected), "missing {expected}\n{notices}");
    }
    assert!(
        !notices.contains("- cargo:bare-crate@1.0.0 (MIT)"),
        "{notices}"
    );
}

#[cfg(unix)]
#[test]
fn mac_app_notices_keep_listing_a_part_whose_recorded_file_has_a_gap() {
    let fixture = app_fixture("app-notices-gap");
    ship_a_crate_without_a_license_file(&fixture);
    record_supplement(&fixture, Some("no license text in the original file"));
    write_file(
        &fixture
            .repo
            .join(SUPPLEMENT_MANIFEST)
            .with_file_name("texts/bare/LICENSE"),
        "See the license online.\n",
    );

    let notices = bundled_notices(&fixture);
    for expected in [
        "See the license online.",
        "- cargo:bare-crate@1.0.0 (MIT): no license text in the original file",
    ] {
        assert!(notices.contains(expected), "missing {expected}\n{notices}");
    }
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_when_a_recorded_license_file_is_gone() {
    let fixture = app_fixture("app-notices-supplement-gone");
    ship_a_crate_without_a_license_file(&fixture);
    record_supplement(&fixture, None);
    assert_refused(&fixture, &["cargo:bare-crate@1.0.0"]);
}

#[cfg(unix)]
#[test]
fn mac_app_carries_the_rust_standard_library_notices_or_is_refused() {
    let fixture = app_fixture("app-notices-std");
    bundled_notices(&fixture);
    let shipped = fixture.app.join("Contents/Resources/rust-standard-library");
    for name in [
        "COPYRIGHT-library.html",
        "MIT.txt",
        "Apache-2.0.txt",
        "Unicode-3.0.txt",
    ] {
        assert!(shipped.join(name).is_file(), "missing {name}");
    }

    let refused = app_fixture("app-notices-std-gone");
    fs::remove_file(
        refused
            .tmp
            .path()
            .join("sysroot/share/doc/rust/COPYRIGHT-library.html"),
    )
    .expect("remove std notices");
    assert_refused(&refused, &["Rust standard library"]);
}

#[test]
fn every_image_the_mac_app_takes_from_this_repository_has_a_known_license() {
    let root = repo_root();
    let tmp = TempDir::new("repo-assets");
    let out = tmp.path().join("notices.txt");
    let mut args = vec![
        "gen-third-party-notices".to_string(),
        "--require-licenses".to_string(),
        "--without-web".to_string(),
        "--without-agentflow".to_string(),
        format!("--app-root={}", root.join("app").display()),
        format!("--out={}", out.display()),
        format!("--web-source={}", root.join("app/apps/web/src").display()),
    ];
    for relative in [
        "experiments/desk-gpui/assets",
        "design/ui/agentflow/icons",
        "design/ui/agentflow/assets/brands",
        "design/ui/agentflow/assets/profiles",
        "app/apps/web/public",
        "app/apps/web/src",
    ] {
        let path = root.join(relative).display().to_string();
        args.push(format!("--asset={path}"));
        args.push(format!("--own-assets={path}"));
    }

    let run = Command::new(env!("CARGO_BIN_EXE_af-desk-tools"))
        .args(&args)
        .output()
        .expect("execute af-desk-tools");
    assert!(
        run.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let notices = fs::read_to_string(&out).expect("read notices");
    let drawn = "(Drawn in this repository to identify the service. Not an official asset. Trademark rights retained by its owner. No separate license asserted.)";
    for (mark, owner, source) in [
        (
            "app/apps/web/src/assets/brands/Gmail.svg",
            "Google",
            "app/apps/web/src/assets/brands/Gmail.svg",
        ),
        (
            "app/apps/web/src/assets/brands/Slack.svg",
            "Slack Technologies",
            "app/apps/web/src/assets/brands/Slack.svg",
        ),
        (
            "app/apps/web/src/components/common/provider-logos.tsx#agy",
            "Google",
            "app/apps/web/src/components/common/provider-logos.tsx",
        ),
    ] {
        let line = format!("- {mark} {drawn} - {owner}, {source}");
        assert!(notices.contains(&line), "missing {line}\n{notices}");
    }
}

#[cfg(unix)]
#[test]
fn mac_bundle_script_writes_notices_before_it_signs() {
    let scripts = repo_root().join("experiments/desk-gpui/scripts");
    let bundle =
        fs::read_to_string(scripts.join("bundle-macos-app.sh")).expect("read bundle script");
    let notices_at = bundle
        .find("add-macos-notices.sh")
        .expect("bundle script adds notices");
    let signing_at = bundle
        .find("sign-macos-app.sh")
        .expect("bundle script signs the app");
    assert!(notices_at < signing_at);
    for script in ["bundle-macos-app.sh", "add-macos-notices.sh"] {
        let status = Command::new("sh")
            .arg("-n")
            .arg(scripts.join(script))
            .status()
            .expect("run sh -n");
        assert!(status.success(), "{script} failed sh -n");
    }
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_when_required_server_dep_info_is_missing() {
    let fixture = app_fixture("missing-dep-info");
    let dep_info = fixture.repo.join("server-rs/target/dist/af-desk-server.d");
    fs::remove_file(&dep_info).expect("remove server dep-info");

    let run = run_add_notices(&fixture);
    assert!(!run.status.success(), "missing dep-info must fail");
    let stderr = String::from_utf8_lossy(&run.stderr);
    assert!(
        stderr.contains("af-desk-server") && stderr.contains("target/dist/af-desk-server.d"),
        "stderr: {stderr}"
    );
}

#[cfg(unix)]
#[test]
fn mac_app_notices_fail_without_valid_bundle_version() {
    let missing_plist = app_fixture("missing-plist");
    fs::remove_file(missing_plist.app.join("Contents/Info.plist")).expect("remove Info.plist");
    assert_refused(&missing_plist, &["Info.plist"]);

    let malformed_plist = app_fixture("malformed-plist");
    write_file(
        &malformed_plist.app.join("Contents/Info.plist"),
        "<plist><dict><key>CFBundleShortVersionString</key>",
    );
    assert_refused(&malformed_plist, &["ERROR: invalid Info.plist"]);

    let bad_short = app_fixture("bad-short-version");
    write_file(
        &bad_short.app.join("Contents/Info.plist"),
        concat!(
            "<plist><dict>\n",
            "  <key>CFBundleShortVersionString</key>\n",
            "  <true/>\n",
            "</dict></plist>\n",
        ),
    );
    assert_refused(&bad_short, &["CFBundleShortVersionString"]);

    let bad_build = app_fixture("bad-build-version");
    write_file(
        &bad_build.app.join("Contents/Info.plist"),
        concat!(
            "<plist><dict>\n",
            "  <key>CFBundleShortVersionString</key>\n",
            "  <string>0.7.14</string>\n",
            "  <key>CFBundleVersion</key>\n",
            "  <string>6 bad</string>\n",
            "</dict></plist>\n",
        ),
    );
    assert_refused(&bad_build, &["CFBundleVersion"]);
}
