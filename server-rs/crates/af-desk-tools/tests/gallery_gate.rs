use sha2::{Digest, Sha256};
use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static SEQ: AtomicU64 = AtomicU64::new(0);

const LOCK_WITH_GPUI: &str = r#"[[package]]
name = "gpui"
version = "0.2.2"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "0000000000000000000000000000000000000000000000000000000000000000"
"#;

const APPLY_OBSERVE_STUB: &str = r#"#!/bin/sh
set -eu
mkdir -p "$1"
if [ -n "${AF_GALLERY_APPLY_LOG:-}" ]; then
  printf '%s\n' "$1" >> "$AF_GALLERY_APPLY_LOG"
fi
printf '%s\n' "$1"
"#;

const CARGO_STUB: &str = r#"#!/bin/sh
set -eu
MANIFEST=""
TARGET_DIR=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --manifest-path)
      MANIFEST=$2
      shift 2
      ;;
    --target-dir)
      TARGET_DIR=$2
      shift 2
      ;;
    *)
      shift
      ;;
  esac
done
[ -n "$MANIFEST" ] && [ -n "$TARGET_DIR" ]
MANIFEST_DIR=$(dirname -- "$MANIFEST")
MARKER="unknown"
if [ -f "$MANIFEST_DIR/marker.txt" ]; then
  MARKER=$(cat "$MANIFEST_DIR/marker.txt")
fi
if [ -n "${AF_GALLERY_BUILD_LOG:-}" ]; then
  printf '%s|%s|%s\n' "$MANIFEST_DIR" "$TARGET_DIR" "$MARKER" >> "$AF_GALLERY_BUILD_LOG"
fi
if [ -n "${AF_GALLERY_REAL_CARGO:-}" ]; then
  META_JSON=$("$AF_GALLERY_REAL_CARGO" metadata --no-deps --offline --format-version 1 --manifest-path "$MANIFEST")
  if [ -n "${AF_GALLERY_META_LOG:-}" ]; then
    printf '%s\n' "$META_JSON" | tr -d '\n' >> "$AF_GALLERY_META_LOG"
    printf '\n' >> "$AF_GALLERY_META_LOG"
  fi
fi
COPY_LOCK="$MANIFEST_DIR/Cargo.lock"
printf '[[package]]\nname = "gpui"\nversion = "0.2.2"\n' > "$COPY_LOCK"
mkdir -p "$TARGET_DIR/debug"
cat > "$TARGET_DIR/debug/desk-gpui" <<EOF
#!/bin/sh
AF_GALLERY_BUILT_MARKER="$MARKER" exec "$AF_GALLERY_STUB_BIN" "\$@"
EOF
chmod +x "$TARGET_DIR/debug/desk-gpui"
"#;

const UNAME_STUB: &str = r#"#!/bin/sh
if [ "${1:-}" = "-s" ] && [ "$#" -eq 1 ]; then
  echo Darwin
  exit 0
fi
exec "$AF_GALLERY_REAL_UNAME" "$@"
"#;

const SW_VERS_STUB: &str = r#"#!/bin/sh
echo test-macos
"#;

const SHASUM_FALLBACK_STUB: &str = r#"#!/bin/sh
if [ "${1:-}" = "-a" ] && [ "${2:-}" = "256" ]; then
  shift 2
  exec sha256sum "$@"
fi
exit 2
"#;

const DESK_GPUI_STUB: &str = r#"#!/bin/sh
set -eu
if [ "${1:-}" != "--gallery" ]; then
  exit 2
