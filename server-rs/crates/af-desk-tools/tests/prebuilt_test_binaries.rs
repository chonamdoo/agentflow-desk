#![forbid(unsafe_code)]

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_tools::release_audit_gate::{self, AuditOptions};
use af_desk_tools::settings_effect_gate::{self, GateOptions};
use af_desk_tools::test_binaries::{TestBinaries, worktree_tree_hash};

static FIXTURE_SEQ: AtomicU64 = AtomicU64::new(0);

struct Fixture {
    dir: tempfile::TempDir,
    pkg: String,
}

impl Fixture {
    fn path(&self) -> &Path {
        self.dir.path()
    }

    fn crate_rel(&self) -> String {
        format!("server-rs/crates/{}", self.pkg)
    }
}

fn unique_pkg() -> String {
    let seq = FIXTURE_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("sample-crate-{}-{seq}", std::process::id())
}

const PASSING: &str = "#[test]\nfn same() {}\n";
const FAILING: &str = "#[test]\nfn same() { panic!(\"rebuilt from source\"); }\n";

fn write(root: &Path, rel: &str, body: &str) {
    let full = root.join(rel);
    fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
    fs::write(full, body).expect("write fixture file");
}

fn run_in(root: &Path, program: &str, args: &[&str]) -> String {
    let mut cmd = Command::new(program);
    for (name, _) in std::env::vars_os() {
        if name.to_str().is_some_and(|n| n.starts_with("GIT_")) {
            cmd.env_remove(name);
        }
    }
    let out = cmd.args(args).current_dir(root).output().expect("run");
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn runner_script() -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tools/server-tests.sh");
    let source = fs::read_to_string(&path).expect("read the test runner");
    let body: Vec<&str> = source
        .lines()
        .skip_while(|line| *line != "work_tree_hash() (")
        .collect();
    let end = body
        .iter()
        .position(|line| *line == ")")
        .expect("tools/server-tests.sh no longer defines work_tree_hash");
    format!(
        "set -uo pipefail\n{}\nREPO_ROOT=$PWD\nWORK_DIR=$(mktemp -d)\ntrap 'rm -rf \"$WORK_DIR\"' EXIT\nwork_tree_hash\n",
        body[..=end].join("\n")
    )
}

fn runner_tree(root: &Path) -> String {
    run_in(root, "bash", &["-c", &runner_script()])
}

fn commit_all(root: &Path) {
    run_in(root, "git", &["add", "-A"]);
    run_in(
        root,
        "git",
        &[
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@example.com",
            "commit",
            "-qm",
            "base",
        ],
    );
}

fn load(list: &OsStr, root: &Path) -> Result<TestBinaries, String> {
    TestBinaries::load(list, Some(OsStr::new(&runner_tree(root))), root)
}

fn fixture(lib: &str, merged: &str, standalone: &str, cases: &[(&str, &str)]) -> Fixture {
    fixture_with_pkg(&unique_pkg(), lib, merged, standalone, cases)
}

