use std::env;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

use sha2::{Digest, Sha256};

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
COPY_LOCK="$(dirname -- "$MANIFEST")/Cargo.lock"
printf '[[package]]\nname = "gpui"\nversion = "0.2.2"\n' > "$COPY_LOCK"
mkdir -p "$TARGET_DIR/debug"
cp "$AF_GALLERY_STUB_BIN" "$TARGET_DIR/debug/desk-gpui"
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
    JSON_PATH=""
    while [ "$#" -gt 0 ]; do
      if [ "$1" = "--json" ] && [ "$#" -ge 2 ]; then
        JSON_PATH=$2
        shift 2
      else
        shift
      fi
    done
    OUT_DIR=$(dirname -- "$JSON_PATH")
    BASE=$(basename -- "$JSON_PATH")
    if [ -n "${AF_GALLERY_OBSERVE_LOG:-}" ] && [ "$BASE" = "tree-1.json" ]; then
      printf 'tree1=%s tree2=%s check2=%s\n' \
        "$([ -e "$OUT_DIR/tree-1.json" ] && echo present || echo absent)" \
        "$([ -e "$OUT_DIR/tree-2.json" ] && echo present || echo absent)" \
        "$([ -e "$OUT_DIR/check-2.log" ] && echo present || echo absent)" \
        > "$AF_GALLERY_OBSERVE_LOG"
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
  *)
    exit 2
    ;;
esac
"#;

struct GateSandbox {
    root: PathBuf,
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
        fs::write(
            product_dir.join("Cargo.toml"),
            "[workspace]\nmembers = []\n",
        )
        .expect("write Cargo.toml");
        fs::write(product_dir.join("Cargo.lock"), LOCK_WITH_GPUI).expect("write Cargo.lock");

        let orig_path = env::var("PATH").unwrap_or_default();
        let real_uname = find_in_path("uname", &orig_path).expect("locate uname in PATH");
        write_executable(&stub_bin.join("cargo"), CARGO_STUB);
        write_executable(&stub_bin.join("uname"), UNAME_STUB);
        write_executable(&stub_bin.join("sw_vers"), SW_VERS_STUB);
        if find_in_path("shasum", &orig_path).is_none() {
            write_executable(&stub_bin.join("shasum"), SHASUM_FALLBACK_STUB);
        }
        write_executable(&desk_gpui_stub, DESK_GPUI_STUB);

        Self {
            root,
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

    fn run(&self, write_mode: &str, fresh_json: &str, observe_log: Option<&Path>) -> Output {
        let mut command = Command::new("sh");
        command
            .arg(&self.gate_script)
            .args(["--only", "*"])
            .env("CARGO_TARGET_DIR", &self.target_dir)
            .env(
                "PATH",
                format!("{}:{}", self.stub_bin.display(), self.orig_path),
            )
            .env("AF_GALLERY_STUB_BIN", &self.desk_gpui_stub)
            .env("AF_GALLERY_REAL_UNAME", &self.real_uname)
            .env("AF_GALLERY_WRITE_MODE", write_mode)
            .env("AF_GALLERY_FRESH_JSON", fresh_json);
        if let Some(log_path) = observe_log {
            command.env("AF_GALLERY_OBSERVE_LOG", log_path);
        } else {
            command.env_remove("AF_GALLERY_OBSERVE_LOG");
        }
        command.output().expect("execute gallery-gate.sh")
    }
}

impl Drop for GateSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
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

    let output = sandbox.run("both", fresh_json, Some(&observe_log));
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

    let output = sandbox.run("none", "{\"items\":[\"unused\"]}", None);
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

    let output = sandbox.run("only-run-1", fresh_json, None);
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

    let output = sandbox.run("only-run-2", fresh_json, None);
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

    let output = sandbox.run("run2-silent-exit", fresh_json, None);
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