fi
CMD=${2:-}
shift 2
case "$CMD" in
  static)
    echo "gallery static: render_files=1 registered=1 pending=0 violations=0"
    exit 0
    ;;
  selftest)
    echo "gallery selftest: rules=3 planted=3 detected=3 clean=3 failed=0"
    exit 0
    ;;
  check)
    ONLY_ARG=""
    JSON_PATH=""
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "--json" ] && [ "$#" -ge 2 ]; then
        JSON_PATH=$2
        shift 2
      elif [ "$1" = "--only" ] && [ "$#" -ge 2 ]; then
        ONLY_ARG=$2
        shift 2
      else
        shift
      fi
    done
    OUT_DIR=$(dirname -- "$JSON_PATH")
    BASE=$(basename -- "$JSON_PATH")
    if [ -n "${AF_GALLERY_CHECK_LOG:-}" ]; then
      printf '%s|%s|%s\n' "${AF_GALLERY_BUILT_MARKER:-}" "$ONLY_ARG" "$BASE" >> "$AF_GALLERY_CHECK_LOG"
    fi
    if [ -n "${AF_GALLERY_OBSERVE_LOG:-}" ] && [ "$BASE" = "tree-1.json" ]; then
      printf 'tree1=%s tree2=%s check2=%s\n' \
        "$([ -e "$OUT_DIR/tree-1.json" ] && echo present || echo absent)" \
        "$([ -e "$OUT_DIR/tree-2.json" ] && echo present || echo absent)" \
        "$([ -e "$OUT_DIR/check-2.log" ] && echo present || echo absent)" \
        > "$AF_GALLERY_OBSERVE_LOG"
    fi
    if [ "${AF_GALLERY_BUILT_MARKER:-}" = "base" ]; then
      if [ -n "$JSON_PATH" ]; then
        printf '%s\n' "${AF_GALLERY_BASE_JSON:-$AF_GALLERY_FRESH_JSON}" > "$JSON_PATH"
      fi
      echo "gallery check: items=1 rendered=1 entries=1 screens=1/6 viewports=1 themes=1 reduced=0 failed=0 render_ms=1 process_ms=1 scale=2"
      exit 0
    fi
    if [ "${AF_GALLERY_WRITE_MODE:-both}" = "run2-silent-exit" ] && [ "$BASE" = "tree-2.json" ]; then
      exit 0
    fi
    SHOULD_WRITE=1
    case "${AF_GALLERY_WRITE_MODE:-both}" in
      both) SHOULD_WRITE=1 ;;
      none) SHOULD_WRITE=0 ;;
      only-run-1) [ "$BASE" = "tree-1.json" ] || SHOULD_WRITE=0 ;;
      only-run-2) [ "$BASE" = "tree-2.json" ] || SHOULD_WRITE=0 ;;
      run2-silent-exit) SHOULD_WRITE=1 ;;
      *) exit 99 ;;
    esac
    if [ "$SHOULD_WRITE" -eq 1 ] && [ -n "$JSON_PATH" ]; then
      printf '%s\n' "$AF_GALLERY_FRESH_JSON" > "$JSON_PATH"
    fi
    echo "gallery check: items=1 rendered=1 entries=1 screens=1/6 viewports=1 themes=1 reduced=0 failed=0 render_ms=1 process_ms=1 scale=2"
    exit 0
    ;;
  diff)
    BASE_TREE=""
    HEAD_TREE=""
    SHEET_DIR=""
    DIRTY=0
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --base-tree) BASE_TREE=$2; shift 2 ;;
        --head-tree) HEAD_TREE=$2; shift 2 ;;
        --sheet-dir) SHEET_DIR=$2; shift 2 ;;
        --head-dirty) DIRTY=1; shift ;;
        *) shift ;;
      esac
    done
    if [ -n "${AF_GALLERY_DIFF_LOG:-}" ]; then
      printf 'base=%s\nhead=%s\nsheet=%s\ndirty=%s\nbase_body=%s\nhead_body=%s\n' \
        "$BASE_TREE" "$HEAD_TREE" "$SHEET_DIR" "$DIRTY" \
        "$(tr -d '\n' < "$BASE_TREE")" "$(tr -d '\n' < "$HEAD_TREE")" \
        > "$AF_GALLERY_DIFF_LOG"
    fi
    case "${AF_GALLERY_DIFF_MODE:-ok}" in
      ok)
        mkdir -p "$SHEET_DIR"
        if cmp -s "$BASE_TREE" "$HEAD_TREE"; then
          VERDICT="pass"
        else
          VERDICT="needs-approval"
        fi
        printf '{"verdict":"%s"}\n' "$VERDICT" > "$SHEET_DIR/sheet.json"
        printf '<html><body>%s</body></html>\n' "$VERDICT" > "$SHEET_DIR/index.html"
        echo "gallery diff: verdict=$VERDICT changed_screens=0/1 changed_items=0/1 changed_groups=0 unchanged_items=1 observed_violations=0 enforced_violations=0 sheet_digest=deadbeef"
        exit 0
        ;;
      fail)
        mkdir -p "$SHEET_DIR"
        printf '{"verdict":"fail"}\n' > "$SHEET_DIR/sheet.json"
        printf '<html><body>fail</body></html>\n' > "$SHEET_DIR/index.html"
        echo "gallery diff: verdict=fail changed_screens=0/1 changed_items=0/1 changed_groups=0 unchanged_items=1 observed_violations=0 enforced_violations=1 sheet_digest=deadbeef"
        exit 1
        ;;
      omit-sheet)
        echo "gallery diff: verdict=pass changed_screens=0/1 changed_items=0/1 changed_groups=0 unchanged_items=1 observed_violations=0 enforced_violations=0 sheet_digest=deadbeef"
        exit 0
        ;;
      *)
        exit 99
        ;;
    esac
    ;;
  *)
    exit 2
    ;;