fn fixture_with_pkg(
    pkg: &str,
    lib: &str,
    merged: &str,
    standalone: &str,
    cases: &[(&str, &str)],
) -> Fixture {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    let crate_rel = format!("server-rs/crates/{pkg}");
    run_in(root, "git", &["init", "-q"]);
    write(
        root,
        ".gitignore",
        "target/\nlisted-*\n*.binaries.json\nbroken.json\n",
    );
    write(
        root,
        "server-rs/Cargo.toml",
        &format!("[workspace]\nresolver = \"2\"\nmembers = [\"crates/{pkg}\"]\n"),
    );
    write(
        root,
        "server-rs/Cargo.lock",
        &format!("version = 4\n\n[[package]]\nname = \"{pkg}\"\nversion = \"0.1.0\"\n"),
    );
    write(
        root,
        &format!("{crate_rel}/Cargo.toml"),
        &format!(
            "[package]\nname = \"{pkg}\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n"
        ),
    );
    write(
        root,
        &format!("{crate_rel}/src/lib.rs"),
        &format!("pub fn apply() {{}}\n{lib}"),
    );
    write(root, &format!("{crate_rel}/src/main.rs"), "fn main() {}\n");
    write(root, &format!("{crate_rel}/tests/foo.rs"), merged);
    write(root, &format!("{crate_rel}/tests/bar.rs"), standalone);
    write(
        root,
        &format!("{crate_rel}/tests/suite/all.rs"),
        "#[path = \"../foo.rs\"]\nmod foo;\n",
    );
    let keys: String = (0..cases.len())
        .map(|i| format!("\"k{i}\": true,"))
        .collect();
    write(
        root,
        settings_effect_gate::DEFAULT_SETTINGS_SOURCE_PATH,
        &format!("pub fn default_settings_json() {{ json!({{ {keys} }}) }}\n"),
    );
    let entries: Vec<serde_json::Value> = cases
        .iter()
        .enumerate()
        .map(|(i, (target, test_id))| {
            let lib_case = *target == "lib";
            let mut entry = serde_json::json!({
                "key": format!("k{i}"),
                "status": "verified",
                "consumerPath": format!("{crate_rel}/src/lib.rs"),
                "consumerSymbol": "apply",
                "behaviorRunner": "cargo",
                "behaviorPackage": pkg,
                "behaviorTargetKind": if lib_case { "lib" } else { "test" },
                "behaviorTestPath": if lib_case {
                    format!("{crate_rel}/src/lib.rs")
                } else {
                    format!("{crate_rel}/tests/{target}.rs")
                },
                "behaviorTestId": test_id
            });
            if !lib_case {
                entry["behaviorTargetName"] = serde_json::json!(target);
            }
            entry
        })
        .collect();
    let registry = serde_json::json!({
        "schemaSource": settings_effect_gate::DEFAULT_SETTINGS_SOURCE_PATH,
        "schemaFunction": "default_settings_json",
        "entries": entries
    });
    write(
        root,
        settings_effect_gate::REGISTRY_PATH,
        &registry.to_string(),
    );
    write(root, settings_effect_gate::PENDING_PATH, "");
    Fixture {
        dir,
        pkg: pkg.to_string(),
    }
}

fn build_binary_list(fixture: &Fixture) -> (PathBuf, serde_json::Value) {
    let root = fs::canonicalize(fixture.path()).expect("canonical root");
    let pkg = &fixture.pkg;
    let mut cargo = Command::new("cargo");
    for (name, _) in std::env::vars_os() {
        if name
            .to_str()
            .is_some_and(|n| n.starts_with("CARGO_MANIFEST_") || n.starts_with("CARGO_PKG_"))
        {
            cargo.env_remove(name);
        }
    }
    let out = cargo
        .args(["test", "--locked", "--no-run", "--message-format=json"])
        .args(["-p", pkg, "--lib", "--test", "all", "--test", "bar"])
        .arg("--manifest-path")
        .arg(root.join("server-rs/Cargo.toml"))
        .output()
        .expect("run cargo");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let crate_dir = root.join(fixture.crate_rel());
    let package_id = format!("path+file://{}#0.1.0", crate_dir.display());
    let mut binaries = serde_json::Map::new();
    let mut bin_exe = PathBuf::new();
    for message in String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
    {
        let Some(executable) = message["executable"].as_str() else {
            continue;
        };
        let kind = message["target"]["kind"][0].as_str().expect("kind");
        let name = message["target"]["name"].as_str().expect("name");
        if kind == "bin" {
            bin_exe = PathBuf::from(executable);
            continue;
        }
        let id = if kind == "lib" {
            pkg.clone()
        } else {
            format!("{pkg}::{name}")
        };
        let copy = root.join(format!("listed-{kind}-{name}"));
        fs::copy(executable, &copy).expect("copy test binary");
        binaries.insert(
            id.clone(),
            serde_json::json!({
                "binary-id": id,
                "binary-name": name,
                "package-id": package_id,
                "kind": kind,
                "binary-path": copy,
                "build-platform": "target"
            }),
        );
    }
    assert_eq!(binaries.len(), 3, "{binaries:?}");
    let list = serde_json::json!({
        "rust-build-meta": {
            "target-directory": bin_exe.parent().and_then(Path::parent).expect("target dir"),
            "base-output-directories": ["debug"],
            "linked-paths": [],
            "build-script-out-dirs": {},
            "non-test-binaries": {
                package_id: [{"name": pkg, "kind": "bin-exe", "path": format!("debug/{pkg}")}]
            },
            "platforms": {"host": {"libdir": {"status": "unavailable"}}}
        },
        "rust-binaries": binaries
    });
    let path = root.join("sample.binaries.json");
    fs::write(&path, list.to_string()).expect("write binary list");
    (path, list)
}

fn gate(root: &Path, list: Option<&TestBinaries>) -> settings_effect_gate::GateReport {
    settings_effect_gate::check_repo_with_test_binaries(root, &GateOptions::default(), list)
}

