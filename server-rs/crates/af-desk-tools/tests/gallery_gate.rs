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
    real_cargo: PathBuf,
    orig_path: String,
}

impl GateSandbox {
    fn new(name: &str) -> Self {
        Self::create(name, true)
    }

    fn with_protocol_workspace(name: &str, with_protocol_in_base: bool) -> Self {
        let sandbox = Self::create_inner(name, true, Some(with_protocol_in_base));
        run_git(&sandbox.repo, &["init", "-b", "main"]);
        run_git(&sandbox.repo, &["add", "."]);
        run_git(&sandbox.repo, &["commit", "-m", "baseline"]);
        sandbox
    }

    fn create(name: &str, with_patch_in_base: bool) -> Self {
        let sandbox = Self::create_inner(name, with_patch_in_base, None);
        run_git(&sandbox.repo, &["init", "-b", "main"]);
        run_git(&sandbox.repo, &["add", "."]);
        run_git(&sandbox.repo, &["commit", "-m", "baseline"]);
        sandbox
    }

    fn create_inner(
        name: &str,
        with_patch_in_base: bool,
        with_protocol_workspace: Option<bool>,
    ) -> Self {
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
        if let Some(with_protocol) = with_protocol_workspace {
            write_workspace_fixture(&repo, &product_dir, with_protocol);
        } else {
            fs::write(
                product_dir.join("Cargo.toml"),
                "[workspace]\nmembers = []\n",
            )
            .expect("write Cargo.toml");
        }
        fs::write(product_dir.join("Cargo.lock"), LOCK_WITH_GPUI).expect("write Cargo.lock");
        fs::write(product_dir.join("marker.txt"), "base").expect("write marker.txt");

        let orig_path = env::var("PATH").unwrap_or_default();
        let real_uname = find_in_path("uname", &orig_path).expect("locate uname in PATH");
        let real_cargo = env::var("CARGO")
            .ok()
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| find_in_path("cargo", &orig_path))
            .expect("locate cargo");
        write_executable(&stub_bin.join("cargo"), CARGO_STUB);
        write_executable(&stub_bin.join("uname"), UNAME_STUB);
        write_executable(&stub_bin.join("sw_vers"), SW_VERS_STUB);
        if find_in_path("shasum", &orig_path).is_none() {
            write_executable(&stub_bin.join("shasum"), SHASUM_FALLBACK_STUB);
        }
        write_executable(&desk_gpui_stub, DESK_GPUI_STUB);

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
            real_cargo,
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
        self.build_command(&opts, true, None)
            .output()
            .expect("execute gallery-gate.sh")
    }

    fn run_with_real_cargo(
        &self,
        opts: RunOpts<'_>,
        use_external_target_dir: bool,
        meta_log: Option<&Path>,
    ) -> Output {
        self.build_command(&opts, use_external_target_dir, meta_log)
            .output()
            .expect("execute gallery-gate.sh")
    }

    fn build_command(
        &self,
        opts: &RunOpts<'_>,
        use_external_target_dir: bool,
        meta_log: Option<&Path>,
    ) -> Command {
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
            .env("AF_GALLERY_DIFF_MODE", opts.diff_mode);
        if use_external_target_dir {
            command.env("CARGO_TARGET_DIR", &self.target_dir);
        } else {
            command.env_remove("CARGO_TARGET_DIR");
        }
        if let Some(meta_log) = meta_log {
            command
                .env("AF_GALLERY_REAL_CARGO", &self.real_cargo)
                .env("AF_GALLERY_META_LOG", meta_log);
        } else {
            command
                .env_remove("AF_GALLERY_REAL_CARGO")
                .env_remove("AF_GALLERY_META_LOG");
        }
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
        command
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

fn write_workspace_fixture(repo: &Path, product_dir: &Path, with_protocol: bool) {
    let desk_protocol_dir = product_dir.join("crates/desk-protocol/src");
    let desk_gpui_dir = product_dir.join("crates/desk-gpui/src");
    fs::create_dir_all(&desk_protocol_dir).expect("create desk-protocol/src");
    fs::create_dir_all(&desk_gpui_dir).expect("create desk-gpui/src");

    fs::write(
        product_dir.join("Cargo.toml"),
        "[workspace]\nresolver = \"2\"\nmembers = [\n    \"crates/desk-protocol\",\n    \"crates/desk-gpui\",\n]\n",
    )
    .expect("write workspace Cargo.toml");

    let desk_protocol_manifest = if with_protocol {
        "[package]\nname = \"desk-protocol\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\naf-protocol = { path = \"../../../../server-rs/crates/af-protocol\" }\n"
    } else {
        "[package]\nname = \"desk-protocol\"\nversion = \"0.1.0\"\nedition = \"2024\"\n"
    };
    fs::write(
        product_dir.join("crates/desk-protocol/Cargo.toml"),
        desk_protocol_manifest,
    )
    .expect("write desk-protocol Cargo.toml");
    fs::write(desk_protocol_dir.join("lib.rs"), "pub fn wire() {}\n")
        .expect("write desk-protocol lib.rs");

    fs::write(
        product_dir.join("crates/desk-gpui/Cargo.toml"),
        "[package]\nname = \"desk-gpui\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\ndesk-protocol = { path = \"../desk-protocol\" }\n",
    )
    .expect("write desk-gpui Cargo.toml");
    fs::write(desk_gpui_dir.join("main.rs"), "fn main() {}\n").expect("write desk-gpui main.rs");

    if with_protocol {
        write_af_protocol_crate(repo, "pub fn proto() {}\n");
    }
}

fn write_af_protocol_crate(repo: &Path, lib_src: &str) {
    let proto_src = repo.join("server-rs/crates/af-protocol/src");
    fs::create_dir_all(&proto_src).expect("create af-protocol/src");
    fs::write(
        repo.join("server-rs/crates/af-protocol/Cargo.toml"),
        "[package]\nname = \"af-protocol\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write af-protocol Cargo.toml");
    fs::write(proto_src.join("lib.rs"), lib_src).expect("write af-protocol lib.rs");
}

fn resolved_af_protocol_paths(meta_log: &Path) -> Vec<PathBuf> {
    let raw = fs::read_to_string(meta_log).expect("read metadata log");
    raw.lines()
        .filter_map(|line| {
            let doc: serde_json::Value =
                serde_json::from_str(line).expect("parse cargo metadata json");
            let pkgs = doc["packages"].as_array().expect("packages array");
            pkgs.iter()
                .filter(|pkg| pkg["name"].as_str() == Some("desk-protocol"))
                .flat_map(|pkg| pkg["dependencies"].as_array().into_iter().flatten())
                .find(|dep| dep["name"].as_str() == Some("af-protocol"))
                .and_then(|dep| dep["path"].as_str())
                .map(|path| fs::canonicalize(path).expect("canonicalize af-protocol path"))
        })
        .collect()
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
fn gallery_gate_builds_archived_baseline_on_cache_miss_and_reuses_cache_on_hit() {
    let sandbox = GateSandbox::new("base-cache");
    run_git(&sandbox.repo, &["checkout", "-b", "feature"]);
    sandbox.commit_product_marker("head", "mutate padding");
    let head_sha = sandbox.git_head_sha();

    let build_log = sandbox.root.join("builds.log");
    let diff_log = sandbox.root.join("diff.log");
    let base_json = "{\"items\":[\"baseline-tree\"]}";
    let head_json = "{\"items\":[\"head-tree\"]}";

    let first = sandbox.run(RunOpts {
        args: &["--base", "main", "--only", "*"],
        write_mode: "both",
        fresh_json: head_json,
        base_json: Some(base_json),
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: Some(&diff_log),
        apply_log: None,
        check_log: None,
    });
    let first_out = String::from_utf8_lossy(&first.stdout);
    let first_err = String::from_utf8_lossy(&first.stderr);
    assert_eq!(
        first.status.code(),
        Some(0),
        "stdout:\n{first_out}\nstderr:\n{first_err}"
    );
    assert!(
        first_out.contains("cache=miss verdict=needs-approval"),
        "stdout:\n{first_out}"
    );
    let first_builds = fs::read_to_string(&build_log).expect("read first build log");
    let build_lines: Vec<&str> = first_builds.lines().collect();
    assert_eq!(build_lines.len(), 2, "builds:\n{first_builds}");
    assert!(build_lines[0].ends_with("|head"), "builds:\n{first_builds}");
    assert!(build_lines[1].ends_with("|base"), "builds:\n{first_builds}");
    let head_target = build_lines[0].split('|').nth(1).expect("head target dir");
    let base_target = build_lines[1].split('|').nth(1).expect("base target dir");
    assert_ne!(
        head_target, base_target,
        "head and base must use isolated Cargo target dirs"
    );
    assert!(!sandbox.target_dir.join("gallery-base-stage").exists());

    let diff_text = fs::read_to_string(&diff_log).expect("read diff log");
    assert!(
        diff_text.contains(&format!("base_body={base_json}")),
        "diff:\n{diff_text}"
    );
    assert!(
        diff_text.contains(&format!("head_body={head_json}")),
        "diff:\n{diff_text}"
    );
    assert!(diff_text.contains("dirty=0"), "diff:\n{diff_text}");
    let sheet_dir = sandbox.target_dir.join(&head_sha).join("sheet");
    assert!(sheet_dir.join("sheet.json").is_file());
    assert!(sheet_dir.join("index.html").is_file());

    fs::write(&build_log, "").expect("clear build log");
    let second = sandbox.run(RunOpts {
        args: &["--base", "main", "--only", "*"],
        write_mode: "both",
        fresh_json: head_json,
        base_json: Some(base_json),
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: Some(&diff_log),
        apply_log: None,
        check_log: None,
    });
    let second_out = String::from_utf8_lossy(&second.stdout);
    let second_err = String::from_utf8_lossy(&second.stderr);
    assert_eq!(
        second.status.code(),
        Some(0),
        "stdout:\n{second_out}\nstderr:\n{second_err}"
    );
    assert!(
        second_out.contains("cache=hit verdict=needs-approval"),
        "stdout:\n{second_out}"
    );
    let second_builds = fs::read_to_string(&build_log).expect("read second build log");
    let second_lines: Vec<&str> = second_builds.lines().collect();
    assert_eq!(second_lines.len(), 1, "builds:\n{second_builds}");
    assert!(
        second_lines[0].ends_with("|head"),
        "builds:\n{second_builds}"
    );
}

#[test]
fn gallery_gate_dirty_worktree_builds_clean_baseline_from_git() {
    let sandbox = GateSandbox::new("dirty-base");
    fs::write(sandbox.product_dir.join("marker.txt"), "dirty-head").expect("dirty marker");
    let build_log = sandbox.root.join("builds.log");
    let diff_log = sandbox.root.join("diff.log");
    let base_json = "{\"items\":[\"clean-base\"]}";
    let head_json = "{\"items\":[\"dirty-head\"]}";

    let output = sandbox.run(RunOpts {
        args: &["--only", "*"],
        write_mode: "both",
        fresh_json: head_json,
        base_json: Some(base_json),
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: Some(&diff_log),
        apply_log: None,
        check_log: None,
    });
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("cache=miss verdict=needs-approval"),
        "stdout:\n{stdout}"
    );
    let builds = fs::read_to_string(&build_log).expect("read build log");
    let lines: Vec<&str> = builds.lines().collect();
    assert_eq!(lines.len(), 2, "builds:\n{builds}");
    assert!(lines[0].ends_with("|dirty-head"), "builds:\n{builds}");
    assert!(lines[1].ends_with("|base"), "builds:\n{builds}");
    let diff_text = fs::read_to_string(&diff_log).expect("read diff log");
    assert!(diff_text.contains("dirty=1"), "diff:\n{diff_text}");
    assert!(
        diff_text.contains(&format!("base_body={base_json}")),
        "diff:\n{diff_text}"
    );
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
fn gallery_gate_fails_closed_when_baseline_predates_observe_patch() {
    let sandbox = GateSandbox::create("no-patch-base", false);
    let output = sandbox.run(RunOpts::simple("both", "{\"items\":[\"a\"]}", None));
    assert_eq!(output.status.code(), Some(1));
    assert!(
        String::from_utf8_lossy(&output.stderr)
            .contains("predates tools/gallery/gpui-observe.patch")
    );
}

#[test]
fn gallery_gate_divergent_baseline_patch_uses_gpui_observe_anchor() {
    let sandbox = GateSandbox::new("base-patch-anchor");
    run_git(&sandbox.repo, &["checkout", "-b", "feature-patch"]);
    fs::write(
        sandbox.repo.join("tools/gallery/gpui-observe.patch"),
        "patch-v2\n",
    )
    .expect("update gpui-observe.patch");
    run_git(&sandbox.repo, &["add", "tools/gallery/gpui-observe.patch"]);
    sandbox.commit_product_marker("head", "update observe patch and product");

    let apply_log = sandbox.root.join("apply.log");
    let output = sandbox.run(RunOpts {
        args: &["--base", "main", "--only", "*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"head\"]}",
        base_json: Some("{\"items\":[\"base\"]}"),
        diff_mode: "ok",
        observe_log: None,
        build_log: None,
        diff_log: None,
        apply_log: Some(&apply_log),
        check_log: None,
    });
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(stdout.contains("cache=miss"), "stdout:\n{stdout}");

    let applied = fs::read_to_string(&apply_log).expect("read apply log");
    let lines: Vec<&str> = applied.lines().collect();
    assert_eq!(lines.len(), 2, "apply log:\n{applied}");
    assert!(
        lines[0].ends_with("/gpui-observe"),
        "head path: {}",
        lines[0]
    );
    assert!(
        lines[1].ends_with("/base-patch/gpui-observe"),
        "baseline path must end with /gpui-observe anchor: {}",
        lines[1]
    );
    assert_ne!(lines[0], lines[1]);
}

#[test]
fn gallery_gate_invalidates_cache_when_base_tree_patch_or_apply_script_changes() {
    let sandbox = GateSandbox::new("cache-invalidation");
    let build_log = sandbox.root.join("builds.log");

    run_git(&sandbox.repo, &["checkout", "-b", "feat-1"]);
    sandbox.commit_product_marker("head-1", "head 1");

    let run_once = |head_json: &str, base_json: &str| {
        fs::write(&build_log, "").expect("clear build log");
        let output = sandbox.run(RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: head_json,
            base_json: Some(base_json),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: None,
            apply_log: None,
            check_log: None,
        });
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
        assert_eq!(
            output.status.code(),
            Some(0),
            "stdout:\n{stdout}\nstderr:\n{stderr}"
        );
        let builds = fs::read_to_string(&build_log).expect("read build log");
        (stdout, builds.lines().count())
    };

    let (out1, builds1) = run_once("{\"items\":[\"h1\"]}", "{\"items\":[\"b1\"]}");
    assert!(out1.contains("cache=miss"), "out1:\n{out1}");
    assert_eq!(builds1, 2);

    let (out2, builds2) = run_once("{\"items\":[\"h1\"]}", "{\"items\":[\"b1\"]}");
    assert!(out2.contains("cache=hit"), "out2:\n{out2}");
    assert_eq!(builds2, 1);

    run_git(&sandbox.repo, &["checkout", "main"]);
    fs::write(
        sandbox.repo.join("tools/gallery/gpui-observe.patch"),
        "patch-v2\n",
    )
    .expect("update patch on main");
    run_git(&sandbox.repo, &["add", "tools/gallery/gpui-observe.patch"]);
    run_git(&sandbox.repo, &["commit", "-m", "bump observe patch"]);
    run_git(&sandbox.repo, &["checkout", "-b", "feat-2"]);
    sandbox.commit_product_marker("head-2", "head 2");

    let (out3, builds3) = run_once("{\"items\":[\"h2\"]}", "{\"items\":[\"b2\"]}");
    assert!(
        out3.contains("cache=miss"),
        "patch change must miss:\n{out3}"
    );
    assert_eq!(builds3, 2);

    run_git(&sandbox.repo, &["checkout", "main"]);
    let updated_apply = format!("{APPLY_OBSERVE_STUB}true\n");
    write_executable(
        &sandbox.repo.join("tools/gallery/apply-gpui-observe.sh"),
        &updated_apply,
    );
    run_git(
        &sandbox.repo,
        &["add", "tools/gallery/apply-gpui-observe.sh"],
    );
    run_git(&sandbox.repo, &["commit", "-m", "bump apply script"]);
    run_git(&sandbox.repo, &["checkout", "-b", "feat-3"]);
    sandbox.commit_product_marker("head-3", "head 3");

    let (out4, builds4) = run_once("{\"items\":[\"h3\"]}", "{\"items\":[\"b3\"]}");
    assert!(
        out4.contains("cache=miss"),
        "apply-gpui-observe.sh change must miss:\n{out4}"
    );
    assert_eq!(builds4, 2);

    run_git(&sandbox.repo, &["checkout", "main"]);
    sandbox.commit_product_marker("base-v2", "update base desk-gpui tree");
    run_git(&sandbox.repo, &["checkout", "-b", "feat-4"]);
    sandbox.commit_product_marker("head-4", "head 4");

    let (out5, builds5) = run_once("{\"items\":[\"h4\"]}", "{\"items\":[\"b4\"]}");
    assert!(
        out5.contains("cache=miss"),
        "base tree change must miss:\n{out5}"
    );
    assert_eq!(builds5, 2);
}

#[test]
fn gallery_gate_seeds_cache_when_worktree_matches_baseline_unfiltered() {
    let sandbox = GateSandbox::new("seed-cache");
    let build_log = sandbox.root.join("builds.log");

    let first = sandbox.run(RunOpts {
        args: &["--only", "*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"clean-base\"]}",
        base_json: None,
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: None,
        apply_log: None,
        check_log: None,
    });
    let first_out = String::from_utf8_lossy(&first.stdout);
    let first_err = String::from_utf8_lossy(&first.stderr);
    assert_eq!(
        first.status.code(),
        Some(0),
        "stdout:\n{first_out}\nstderr:\n{first_err}"
    );
    assert!(
        first_out.contains("cache=seeded verdict=pass"),
        "stdout:\n{first_out}"
    );
    assert_eq!(
        fs::read_to_string(&build_log)
            .expect("read build log")
            .lines()
            .count(),
        1
    );

    fs::write(&build_log, "").expect("clear build log");
    let second = sandbox.run(RunOpts {
        args: &["--only", "*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"clean-base\"]}",
        base_json: None,
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: None,
        apply_log: None,
        check_log: None,
    });
    let second_out = String::from_utf8_lossy(&second.stdout);
    assert_eq!(second.status.code(), Some(0), "stdout:\n{second_out}");
    assert!(
        second_out.contains("cache=hit verdict=pass"),
        "stdout:\n{second_out}"
    );
    assert_eq!(
        fs::read_to_string(&build_log)
            .expect("read build log")
            .lines()
            .count(),
        1
    );
}

#[test]
fn gallery_gate_renders_full_baseline_cache_when_worktree_matches_baseline_filtered() {
    let sandbox = GateSandbox::new("filtered-equal-base");
    let build_log = sandbox.root.join("builds.log");
    let check_log = sandbox.root.join("checks.log");

    let first = sandbox.run(RunOpts {
        args: &["--only", "settings.general/*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"clean-base\"]}",
        base_json: None,
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: None,
        apply_log: None,
        check_log: Some(&check_log),
    });
    let first_out = String::from_utf8_lossy(&first.stdout);
    let first_err = String::from_utf8_lossy(&first.stderr);
    assert_eq!(
        first.status.code(),
        Some(0),
        "stdout:\n{first_out}\nstderr:\n{first_err}"
    );
    assert!(
        first_out.contains("cache=miss verdict=pass"),
        "stdout:\n{first_out}"
    );
    assert_eq!(
        fs::read_to_string(&build_log)
            .expect("read build log")
            .lines()
            .count(),
        1
    );
    let checks = fs::read_to_string(&check_log).expect("read check log");
    let check_lines: Vec<&str> = checks.lines().collect();
    assert_eq!(check_lines.len(), 3, "checks:\n{checks}");
    assert!(
        check_lines[0].contains("|settings.general/*|tree-1.json"),
        "checks:\n{checks}"
    );
    assert!(
        check_lines[1].contains("|settings.general/*|tree-2.json"),
        "checks:\n{checks}"
    );
    assert!(
        check_lines[2].contains("|*|"),
        "filtered equal-base miss must render full '*' baseline cache:\n{checks}"
    );

    fs::write(&check_log, "").expect("clear check log");
    let second = sandbox.run(RunOpts {
        args: &["--only", "settings.general/*"],
        write_mode: "both",
        fresh_json: "{\"items\":[\"clean-base\"]}",
        base_json: None,
        diff_mode: "ok",
        observe_log: None,
        build_log: Some(&build_log),
        diff_log: None,
        apply_log: None,
        check_log: Some(&check_log),
    });
    let second_out = String::from_utf8_lossy(&second.stdout);
    assert_eq!(second.status.code(), Some(0), "stdout:\n{second_out}");
    assert!(
        second_out.contains("cache=hit verdict=pass"),
        "stdout:\n{second_out}"
    );
    assert_eq!(
        fs::read_to_string(&check_log)
            .expect("read second check log")
            .lines()
            .count(),
        2
    );
}

#[test]
fn gallery_gate_resolves_workspace_af_protocol_for_head_and_base_with_external_and_default_target_dir()
 {
    let sandbox = GateSandbox::with_protocol_workspace("workspace-protocol", true);
    run_git(&sandbox.repo, &["checkout", "-b", "feature"]);
    sandbox.commit_product_marker("head", "head change");

    let stale_flat = sandbox.target_dir.join("gallery-copy");
    fs::create_dir_all(stale_flat.join("crates")).expect("create stale flat dir");
    fs::write(stale_flat.join("Cargo.toml"), "stale\n").expect("seed stale Cargo.toml");
    fs::write(stale_flat.join("crates/stale.txt"), "stale\n").expect("seed stale file");

    let build_log = sandbox.root.join("builds.log");
    let meta_log = sandbox.root.join("meta.log");
    let ext_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"head\"]}",
            base_json: Some("{\"items\":[\"base\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: None,
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let ext_stdout = String::from_utf8_lossy(&ext_out.stdout);
    let ext_stderr = String::from_utf8_lossy(&ext_out.stderr);
    assert_eq!(
        ext_out.status.code(),
        Some(0),
        "stdout:\n{ext_stdout}\nstderr:\n{ext_stderr}"
    );
    assert!(
        ext_stdout.contains("cache=miss verdict=needs-approval"),
        "stdout:\n{ext_stdout}"
    );
    assert!(!stale_flat.join("Cargo.toml").exists());
    assert!(!stale_flat.join("crates").exists());

    let manifests = resolved_af_protocol_paths(&meta_log);
    assert_eq!(manifests.len(), 2, "expected head and base cargo metadata");
    let expected_head = fs::canonicalize(
        sandbox
            .target_dir
            .join("gallery-copy/server-rs/crates/af-protocol"),
    )
    .expect("canonical head af-protocol");
    let expected_base = fs::canonicalize(
        sandbox
            .target_dir
            .join("gallery-base-copy/server-rs/crates/af-protocol"),
    )
    .expect("canonical base af-protocol");
    assert_eq!(manifests[0], expected_head);
    assert_eq!(manifests[1], expected_base);

    fs::write(&build_log, "").expect("clear build log");
    fs::write(&meta_log, "").expect("clear meta log");
    let default_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"head\"]}",
            base_json: Some("{\"items\":[\"base\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: None,
            apply_log: None,
            check_log: None,
        },
        false,
        Some(&meta_log),
    );
    let def_stdout = String::from_utf8_lossy(&default_out.stdout);
    let def_stderr = String::from_utf8_lossy(&default_out.stderr);
    assert_eq!(
        default_out.status.code(),
        Some(0),
        "stdout:\n{def_stdout}\nstderr:\n{def_stderr}"
    );
    assert!(
        def_stdout.contains("cache=miss verdict=needs-approval"),
        "stdout:\n{def_stdout}"
    );

    let default_target = sandbox.product_dir.join("target/gallery");
    let default_manifests = resolved_af_protocol_paths(&meta_log);
    assert_eq!(default_manifests.len(), 2);
    assert_eq!(
        default_manifests[0],
        fs::canonicalize(default_target.join("gallery-copy/server-rs/crates/af-protocol"))
            .expect("canonical default head af-protocol")
    );
    assert_eq!(
        default_manifests[1],
        fs::canonicalize(default_target.join("gallery-base-copy/server-rs/crates/af-protocol"))
            .expect("canonical default base af-protocol")
    );
}

#[test]
fn gallery_gate_tracks_af_protocol_dirty_state_and_baseline_cache() {
    let sandbox = GateSandbox::with_protocol_workspace("protocol-dirty", true);
    let build_log = sandbox.root.join("builds.log");
    let diff_log = sandbox.root.join("diff.log");
    let meta_log = sandbox.root.join("meta.log");

    let clean_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"base\"]}",
            base_json: None,
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: Some(&diff_log),
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let clean_stdout = String::from_utf8_lossy(&clean_out.stdout);
    let clean_stderr = String::from_utf8_lossy(&clean_out.stderr);
    assert_eq!(
        clean_out.status.code(),
        Some(0),
        "stdout:\n{clean_stdout}\nstderr:\n{clean_stderr}"
    );
    assert!(clean_stdout.contains("cache=seeded verdict=pass"));

    fs::write(
        sandbox.repo.join("server-rs/crates/af-protocol/src/lib.rs"),
        "pub fn proto() -> u32 { 42 }\n",
    )
    .expect("dirty af-protocol lib.rs");
    let _ = fs::remove_dir_all(sandbox.target_dir.join("gallery-cache"));
    fs::write(&build_log, "").expect("clear build log");
    fs::write(&meta_log, "").expect("clear meta log");

    let dirty_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"dirty-proto\"]}",
            base_json: Some("{\"items\":[\"base\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: Some(&diff_log),
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let dirty_stdout = String::from_utf8_lossy(&dirty_out.stdout);
    let dirty_stderr = String::from_utf8_lossy(&dirty_out.stderr);
    assert_eq!(
        dirty_out.status.code(),
        Some(0),
        "stdout:\n{dirty_stdout}\nstderr:\n{dirty_stderr}"
    );
    assert!(
        dirty_stdout.contains("cache=miss"),
        "stdout:\n{dirty_stdout}"
    );
    let dirty_builds = fs::read_to_string(&build_log).expect("read dirty build log");
    assert_eq!(dirty_builds.lines().count(), 2, "builds:\n{dirty_builds}");
    let diff_text = fs::read_to_string(&diff_log).expect("read diff log");
    assert!(diff_text.contains("dirty=1"), "diff:\n{diff_text}");
    assert_eq!(
        fs::read_to_string(
            sandbox
                .target_dir
                .join("gallery-copy/server-rs/crates/af-protocol/src/lib.rs")
        )
        .expect("read head copy af-protocol"),
        "pub fn proto() -> u32 { 42 }\n"
    );
    assert_eq!(
        fs::read_to_string(
            sandbox
                .target_dir
                .join("gallery-base-copy/server-rs/crates/af-protocol/src/lib.rs")
        )
        .expect("read base copy af-protocol"),
        "pub fn proto() {}\n"
    );

    run_git(
        &sandbox.repo,
        &["add", "server-rs/crates/af-protocol/src/lib.rs"],
    );
    run_git(&sandbox.repo, &["commit", "-m", "bump af-protocol on main"]);
    run_git(&sandbox.repo, &["checkout", "-b", "feat-after-proto"]);
    sandbox.commit_product_marker("head", "head change");

    let post_proto_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"head-v2\"]}",
            base_json: Some("{\"items\":[\"base-v2\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: None,
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let post_stdout = String::from_utf8_lossy(&post_proto_out.stdout);
    let post_stderr = String::from_utf8_lossy(&post_proto_out.stderr);
    assert_eq!(
        post_proto_out.status.code(),
        Some(0),
        "stdout:\n{post_stdout}\nstderr:\n{post_stderr}"
    );
    assert!(
        post_stdout.contains("cache=miss verdict=needs-approval"),
        "af-protocol tree change on base must invalidate cache:\n{post_stdout}"
    );
    assert_eq!(
        fs::read_to_string(
            sandbox
                .target_dir
                .join("gallery-base-copy/server-rs/crates/af-protocol/src/lib.rs")
        )
        .expect("read base copy af-protocol"),
        "pub fn proto() -> u32 { 42 }\n"
    );
}

#[test]
fn gallery_gate_cleans_stale_af_protocol_for_pre_protocol_baseline() {
    let sandbox = GateSandbox::with_protocol_workspace("pre-protocol-base", false);
    run_git(&sandbox.repo, &["checkout", "-b", "add-protocol"]);
    write_workspace_fixture(&sandbox.repo, &sandbox.product_dir, true);
    fs::write(sandbox.product_dir.join("marker.txt"), "head").expect("update marker");
    run_git(&sandbox.repo, &["add", "."]);
    run_git(&sandbox.repo, &["commit", "-m", "add af-protocol dep"]);

    let stale_base_proto = sandbox
        .target_dir
        .join("gallery-base-copy/server-rs/crates/af-protocol");
    fs::create_dir_all(&stale_base_proto).expect("create stale base protocol dir");
    fs::write(stale_base_proto.join("stale.txt"), "stale\n").expect("seed stale file");

    let meta_log = sandbox.root.join("meta.log");
    let output = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"head\"]}",
            base_json: Some("{\"items\":[\"base\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: None,
            diff_log: None,
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("cache=miss verdict=needs-approval"),
        "stdout:\n{stdout}"
    );
    assert!(!stale_base_proto.exists());
    assert!(
        sandbox
            .target_dir
            .join("gallery-copy/server-rs/crates/af-protocol/Cargo.toml")
            .is_file()
    );
    let manifests = resolved_af_protocol_paths(&meta_log);
    assert_eq!(manifests.len(), 1);
    assert_eq!(
        manifests[0],
        fs::canonicalize(
            sandbox
                .target_dir
                .join("gallery-copy/server-rs/crates/af-protocol")
        )
        .expect("canonical head af-protocol")
    );
}

fn write_af_policy_crate(repo: &Path, lib_src: &str) {
    let policy_src = repo.join("server-rs/crates/af-policy/src");
    fs::create_dir_all(&policy_src).expect("create af-policy/src");
    fs::write(
        repo.join("server-rs/crates/af-policy/Cargo.toml"),
        "[package]\nname = \"af-policy\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .expect("write af-policy Cargo.toml");
    fs::write(policy_src.join("lib.rs"), lib_src).expect("write af-policy lib.rs");
}

fn enable_af_policy_in_protocol(repo: &Path, policy_src: &str) {
    fs::write(
        repo.join("server-rs/crates/af-protocol/Cargo.toml"),
        "[package]\nname = \"af-protocol\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\naf-policy = { path = \"../af-policy\" }\n",
    )
    .expect("write af-protocol Cargo.toml with af-policy dep");
    write_af_policy_crate(repo, policy_src);
}

fn resolved_af_policy_path_from_protocol(protocol_dir: &Path) -> Option<PathBuf> {
    let out = Command::new("cargo")
        .args([
            "metadata",
            "--format-version",
            "1",
            "--no-deps",
            "--manifest-path",
        ])
        .arg(protocol_dir.join("Cargo.toml"))
        .output()
        .expect("run cargo metadata on af-protocol");
    assert!(
        out.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    let doc: serde_json::Value =
        serde_json::from_slice(&out.stdout).expect("parse af-protocol cargo metadata json");
    let pkgs = doc["packages"].as_array().expect("packages array");
    pkgs.iter()
        .filter(|pkg| pkg["name"].as_str() == Some("af-protocol"))
        .flat_map(|pkg| pkg["dependencies"].as_array().into_iter().flatten())
        .find(|dep| dep["name"].as_str() == Some("af-policy"))
        .and_then(|dep| dep["path"].as_str())
        .map(|path| fs::canonicalize(path).expect("canonicalize af-policy path"))
}

#[test]
fn gallery_gate_tracks_af_policy_dirty_baseline_invalidation_and_bounded_cache_key() {
    let sandbox = GateSandbox::with_protocol_workspace("policy-dirty-cache", true);
    enable_af_policy_in_protocol(&sandbox.repo, "pub fn policy() -> u32 { 1 }\n");
    run_git(&sandbox.repo, &["add", "."]);
    run_git(&sandbox.repo, &["commit", "-m", "add af-policy crate"]);

    let build_log = sandbox.root.join("build.log");
    let diff_log = sandbox.root.join("diff.log");
    let meta_log = sandbox.root.join("meta.log");

    let clean_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"clean-policy\"]}",
            base_json: None,
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: Some(&diff_log),
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let clean_stdout = String::from_utf8_lossy(&clean_out.stdout);
    let clean_stderr = String::from_utf8_lossy(&clean_out.stderr);
    assert_eq!(
        clean_out.status.code(),
        Some(0),
        "stdout:\n{clean_stdout}\nstderr:\n{clean_stderr}"
    );
    assert!(clean_stdout.contains("cache=seeded verdict=pass"));

    let cache_files: Vec<String> = fs::read_dir(sandbox.target_dir.join("gallery-cache"))
        .expect("read gallery-cache")
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".json"))
        .collect();
    assert_eq!(cache_files.len(), 1, "cache_files={cache_files:?}");
    let gate_source = fs::read_to_string(repo_root().join("tools/gallery-gate.sh"))
        .expect("read tools/gallery-gate.sh");
    let cache_salt = gate_source
        .lines()
        .find_map(|line| line.strip_prefix("CACHE_SCHEMA_SALT=\"")?.strip_suffix('"'))
        .expect("CACHE_SCHEMA_SALT");
    assert!(
        cache_salt.strip_prefix("tree-v").is_some_and(|version| {
            !version.is_empty() && version.bytes().all(|byte| byte.is_ascii_digit())
        }),
        "CACHE_SCHEMA_SALT must look like tree-v<number>: {cache_salt:?}"
    );
    let cache_prefix = format!("{cache_salt}-");
    assert!(
        cache_files[0].starts_with(&cache_prefix)
            && cache_files[0].len() == cache_prefix.len() + 64 + ".json".len(),
        "cache filename must be fixed-length sha256 (< 255 bytes): {}",
        cache_files[0]
    );
    let head_proto_paths = resolved_af_protocol_paths(&meta_log);
    assert_eq!(head_proto_paths.len(), 1);
    assert_eq!(
        resolved_af_policy_path_from_protocol(&head_proto_paths[0]),
        Some(
            fs::canonicalize(
                sandbox
                    .target_dir
                    .join("gallery-copy/server-rs/crates/af-policy")
            )
            .expect("canonical head af-policy")
        )
    );

    fs::write(
        sandbox.repo.join("server-rs/crates/af-policy/src/lib.rs"),
        "pub fn policy() -> u32 { 2 }\n",
    )
    .expect("dirty af-policy lib.rs");
    let _ = fs::remove_dir_all(sandbox.target_dir.join("gallery-cache"));
    fs::write(&build_log, "").expect("clear build log");
    fs::write(&meta_log, "").expect("clear meta log");

    let dirty_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"dirty-policy\"]}",
            base_json: Some("{\"items\":[\"base-policy\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: Some(&diff_log),
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let dirty_stdout = String::from_utf8_lossy(&dirty_out.stdout);
    let dirty_stderr = String::from_utf8_lossy(&dirty_out.stderr);
    assert_eq!(
        dirty_out.status.code(),
        Some(0),
        "stdout:\n{dirty_stdout}\nstderr:\n{dirty_stderr}"
    );
    assert!(
        dirty_stdout.contains("cache=miss"),
        "stdout:\n{dirty_stdout}"
    );
    assert_eq!(
        fs::read_to_string(&build_log)
            .expect("builds")
            .lines()
            .count(),
        2
    );
    assert!(
        fs::read_to_string(&diff_log)
            .expect("diff log")
            .contains("dirty=1")
    );
    let dirty_proto_paths = resolved_af_protocol_paths(&meta_log);
    assert_eq!(dirty_proto_paths.len(), 2);
    for proto_path in &dirty_proto_paths {
        let resolved_policy = resolved_af_policy_path_from_protocol(proto_path)
            .expect("af-policy must resolve from copied af-protocol");
        assert_eq!(
            resolved_policy,
            proto_path.parent().unwrap().join("af-policy")
        );
    }
    assert_eq!(
        fs::read_to_string(
            sandbox
                .target_dir
                .join("gallery-copy/server-rs/crates/af-policy/src/lib.rs")
        )
        .expect("head af-policy"),
        "pub fn policy() -> u32 { 2 }\n"
    );
    assert_eq!(
        fs::read_to_string(
            sandbox
                .target_dir
                .join("gallery-base-copy/server-rs/crates/af-policy/src/lib.rs")
        )
        .expect("base af-policy"),
        "pub fn policy() -> u32 { 1 }\n"
    );

    run_git(
        &sandbox.repo,
        &["add", "server-rs/crates/af-policy/src/lib.rs"],
    );
    run_git(&sandbox.repo, &["commit", "-m", "bump af-policy on main"]);
    run_git(&sandbox.repo, &["checkout", "-b", "feat-after-policy"]);
    sandbox.commit_product_marker("head-after-policy", "head change");

    let post_policy_out = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"head-v2\"]}",
            base_json: Some("{\"items\":[\"base-v2\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: Some(&build_log),
            diff_log: None,
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let post_stdout = String::from_utf8_lossy(&post_policy_out.stdout);
    let post_stderr = String::from_utf8_lossy(&post_policy_out.stderr);
    assert_eq!(
        post_policy_out.status.code(),
        Some(0),
        "stdout:\n{post_stdout}\nstderr:\n{post_stderr}"
    );
    assert!(
        post_stdout.contains("cache=miss verdict=needs-approval"),
        "af-policy tree change on base must invalidate cache:\n{post_stdout}"
    );
    assert_eq!(
        fs::read_to_string(
            sandbox
                .target_dir
                .join("gallery-base-copy/server-rs/crates/af-policy/src/lib.rs")
        )
        .expect("updated base af-policy"),
        "pub fn policy() -> u32 { 2 }\n"
    );
}

#[test]
fn gallery_gate_cleans_stale_af_policy_for_pre_policy_baseline() {
    let sandbox = GateSandbox::with_protocol_workspace("pre-policy-base", true);
    run_git(&sandbox.repo, &["checkout", "-b", "add-policy"]);
    enable_af_policy_in_protocol(&sandbox.repo, "pub fn policy() -> u32 { 9 }\n");
    fs::write(sandbox.product_dir.join("marker.txt"), "head-with-policy").expect("update marker");
    run_git(&sandbox.repo, &["add", "."]);
    run_git(&sandbox.repo, &["commit", "-m", "add af-policy dep"]);

    let stale_base_policy = sandbox
        .target_dir
        .join("gallery-base-copy/server-rs/crates/af-policy");
    fs::create_dir_all(&stale_base_policy).expect("create stale base policy dir");
    fs::write(stale_base_policy.join("stale.txt"), "stale\n").expect("seed stale file");

    let meta_log = sandbox.root.join("meta.log");
    let output = sandbox.run_with_real_cargo(
        RunOpts {
            args: &["--base", "main", "--only", "*"],
            write_mode: "both",
            fresh_json: "{\"items\":[\"head\"]}",
            base_json: Some("{\"items\":[\"base\"]}"),
            diff_mode: "ok",
            observe_log: None,
            build_log: None,
            diff_log: None,
            apply_log: None,
            check_log: None,
        },
        true,
        Some(&meta_log),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout:\n{stdout}\nstderr:\n{stderr}"
    );
    assert!(
        stdout.contains("cache=miss verdict=needs-approval"),
        "stdout:\n{stdout}"
    );
    assert!(!stale_base_policy.exists());
    assert!(
        sandbox
            .target_dir
            .join("gallery-base-copy/server-rs/crates/af-protocol/Cargo.toml")
            .is_file()
    );
    assert!(
        sandbox
            .target_dir
            .join("gallery-copy/server-rs/crates/af-policy/Cargo.toml")
            .is_file()
    );
    let proto_paths = resolved_af_protocol_paths(&meta_log);
    assert_eq!(proto_paths.len(), 2);
    assert_eq!(
        resolved_af_policy_path_from_protocol(&proto_paths[0]),
        Some(
            fs::canonicalize(
                sandbox
                    .target_dir
                    .join("gallery-copy/server-rs/crates/af-policy")
            )
            .expect("canonical head af-policy")
        )
    );
    assert_eq!(resolved_af_policy_path_from_protocol(&proto_paths[1]), None);
}