esac
"#;

struct RunOpts<'a> {
    args: &'a [&'a str],
    write_mode: &'a str,
    fresh_json: &'a str,
    base_json: Option<&'a str>,
    diff_mode: &'a str,
    observe_log: Option<&'a Path>,
    build_log: Option<&'a Path>,
    diff_log: Option<&'a Path>,
    apply_log: Option<&'a Path>,
    check_log: Option<&'a Path>,
}

impl<'a> RunOpts<'a> {
    fn simple(write_mode: &'a str, fresh_json: &'a str, observe_log: Option<&'a Path>) -> Self {
        Self {
            args: &["--only", "*"],
            write_mode,
            fresh_json,
            base_json: None,
            diff_mode: "ok",
            observe_log,
            build_log: None,
            diff_log: None,
            apply_log: None,
            check_log: None,
        }
    }
}

struct GateSandbox {
    root: PathBuf,
    repo: PathBuf,
    product_dir: PathBuf,
    gate_script: PathBuf,
    target_dir: PathBuf,
    out_dir: PathBuf,
    stub_bin: PathBuf,
    desk_gpui_stub: PathBuf,
    real_uname: PathBuf,
    orig_path: String,
}

impl GateSandbox {
    fn new(name: &str) -> Self {
        Self::create(name, true)
    }

    fn create(name: &str, with_patch_in_base: bool) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!(
            "af-gallery-gate-{name}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let repo = root.join("repo");
        let tools_dir = repo.join("tools");
        let gallery_dir = tools_dir.join("gallery");
        let product_dir = repo.join("experiments/desk-gpui");
        let target_dir = root.join("target");
        let out_dir = target_dir.join("gallery-gate");
        let stub_bin = root.join("stub-bin");
        let desk_gpui_stub = root.join("desk-gpui-stub.sh");

        for dir in [&gallery_dir, &product_dir, &out_dir, &stub_bin] {
            fs::create_dir_all(dir).expect("create sandbox directory");
        }

        let gate_script = tools_dir.join("gallery-gate.sh");
        fs::copy(repo_root().join("tools/gallery-gate.sh"), &gate_script)
            .expect("copy tools/gallery-gate.sh");

        write_executable(
            &gallery_dir.join("apply-gpui-observe.sh"),
            APPLY_OBSERVE_STUB,
        );
        if with_patch_in_base {
            fs::write(gallery_dir.join("gpui-observe.patch"), "patch-v1\n")
                .expect("write gpui-observe.patch");
        }
        fs::write(repo.join(".gitignore"), "target/\n").expect("write .gitignore");
        fs::write(
            product_dir.join("Cargo.toml"),
            "[workspace]\nmembers = []\n",
        )
        .expect("write Cargo.toml");
        fs::write(product_dir.join("Cargo.lock"), LOCK_WITH_GPUI).expect("write Cargo.lock");
        fs::write(product_dir.join("marker.txt"), "base").expect("write marker.txt");

        let orig_path = env::var("PATH").unwrap_or_default();
        let real_uname = find_in_path("uname", &orig_path).expect("locate uname in PATH");
        write_executable(&stub_bin.join("cargo"), CARGO_STUB);
        write_executable(&stub_bin.join("uname"), UNAME_STUB);
        write_executable(&stub_bin.join("sw_vers"), SW_VERS_STUB);
        if find_in_path("shasum", &orig_path).is_none() {
            write_executable(&stub_bin.join("shasum"), SHASUM_FALLBACK_STUB);
        }
        write_executable(&desk_gpui_stub, DESK_GPUI_STUB);

        run_git(&repo, &["init", "-b", "main"]);
        run_git(&repo, &["add", "."]);
        run_git(&repo, &["commit", "-m", "baseline"]);

        Self {
            root,
            repo,
            product_dir,
            gate_script,
            target_dir,
            out_dir,
            stub_bin,
            desk_gpui_stub,
            real_uname,
            orig_path,
        }
    }