#[test]
fn listed_binaries_run_without_cargo() {
    let dir = fixture(
        "#[cfg(test)]\nmod tests {\n    #[test]\n    fn same() {}\n}\n",
        PASSING,
        PASSING,
        &[("lib", "tests::same"), ("foo", "same"), ("bar", "same")],
    );
    let (list, _) = build_binary_list(&dir);
    let binaries = load(list.as_os_str(), dir.path()).expect("load list");
    write(dir.path(), "server-rs/Cargo.toml", "not a manifest");

    let without = gate(dir.path(), None);
    assert_eq!(without.errors.len(), 3, "{:?}", without.errors);
    let with = gate(dir.path(), Some(&binaries));
    assert!(with.ok, "errors: {:?}", with.errors);
    assert_eq!(with.executed_rust_tests, 3);
}

#[test]
fn listed_binaries_judge_every_test_like_cargo_does() {
    let pkg = unique_pkg();
    let tests = format!(
        r#"
#[test]
fn passes() {{}}

#[test]
fn fails() {{ panic!("expected boom"); }}

#[test]
#[ignore]
fn skipped() {{}}

#[test]
fn cargo_environment() {{
    let var = |name| std::env::var(name).ok();
    assert_eq!(var("CARGO_MANIFEST_DIR").as_deref(), Some(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(var("CARGO_PKG_NAME").as_deref(), Some(env!("CARGO_PKG_NAME")));
    assert_eq!(var("CARGO_PKG_VERSION").as_deref(), Some(env!("CARGO_PKG_VERSION")));
    assert_eq!(var("CARGO_PKG_VERSION_MINOR").as_deref(), Some(env!("CARGO_PKG_VERSION_MINOR")));
    assert_eq!(std::env::current_dir().expect("cwd"), std::path::Path::new(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(var("CARGO_MANIFEST_PATH"), var("CARGO_MANIFEST_DIR").map(|dir| format!("{{dir}}/Cargo.toml")));
    assert_eq!(var("CARGO_BIN_EXE_{pkg}").as_deref(), Some(env!("CARGO_BIN_EXE_{pkg}")));
    assert!(var("CARGO").is_some());
}}
"#
    );
    let mut cases = Vec::new();
    for target in ["foo", "bar"] {
        for test_id in ["passes", "fails", "skipped", "absent", "cargo_environment"] {
            cases.push((target, test_id));
        }
    }
    let dir = fixture_with_pkg(&pkg, "", &tests, &tests, &cases);

    let cargo = gate(dir.path(), None);
    let (list, _) = build_binary_list(&dir);
    let binaries = load(list.as_os_str(), dir.path()).expect("load list");
    let listed = gate(dir.path(), Some(&binaries));

    let heads = |errors: &[String]| {
        errors
            .iter()
            .map(|e| e.split(" failed: ").next().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    let expected: Vec<String> = [
        (1, "fails"),
        (2, "skipped"),
        (3, "absent"),
        (6, "fails"),
        (7, "skipped"),
        (8, "absent"),
    ]
    .iter()
    .map(|(key, test_id)| format!("key `k{key}` test `{test_id}`"))
    .collect();
    assert_eq!(heads(&cargo.errors), expected, "{:?}", cargo.errors);
    assert_eq!(heads(&listed.errors), expected, "{:?}", listed.errors);
    for (from_cargo, from_list) in cargo.errors.iter().zip(&listed.errors) {
        if from_cargo.contains("test `fails`") {
            assert!(from_cargo.contains("cargo exited"), "{from_cargo}");
            assert!(from_list.contains("test binary exited"), "{from_list}");
            assert!(from_list.contains("thread 'fails'"), "{from_list}");
            assert!(from_list.contains("expected boom"), "{from_list}");
        } else {
            assert_eq!(from_cargo, from_list);
        }
    }
}

#[test]
fn broken_binary_lists_are_errors_instead_of_cargo_runs() {
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let (path, list) = build_binary_list(&dir);
    let refused = |value: &OsStr| load(value, dir.path()).expect_err("broken list");

    let absent = dir.path().join("absent.json");
    assert!(refused(absent.as_os_str()).contains("read test binary list"));
    assert!(refused(OsStr::new("")).contains("read test binary list"));
    let mut trailing = path.clone().into_os_string();
    trailing.push(":");
    assert!(refused(&trailing).contains("read test binary list"));
    let mut twice = path.clone().into_os_string();
    twice.push(":");
    twice.push(&path);
    assert!(refused(&twice).contains("is listed twice"));

    let broken = dir.path().join("broken.json");
    fs::write(&broken, "{").expect("write broken list");
    assert!(refused(broken.as_os_str()).contains("parse failed"));
    let mut missing = list.clone();
    missing["rust-binaries"][format!("{}::all", dir.pkg)]["binary-path"] =
        serde_json::json!(dir.path().join("gone"));
    fs::write(&broken, missing.to_string()).expect("write list without executable");
    assert!(refused(broken.as_os_str()).contains("missing executable"));

    let other = fixture_with_pkg(&dir.pkg, "", PASSING, PASSING, &[("foo", "same")]);
    let binaries = load(path.as_os_str(), dir.path()).expect("load list");
    let report = gate(other.path(), Some(&binaries));
    let [error] = report.errors.as_slice() else {
        panic!("expected one error, got {:?}", report.errors);
    };
    assert!(error.contains("was built from"), "{error}");
}

#[test]
fn gate_commands_ignore_the_test_binary_list_and_rebuild_with_cargo() {
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let root = dir.path();
    let crate_rel = dir.crate_rel();
    write(
        root,
        release_audit_gate::AUDIT_MANIFEST_PATH,
        &format!(
            r#"{{
  "schemaVersion": 1,
  "g1PendingPath": null,
  "journeyTests": [
    {{
      "package": "{}",
      "targetName": "bar",
      "testPath": "{crate_rel}/tests/bar.rs",
      "testId": "same"
    }}
  ],
  "nonWorksItems": []
}}"#,
            dir.pkg
        ),
    );
    write(root, release_audit_gate::PENDING_PATH, "");
    let (list, _) = build_binary_list(&dir);
    let built_tree = runner_tree(root);
    let binaries = load(list.as_os_str(), root).expect("load list");
    write(root, &format!("{crate_rel}/tests/foo.rs"), FAILING);
    write(root, &format!("{crate_rel}/tests/bar.rs"), FAILING);

    let stale = release_audit_gate::check_repo_with_test_binaries(
        root,
        &AuditOptions::default(),
        Some(&binaries),
    );
    assert!(stale.g3_ok && stale.g4_ok, "{:?}", stale.errors);

    for command in ["settings-effect-gate", "release-audit-gate"] {
        let out = Command::new(env!("CARGO_BIN_EXE_af-desk-tools"))
            .args([command, "--json", "--repo-root"])
            .arg(root)
            .env("AFDESK_TEST_BINARIES", &list)
            .env("AFDESK_TEST_BINARIES_TREE", &built_tree)
            .output()
            .expect("run gate command");
        assert_eq!(out.status.code(), Some(1), "{command}");
        let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json report");
        let errors = report["errors"].to_string();
        assert!(
            errors.contains("rebuilt from source"),
            "{command}: {errors}"
        );
        if command == "release-audit-gate" {
            assert_eq!(report["g3Ok"], false);
            assert_eq!(report["g4Ok"], false);
            assert!(errors.contains("journey `bar`"), "{errors}");
        }
    }
}

#[test]
fn listed_binaries_are_refused_once_the_source_tree_differs() {
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let root = dir.path();
    let (list, _) = build_binary_list(&dir);
    let built = runner_tree(root);
    let judge = || TestBinaries::load(list.as_os_str(), Some(OsStr::new(&built)), root);
    let refused_as_stale = || {
        let error = judge().expect_err("stale list");
        assert!(error.contains("built from another source tree"), "{error}");
        assert!(error.contains(&built), "{error}");
        assert!(error.contains(&runner_tree(root)), "{error}");
    };
    judge().expect("same tree");

    let crate_rel = dir.crate_rel();
    write(root, &format!("{crate_rel}/tests/foo.rs"), FAILING);
    refused_as_stale();
    write(root, &format!("{crate_rel}/tests/foo.rs"), PASSING);
    judge().expect("restored tree");

    write(root, &format!("{crate_rel}/src/added.rs"), "");
    refused_as_stale();
    fs::remove_file(root.join(format!("{crate_rel}/src/added.rs"))).expect("remove");
    judge().expect("restored tree");

    write(root, "server-rs/target/ignored-output", "not source");
    judge().expect("ignored files are not source");
}

#[test]
fn a_missing_or_malformed_tree_hash_is_refused() {
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let root = dir.path();
    let (list, _) = build_binary_list(&dir);
    let current = runner_tree(root);
    let upper = current.to_uppercase();
    for (given, shown, reason) in [
        (None, "unset", "no source tree hash"),
        (Some(""), "", "not 40 lowercase hex"),
        (Some("abc123"), "abc123", "not 40 lowercase hex"),
        (Some(upper.as_str()), upper.as_str(), "not 40 lowercase hex"),
    ] {
        let error =
            TestBinaries::load(list.as_os_str(), given.map(OsStr::new), root).expect_err("refused");
        assert!(error.contains(reason), "{error}");
        assert!(error.contains(&format!("built from `{shown}`")), "{error}");
        assert!(error.contains(&current), "{error}");
    }
}

#[test]
fn hashing_the_worktree_leaves_the_real_index_and_objects_alone() {
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let root = dir.path();
    commit_all(root);
    let committed = run_in(root, "git", &["rev-parse", "HEAD^{tree}"]);
    assert_eq!(worktree_tree_hash(root).expect("clean tree"), committed);

    write(root, &format!("{}/tests/foo.rs", dir.crate_rel()), FAILING);
    write(root, "untracked.txt", "new");
    let index = fs::read(root.join(".git/index")).expect("index");
    let objects = run_in(root, "git", &["count-objects", "-v"]);
    let changed = worktree_tree_hash(root).expect("changed tree");
    assert_ne!(changed, committed);
    assert_eq!(fs::read(root.join(".git/index")).expect("index"), index);
    assert_eq!(run_in(root, "git", &["count-objects", "-v"]), objects);
    assert_eq!(changed, runner_tree(root));
}

#[test]
fn the_runner_and_the_reader_compute_the_same_tree() {
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let root = dir.path();
    let kept = "server-rs/target/tracked-though-ignored";
    write(root, kept, "one");
    run_in(root, "git", &["add", "-f", kept]);
    commit_all(root);
    let committed = run_in(root, "git", &["rev-parse", "HEAD^{tree}"]);
    let elsewhere = tempfile::tempdir().expect("temp dir");
    let linked = elsewhere.path().join("linked");
    let linked_arg = linked.to_str().expect("utf-8 path");
    run_in(
        root,
        "git",
        &["worktree", "add", "-q", "--detach", linked_arg],
    );

    for tree_root in [root, linked.as_path()] {
        let both = || {
            let read = worktree_tree_hash(tree_root).expect("tree");
            assert_eq!(read, runner_tree(tree_root));
            read
        };
        assert_eq!(both(), committed);
        write(
            tree_root,
            &format!("{}/tests/foo.rs", dir.crate_rel()),
            FAILING,
        );
        let edited = both();
        assert_ne!(edited, committed);
        write(tree_root, &format!("{}/src/added.rs", dir.crate_rel()), "");
        let added = both();
        assert_ne!(added, edited);
        write(tree_root, kept, "two");
        assert_ne!(both(), added);
    }
}

#[test]
fn a_same_size_edit_right_after_staging_still_changes_the_tree_hash() {
    let dir = tempfile::tempdir().expect("temp dir");
    let root = dir.path();
    run_in(root, "git", &["init", "-q"]);
    write(root, "value", "aaaa");
    run_in(root, "git", &["add", "value"]);
    let staged = run_in(root, "git", &["write-tree"]);
    write(root, "value", "bbbb");
    std::thread::sleep(std::time::Duration::from_millis(1100));
    assert_ne!(worktree_tree_hash(root).expect("tree"), staged);
}

#[test]
fn outside_git_variables_do_not_change_the_tree_hash() {
    const PROBE: &str = "AFDESK_TREE_PROBE";
    if let Some(root) = std::env::var_os(PROBE) {
        let tree = worktree_tree_hash(Path::new(&root)).expect("tree");
        println!("probed {tree}");
        return;
    }
    let dir = fixture("", PASSING, PASSING, &[("foo", "same")]);
    let out = Command::new(std::env::current_exe().expect("test binary"))
        .args([
            "--exact",
            "outside_git_variables_do_not_change_the_tree_hash",
            "--nocapture",
        ])
        .env(PROBE, dir.path())
        .env("GIT_DIR", "/nonexistent/git")
        .env("GIT_WORK_TREE", "/nonexistent/tree")
        .env("GIT_INDEX_FILE", "/nonexistent/index")
        .env("GIT_OBJECT_DIRECTORY", "/nonexistent/objects")
        .env("GIT_CONFIG_PARAMETERS", "not parameters")
        .output()
        .expect("probe");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(out.status.success(), "{stdout}");
    let expected = format!("probed {}", runner_tree(dir.path()));
    assert!(stdout.contains(&expected), "{stdout}");
}