    fn seed_out(&self, name: &str, body: &str) {
        fs::write(self.out_dir.join(name), body).expect("seed gallery-gate output");
    }

    fn commit_product_marker(&self, marker: &str, message: &str) {
        fs::write(self.product_dir.join("marker.txt"), marker).expect("update marker.txt");
        run_git(&self.repo, &["add", "experiments/desk-gpui/marker.txt"]);
        run_git(&self.repo, &["commit", "-m", message]);
    }

    fn git_head_sha(&self) -> String {
        let out = Command::new("git")
            .arg("-C")
            .arg(&self.repo)
            .args(["rev-parse", "HEAD"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .output()
            .expect("git rev-parse HEAD");
        assert!(out.status.success());
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn run(&self, opts: RunOpts<'_>) -> Output {
        let mut command = Command::new("sh");
        command
            .arg(&self.gate_script)
            .args(opts.args)
            .env(
                "PATH",
                format!("{}:{}", self.stub_bin.display(), self.orig_path),
            )
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env_remove("GIT_DIR")
            .env_remove("GIT_WORK_TREE")
            .env_remove("GIT_INDEX_FILE")
            .env_remove("GALLERY_CACHE_DIR")
            .env("AF_GALLERY_STUB_BIN", &self.desk_gpui_stub)
            .env("AF_GALLERY_REAL_UNAME", &self.real_uname)
            .env("AF_GALLERY_WRITE_MODE", opts.write_mode)
            .env("AF_GALLERY_FRESH_JSON", opts.fresh_json)
            .env("AF_GALLERY_DIFF_MODE", opts.diff_mode)
            .env("CARGO_TARGET_DIR", &self.target_dir)
            .env_remove("AF_GALLERY_REAL_CARGO")
            .env_remove("AF_GALLERY_META_LOG");
        if let Some(base_json) = opts.base_json {
            command.env("AF_GALLERY_BASE_JSON", base_json);
        } else {
            command.env_remove("AF_GALLERY_BASE_JSON");
        }
        if let Some(log_path) = opts.observe_log {
            command.env("AF_GALLERY_OBSERVE_LOG", log_path);
        } else {
            command.env_remove("AF_GALLERY_OBSERVE_LOG");
        }
        if let Some(log_path) = opts.build_log {
            command.env("AF_GALLERY_BUILD_LOG", log_path);
        } else {
            command.env_remove("AF_GALLERY_BUILD_LOG");
        }
        if let Some(log_path) = opts.diff_log {
            command.env("AF_GALLERY_DIFF_LOG", log_path);
        } else {
            command.env_remove("AF_GALLERY_DIFF_LOG");
        }
        if let Some(log_path) = opts.apply_log {
            command.env("AF_GALLERY_APPLY_LOG", log_path);
        } else {
            command.env_remove("AF_GALLERY_APPLY_LOG");
        }
        if let Some(log_path) = opts.check_log {
            command.env("AF_GALLERY_CHECK_LOG", log_path);
        } else {
            command.env_remove("AF_GALLERY_CHECK_LOG");
        }
        command.output().expect("execute gallery-gate.sh")
    }
}

impl Drop for GateSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_git(repo: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(repo)
        .args(["-c", "commit.gpgsign=false"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("run git in sandbox");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn find_in_path(name: &str, path: &str) -> Option<PathBuf> {
    env::split_paths(path)
        .map(|dir| dir.join(name))
        .find(|candidate| candidate.is_file())
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod +x script");
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn gallery_gate_clears_stale_outputs_and_writes_fresh_tree_json() {
    let sandbox = GateSandbox::new("fresh");
    let stale_json = "{\"items\":[\"stale-prior\"]}\n";
    let fresh_json = "{\"items\":[\"fresh-current\"]}";
    let fresh_body = format!("{fresh_json}\n");
    let observe_log = sandbox.root.join("observe.log");

    sandbox.seed_out("tree-1.json", stale_json);
    sandbox.seed_out("tree-2.json", stale_json);
    sandbox.seed_out("check.log", "stale-check-log\n");
    sandbox.seed_out("check-2.log", "stale-check-2-log\n");

    let output = sandbox.run(RunOpts::simple("both", fresh_json, Some(&observe_log)));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert_eq!(
        fs::read_to_string(&observe_log).expect("read observe log"),
        "tree1=absent tree2=absent check2=absent\n"
    );
    assert_eq!(
        fs::read_to_string(sandbox.out_dir.join("tree-1.json")).expect("read tree-1"),
        fresh_body
    );
    assert_eq!(
        fs::read_to_string(sandbox.out_dir.join("tree-2.json")).expect("read tree-2"),
        fresh_body
    );
    let expected_sha = sha256_hex(fresh_body.as_bytes());
    let stale_sha = sha256_hex(stale_json.as_bytes());
    assert!(
        stdout.contains(&format!(
            "gallery-gate: tree sha256 run1={expected_sha} run2={expected_sha}"
        )),
        "stdout:\n{stdout}"
    );
    assert!(!stdout.contains(&stale_sha), "stdout:\n{stdout}");
    assert!(
        !fs::read_to_string(sandbox.out_dir.join("check.log"))
            .expect("read check.log")
            .contains("stale-check-log")
    );
    assert!(
        !fs::read_to_string(sandbox.out_dir.join("check-2.log"))
            .expect("read check-2.log")
            .contains("stale-check-2-log")
    );
}

#[test]
fn gallery_gate_fails_when_neither_run_writes_tree_json_despite_stale_files() {
    let sandbox = GateSandbox::new("stale-both");
    let stale_json = "{\"items\":[\"stale-prior\"]}\n";
    sandbox.seed_out("tree-1.json", stale_json);
    sandbox.seed_out("tree-2.json", stale_json);
    sandbox.commit_product_marker("head", "head");

    let output = sandbox.run(RunOpts::simple("none", "{\"items\":[\"unused\"]}", None));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("gallery-gate: FAIL tree-nondeterministic"),
        "stderr:\n{stderr}"
    );
    assert!(
        stdout.contains("gallery-gate: tree sha256 run1=none run2=none"),
        "stdout:\n{stdout}"
    );
    assert!(!sandbox.out_dir.join("tree-1.json").exists());
    assert!(!sandbox.out_dir.join("tree-2.json").exists());
}

#[test]
fn gallery_gate_fails_when_run_2_omits_tree_json_despite_matching_stale_tree_2() {
    let sandbox = GateSandbox::new("stale-run2");
    let fresh_json = "{\"items\":[\"same-commit\"]}";
    sandbox.seed_out("tree-2.json", &format!("{fresh_json}\n"));
    sandbox.commit_product_marker("head", "head");

    let output = sandbox.run(RunOpts::simple("only-run-1", fresh_json, None));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("gallery-gate: FAIL tree-nondeterministic"),
        "stderr:\n{stderr}"
    );
    assert!(stdout.contains("run2=none"), "stdout:\n{stdout}");
    assert!(sandbox.out_dir.join("tree-1.json").exists());
    assert!(!sandbox.out_dir.join("tree-2.json").exists());
}

#[test]
fn gallery_gate_fails_when_run_1_omits_tree_json_despite_matching_stale_tree_1() {
    let sandbox = GateSandbox::new("stale-run1");
    let fresh_json = "{\"items\":[\"same-commit\"]}";
    sandbox.seed_out("tree-1.json", &format!("{fresh_json}\n"));
    sandbox.commit_product_marker("head", "head");

    let output = sandbox.run(RunOpts::simple("only-run-2", fresh_json, None));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(1),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("gallery-gate: FAIL tree-nondeterministic"),
        "stderr:\n{stderr}"
    );
    assert!(stdout.contains("run1=none"), "stdout:\n{stdout}");
    assert!(!sandbox.out_dir.join("tree-1.json").exists());
    assert!(sandbox.out_dir.join("tree-2.json").exists());
}

#[test]
fn gallery_gate_returns_unavailable_and_clears_stale_tree_when_run_2_exits_without_result_line() {
    let sandbox = GateSandbox::new("stale-run2-silent");
    let fresh_json = "{\"items\":[\"same-commit\"]}";
    sandbox.seed_out("tree-1.json", &format!("{fresh_json}\n"));
    sandbox.seed_out("tree-2.json", &format!("{fresh_json}\n"));
    sandbox.seed_out(
        "check-2.log",
        "gallery check: items=1 rendered=1 entries=1 screens=1/6 viewports=1 themes=1 reduced=0 failed=0 render_ms=1 process_ms=1 scale=2\n",
    );
    sandbox.commit_product_marker("head", "head");

    let output = sandbox.run(RunOpts::simple("run2-silent-exit", fresh_json, None));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);

    assert_eq!(
        output.status.code(),
        Some(3),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stderr.contains("gallery-gate: FAIL tree-nondeterministic"),
        "stderr:\n{stderr}"
    );
    assert!(
        stderr.contains("gallery-gate: unavailable"),
        "stderr:\n{stderr}"
    );
    assert!(stdout.contains("run2=none"), "stdout:\n{stdout}");
    assert!(sandbox.out_dir.join("tree-1.json").exists());
    assert!(!sandbox.out_dir.join("tree-2.json").exists());
}

#[test]
fn gallery_gate_fails_closed_when_diff_fails_or_omits_sheet() {
    let sandbox_fail = GateSandbox::new("diff-fail");
    let out_fail = sandbox_fail.run(RunOpts {
        args: &["--only", "*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"a\"]}",
        base_json: None,
        diff_mode: "fail",
        observe_log: None,
        build_log: None,
        diff_log: None,
        apply_log: None,
        check_log: None,
    });
    let fail_stdout = String::from_utf8_lossy(&out_fail.stdout);
    assert_eq!(out_fail.status.code(), Some(1), "stdout:\n{fail_stdout}");
    assert!(
        fail_stdout.contains("verdict=fail"),
        "stdout:\n{fail_stdout}"
    );

    let sandbox_omit = GateSandbox::new("diff-omit");
    let head_sha = sandbox_omit.git_head_sha();
    let stale_sheet_dir = sandbox_omit.target_dir.join(&head_sha).join("sheet");
    fs::create_dir_all(&stale_sheet_dir).expect("create stale sheet dir");
    fs::write(
        stale_sheet_dir.join("sheet.json"),
        "{\"verdict\":\"stale\"}\n",
    )
    .expect("seed stale sheet.json");
    fs::write(
        stale_sheet_dir.join("index.html"),
        "<html><body>stale</body></html>\n",
    )
    .expect("seed stale index.html");

    let out_omit = sandbox_omit.run(RunOpts {
        args: &["--only", "*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"a\"]}",
        base_json: None,
        diff_mode: "omit-sheet",
        observe_log: None,
        build_log: None,
        diff_log: None,
        apply_log: None,
        check_log: None,
    });
    let omit_stdout = String::from_utf8_lossy(&out_omit.stdout);
    let omit_stderr = String::from_utf8_lossy(&out_omit.stderr);
    assert_eq!(
        out_omit.status.code(),
        Some(1),
        "stdout:\n{omit_stdout}\nstderr:\n{omit_stderr}"
    );
    assert!(
        omit_stdout.contains("verdict=fail"),
        "stdout:\n{omit_stdout}"
    );
    assert!(
        omit_stderr.contains("did not emit verdict and sheet outputs"),
        "stderr:\n{omit_stderr}"
    );
    assert!(!stale_sheet_dir.join("sheet.json").exists());
    assert!(!stale_sheet_dir.join("index.html").exists());
}

#[test]
fn gallery_gate_rejects_invalid_base_ref() {
    let sandbox = GateSandbox::new("bad-base");
    let output = sandbox.run(RunOpts {
        args: &["--base", "refs/heads/nonexistent", "--only", "*"],
        write_mode: "both",
        fresh_json: "{\"items\":[]}",
        base_json: None,
        diff_mode: "ok",
        observe_log: None,
        build_log: None,
        diff_log: None,
        apply_log: None,
        check_log: None,
    });
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("invalid --base ref"),
        "stderr:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn gallery_gate_fails_closed_when_baseline_predates_observe_patch() {
    let sandbox = GateSandbox::create("no-patch-base", false);
    let output = sandbox.run(RunOpts::simple("both", "{\"items\":[\"a\"]}", None));
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("predates tools/gallery/gpui-observe.patch")
    );
}
