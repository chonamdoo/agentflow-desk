#!/usr/bin/env bash
if [ -z "${BASH_VERSION:-}" ]; then exec bash "$0" "$@"; fi
set +o posix
set -euo pipefail

if [ "${AFDESK_B_OFF:-0}" = "1" ] || [ "${AF_B_OFF:-0}" = "1" ]; then
  if [ "${1:-}" = "--all" ]; then
    echo "check-anneal FAIL: --all requires an enabled Class B gate" >&2
    exit 2
  fi
  echo "check-anneal: skipped (Class B disabled via AFDESK_B_OFF/AF_B_OFF)"
  exit 0
fi

if [ "${ANNEAL_ALLOW_UNSANDBOXED:-0}" = "1" ]; then
  if [ -n "${CI:-}" ]; then
    echo "check-anneal FAIL: ANNEAL_ALLOW_UNSANDBOXED=1 is forbidden in CI" >&2
    exit 2
  fi
  echo "check-anneal WARNING: ANNEAL_ALLOW_UNSANDBOXED=1 disables --require-untainted and --require-containment" >&2
fi

SCRIPT_DIR=$(cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd)
DEFAULT_REQ="$REPO_ROOT/design/anneal/hold_gate_scalars/request.json"
if [ "$#" -gt 1 ]; then
  echo "usage: $0 [--all | request.json]" >&2
  exit 2
fi
if [ "${1:-}" = "--all" ]; then
  export LC_ALL=C
  shopt -s nullglob dotglob
  requests=("$REPO_ROOT"/design/anneal/*/request.json)
  if [ "${#requests[@]}" -eq 0 ]; then
    echo "check-anneal FAIL: no package requests found" >&2
    exit 2
  fi
  for request in "${requests[@]}"; do
    package=$(basename "$(dirname "$request")")
    bash "$0" "$request"
    echo "check-anneal: $package PASS (BodyVerified + Proof.verify)"
  done
  exit 0
fi
REQ="${1:-$DEFAULT_REQ}"

MANIFEST_LINES=$(python3 - "$REPO_ROOT" "$REQ" <<'PYTHON'
import json
import re
import sys
from pathlib import Path

repo, request = (Path(arg).resolve() for arg in sys.argv[1:])
def inside(path):
    path = path.resolve()
    if path != repo and repo not in path.parents:
        sys.exit(f"check-anneal FAIL: {path} is outside repo root {repo}")
    return path

def read(path):
    try:
        return inside(path).read_text(encoding="utf-8")
    except (OSError, UnicodeError) as error:
        sys.exit(f"check-anneal FAIL: {error}")

data = json.loads(read(request))
comp, proof = data["compilation"], data["proof"]
rust_root = inside(request.parent / comp["source_root"])
proof_root = inside(request.parent / proof["source_root"])
sources = [(proof_root / src["path"]).resolve() for src in proof["sources"]]
for path in set(sources).union(request.parent.rglob("*.lean")):
    if re.search(r"\bsorry\b", read(path)):
        sys.exit(f"check-anneal FAIL: sorry in {path.relative_to(repo)}")
print(request.relative_to(repo))
paths = [repo / "tools/check-anneal.sh", request, *sources]
paths.extend(rust_root / path for path in [comp["crate_root"], *comp["source_files"]])
for path in dict.fromkeys(inside(p).relative_to(repo) for p in paths):
    print(path)
PYTHON
)

OS=$(uname -s)
if [ "$OS" = "Darwin" ]; then
  if ! command -v limactl >/dev/null 2>&1; then
    echo "check-anneal FAIL: limactl is required on macOS because google/anneal requires Linux (/proc + ExecSeal)" >&2
    exit 2
  fi
  REQ_REL=""
  TAR_PATHS=()
  while IFS= read -r line; do
    if [ -z "$REQ_REL" ]; then
      REQ_REL="$line"
    else
      TAR_PATHS+=("$line")
    fi
  done <<<"$MANIFEST_LINES"

  INSTANCE="${ANNEAL_LIMA_INSTANCE:-af-anneal}"
  LIMA_TMP_DIR=""
  cleanup_lima_cfg() {
    if [ -n "${LIMA_TMP_DIR:-}" ] && [ -e "$LIMA_TMP_DIR" ]; then
      rm -rf "$LIMA_TMP_DIR"
    fi
  }
  trap cleanup_lima_cfg EXIT

  LIMA_INSTANCES=$(limactl list -q 2>/dev/null || true)
  if ! printf '%s\n' "$LIMA_INSTANCES" | grep -Fx -- "$INSTANCE" >/dev/null; then
    LIMA_TMP_DIR=$(mktemp -d "${TMPDIR:-/tmp}/af-anneal-lima.XXXXXX")
    LIMA_CFG="$LIMA_TMP_DIR/lima.yaml"
    cat <<'EOF' >"$LIMA_CFG"
minimumLimaVersion: 2.0.0
vmType: vz
arch: aarch64
cpus: 6
memory: 8GiB
disk: 25GiB
containerd:
  system: false
  user: false
mounts: []
images:
  - location: "https://cloud-images.ubuntu.com/minimal/releases/noble/release-20261203/ubuntu-24.04-minimal-cloudimg-arm64.img"
    arch: "aarch64"
    digest: "sha256:2918d259f1cf0139b452a6c77d780bda5bffd32368f9065931273947737910f7"
EOF
    limactl start --name="$INSTANCE" --tty=false "$LIMA_CFG"
  else
    VM_STATE=$(limactl list --format '{{.Name}} {{.Status}}' | awk -v n="$INSTANCE" '$1 == n { print $2 }')
    if [ "$VM_STATE" != "Running" ]; then
      limactl start --tty=false "$INSTANCE"
    fi
  fi

  MOUNTS=$(limactl list --format '{{json .Config.Mounts}}' "$INSTANCE")
  case "$MOUNTS" in
    null | "[]") ;;
    *)
      echo "check-anneal FAIL: $INSTANCE has host mounts ($MOUNTS); delete and recreate with mounts: [] (limactl delete $INSTANCE)" >&2
      exit 2
      ;;
  esac

  limactl shell --workdir /tmp "$INSTANCE" -- bash -c '
set -euo pipefail
if mount | grep -q virtiofs; then
  echo "check-anneal FAIL: virtiofs host mount detected inside guest VM" >&2
  exit 2
fi
CACHE="${XDG_CACHE_HOME:-$HOME/.cache}/agentflow-anneal"
READY="$CACHE/.vm-ready"
if [ ! -f "$READY" ]; then
  sudo apt-get update
  sudo DEBIAN_FRONTEND=noninteractive apt-get install -y \
    build-essential pkg-config zlib1g-dev bubblewrap zstd curl git ca-certificates
  mkdir -p "$CACHE"
  printf "ready\n" >"$READY"
fi
'

  /usr/bin/tar --no-mac-metadata --no-xattrs -C "$REPO_ROOT" -cf - "${TAR_PATHS[@]}" | \
    limactl shell --workdir /tmp "$INSTANCE" -- bash -c '
set -euo pipefail
REQ_REL="$1"
B_OFF="$2"
B_OFF_ALT="$3"
UNSANDBOXED="$4"
HOST_CI="$5"
HOST_CACHE="$6"
if mount | grep -q virtiofs; then
  echo "check-anneal FAIL: virtiofs host mount detected inside guest VM" >&2
  exit 2
fi
STAGE=$(mktemp -d "${TMPDIR:-/tmp}/af-anneal-stage.XXXXXX")
trap "rm -rf \"$STAGE\"" EXIT
tar -C "$STAGE" -xf -
cd "$STAGE"
env \
  AFDESK_B_OFF="$B_OFF" \
  AF_B_OFF="$B_OFF_ALT" \
  ANNEAL_ALLOW_UNSANDBOXED="$UNSANDBOXED" \
  CI="$HOST_CI" \
  ANNEAL_CACHE_DIR="$HOST_CACHE" \
  bash "$STAGE/tools/check-anneal.sh" "$STAGE/$REQ_REL"
' _ "$REQ_REL" "${AFDESK_B_OFF:-}" "${AF_B_OFF:-}" "${ANNEAL_ALLOW_UNSANDBOXED:-}" "${CI:-}" "${ANNEAL_CACHE_DIR:-}"
  exit $?
fi

if [ "$OS" != "Linux" ]; then
  echo "check-anneal FAIL: unsupported OS $OS (expected Linux or macOS with Lima VM)" >&2
  exit 2
fi

ARCH=$(uname -m)
case "$ARCH" in
  x86_64)
    RUST_TRIPLE="x86_64-unknown-linux-gnu"
    LEAN_PLATFORM="linux"
    LEAN_TAR_SHA256="7289597a44543246c9227b8cae501767e095ce17f6d448b95fc4a8dc97268f6d"
    LEAN_BIN_SHA256="bf8d54e4714cc4b03d3f6bb34c83b7202b87e49c8bfcbff6895c085bb90ceb38"
    ;;
  aarch64 | arm64)
    RUST_TRIPLE="aarch64-unknown-linux-gnu"
    LEAN_PLATFORM="linux_aarch64"
    LEAN_TAR_SHA256="c8f0f8a3920e839718b1343e6781fd80a3e9b1024fbcd7078eb30f54e806b028"
    LEAN_BIN_SHA256="72d674b469a5732f69b4d6408c215040c227cc25b4c6b7c7826c16fe19e088b3"
    ;;
  *)
    echo "check-anneal FAIL: unsupported Linux architecture $ARCH" >&2
    exit 2
    ;;
esac

rust_component_sha256() {
  case "$1" in
    cargo-nightly-x86_64-unknown-linux-gnu.tar.gz) echo "4301d35467eeb494034ecfa9136b5febbb7c79b765c79239517cb09f38dd95dc" ;;
    rustc-nightly-x86_64-unknown-linux-gnu.tar.gz) echo "c57dd5dc0d0bc85d59dca541f20cf04250e9b2f210550ce1425e97b401714131" ;;
    rust-std-nightly-x86_64-unknown-linux-gnu.tar.gz) echo "7c8dfe8019cf0d340195c61f36f0210a9e2cf267107e96ef903d0d9184a3e1c5" ;;
    rustc-dev-nightly-x86_64-unknown-linux-gnu.tar.gz) echo "a114ca5cd99072a9fc59df5d2e5cf081636c04818f4af5dba81f9054da4fd39e" ;;
    llvm-tools-nightly-x86_64-unknown-linux-gnu.tar.gz) echo "16118c228a994eb210f1f3b5007d87f62889d9b7f31ee7d1d90f6763ac89a8b9" ;;
    cargo-nightly-aarch64-unknown-linux-gnu.tar.gz) echo "009c5a3658da66363a69bd810ae893909a5884fbc6e1f1d5ab96897aaa8ba79d" ;;
    rustc-nightly-aarch64-unknown-linux-gnu.tar.gz) echo "76cc8b6e3c089635cf621e5e0b63f5815c8a166b9c93eabc6ef998a896bcbc3e" ;;
    rust-std-nightly-aarch64-unknown-linux-gnu.tar.gz) echo "c9a350e9d36ae269ec3ab2d1d6d810ecf601dbceac11ae0f715a32ee14e7bf92" ;;
    rustc-dev-nightly-aarch64-unknown-linux-gnu.tar.gz) echo "0064808492a1748f80bba53dc89f26719d131752e9573b3697f612e2b9155c5e" ;;
    llvm-tools-nightly-aarch64-unknown-linux-gnu.tar.gz) echo "cb36c131b8a17ea2c0b31dbb886577dae0b91d844f9d45a4cfe8e9756c2a2d8c" ;;
    *)
      echo "check-anneal FAIL: no pinned SHA-256 for Rust component $1" >&2
      return 1
      ;;
  esac
}

ANNEAL_REPO="https://github.com/google/anneal.git"
ANNEAL_COMMIT="05c55059cca9179c9baf5210f372acf58c834e87"
RUST_DATE="2026-05-31"
RUST_COMMIT="f8a08b688cbe60acc386ed1fbd1b7cbaaf5576b1"
LEAN_VERSION="4.35.0"

CACHE="${ANNEAL_CACHE_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/agentflow-anneal}"
mkdir -p "$CACHE"

TMP_RUN=$(mktemp -d "${TMPDIR:-/tmp}/af-anneal-run.XXXXXX")
ACTIVE_CACHE_STAGE=""
cleanup_linux_run() {
  rm -rf "$TMP_RUN"
  if [ -n "${ACTIVE_CACHE_STAGE:-}" ] && [ -e "$ACTIVE_CACHE_STAGE" ]; then
    rm -rf "$ACTIVE_CACHE_STAGE"
  fi
}
trap cleanup_linux_run EXIT

ensure_anneal_src() {
  local src="$CACHE/src"
  if [ -d "$src/.git" ] && [ "$(git -C "$src" rev-parse HEAD 2>/dev/null || true)" = "$ANNEAL_COMMIT" ]; then
    return 0
  fi
  rm -rf "$src"
  git init -q "$src"
  git -C "$src" remote add origin "$ANNEAL_REPO"
  git -C "$src" fetch -q --depth 1 origin "$ANNEAL_COMMIT"
  git -C "$src" checkout -q --detach "$ANNEAL_COMMIT"
  test "$(git -C "$src" rev-parse HEAD)" = "$ANNEAL_COMMIT"
}

ensure_lean() {
  local lean_dir="$CACHE/lean"
  local marker="${LEAN_VERSION}:${LEAN_BIN_SHA256}"
  local actual_bin_sha=""
  if [ "$(cat "$lean_dir/.complete" 2>/dev/null || true)" = "$marker" ] && \
     [ -x "$lean_dir/bin/lean" ] && \
     [ -f "$lean_dir/lib/lean/Init/Core.olean" ]; then
    actual_bin_sha=$(sha256sum "$lean_dir/bin/lean" | awk '{print $1}')
    if [ "$actual_bin_sha" = "$LEAN_BIN_SHA256" ]; then
      return 0
    fi
  fi
  rm -rf "$lean_dir"
  local url="https://github.com/leanprover/lean4/releases/download/v${LEAN_VERSION}/lean-${LEAN_VERSION}-${LEAN_PLATFORM}.tar.zst"
  local archive="$TMP_RUN/lean.tar.zst"
  ACTIVE_CACHE_STAGE=$(mktemp -d "$CACHE/.lean-stage.XXXXXX")
  curl -fsSL "$url" -o "$archive"
  echo "$LEAN_TAR_SHA256  $archive" | sha256sum -c - >/dev/null
  tar --zstd --strip-components=1 -xf "$archive" -C "$ACTIVE_CACHE_STAGE"
  actual_bin_sha=$(sha256sum "$ACTIVE_CACHE_STAGE/bin/lean" | awk '{print $1}')
  test "$actual_bin_sha" = "$LEAN_BIN_SHA256"
  printf '%s\n' "$marker" >"$ACTIVE_CACHE_STAGE/.complete"
  mv "$ACTIVE_CACHE_STAGE" "$lean_dir"
  ACTIVE_CACHE_STAGE=""
}

install_rust_component() {
  local stage="$1"
  local filename="$2"
  local expected_sha=""
  expected_sha=$(rust_component_sha256 "$filename")
  local url="https://static.rust-lang.org/dist/${RUST_DATE}/${filename}"
  local dl="$TMP_RUN/rust-dl"
  local ex="$TMP_RUN/rust-ex"
  mkdir -p "$dl" "$ex"
  curl -fsSL "$url" -o "$dl/${filename}"
  echo "$expected_sha  $dl/${filename}" | sha256sum -c - >/dev/null
  tar -xzf "$dl/${filename}" -C "$ex"
  local top_dir=""
  for cand in "$ex"/*; do
    if [ -d "$cand" ]; then
      top_dir="$cand"
      break
    fi
  done
  test -n "$top_dir" && test -d "$top_dir"
  local comp_dir=""
  for cand in "$top_dir"/*; do
    if [ -d "$cand" ]; then
      comp_dir="$cand"
      break
    fi
  done
  test -d "$comp_dir"
  cp -af "$comp_dir"/* "$stage/"
  rm -rf "$dl" "$ex"
}

ensure_rust() {
  local rust_dir="$CACHE/rust"
  local marker="${RUST_COMMIT}:${RUST_TRIPLE}"
  local rustc_vv=""
  if [ "$(cat "$rust_dir/.complete" 2>/dev/null || true)" = "$marker" ] && \
     [ -x "$rust_dir/bin/rustc" ] && [ -x "$rust_dir/bin/cargo" ] && \
     [ -d "$rust_dir/lib/rustlib/$RUST_TRIPLE/lib" ] && \
     [ -d "$rust_dir/lib/rustlib/x86_64-unknown-linux-gnu/lib" ]; then
    rustc_vv=$(LD_LIBRARY_PATH="$rust_dir/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$rust_dir/bin/rustc" -vV 2>/dev/null || true)
    case "$rustc_vv" in
      *"$RUST_COMMIT"*) return 0 ;;
    esac
  fi
  rm -rf "$rust_dir"
  ACTIVE_CACHE_STAGE=$(mktemp -d "$CACHE/.rust-stage.XXXXXX")
  for comp in cargo rustc rust-std rustc-dev llvm-tools; do
    install_rust_component "$ACTIVE_CACHE_STAGE" "${comp}-nightly-${RUST_TRIPLE}.tar.gz"
  done
  if [ "$RUST_TRIPLE" != "x86_64-unknown-linux-gnu" ]; then
    install_rust_component "$ACTIVE_CACHE_STAGE" "rust-std-nightly-x86_64-unknown-linux-gnu.tar.gz"
  fi
  rustc_vv=$(LD_LIBRARY_PATH="$ACTIVE_CACHE_STAGE/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$ACTIVE_CACHE_STAGE/bin/rustc" -vV)
  case "$rustc_vv" in
    *"$RUST_COMMIT"*) ;;
    *)
      echo "check-anneal FAIL: rustc commit mismatch ($RUST_COMMIT not found)" >&2
      return 1
      ;;
  esac
  LD_LIBRARY_PATH="$ACTIVE_CACHE_STAGE/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" "$ACTIVE_CACHE_STAGE/bin/cargo" --version >/dev/null
  printf '%s\n' "$marker" >"$ACTIVE_CACHE_STAGE/.complete"
  mv "$ACTIVE_CACHE_STAGE" "$rust_dir"
  ACTIVE_CACHE_STAGE=""
}

ensure_tools() {
  local cli_bin="$CACHE/cli/bin/cargo-anneal"
  local cap_bin="$CACHE/capture/bin/anneal-rustc-capture"
  if [ -x "$cli_bin" ] && [ -x "$cap_bin" ] && \
     [ "$(cat "$CACHE/cli/.commit" 2>/dev/null || true)" = "$ANNEAL_COMMIT" ] && \
     [ "$(cat "$CACHE/capture/.commit" 2>/dev/null || true)" = "$ANNEAL_COMMIT" ]; then
    return 0
  fi
  local bld="$TMP_RUN/bld"
  mkdir -p "$bld"
  if [ ! -x "$cli_bin" ] || [ "$(cat "$CACHE/cli/.commit" 2>/dev/null || true)" != "$ANNEAL_COMMIT" ]; then
    rm -rf "$CACHE/cli"
    CARGO_TARGET_DIR="$bld/cli" \
    RUSTC="$CACHE/rust/bin/rustc" \
    LD_LIBRARY_PATH="$CACHE/rust/lib" \
    "$CACHE/rust/bin/cargo" install --locked --path "$CACHE/src/trusted/cargo-anneal" --root "$CACHE/cli" --force
    printf '%s\n' "$ANNEAL_COMMIT" >"$CACHE/cli/.commit"
  fi
  if [ ! -x "$cap_bin" ] || [ "$(cat "$CACHE/capture/.commit" 2>/dev/null || true)" != "$ANNEAL_COMMIT" ]; then
    rm -rf "$CACHE/capture"
    CARGO_TARGET_DIR="$bld/capture" \
    RUSTC="$CACHE/rust/bin/rustc" \
    LD_LIBRARY_PATH="$CACHE/rust/lib" \
    RUSTFLAGS="-Lnative=$CACHE/rust/lib -Clink-arg=-Wl,-rpath,$CACHE/rust/lib" \
    "$CACHE/rust/bin/cargo" install --locked --path "$CACHE/src/trusted/rustc-capture" --root "$CACHE/capture" --force
    printf '%s\n' "$ANNEAL_COMMIT" >"$CACHE/capture/.commit"
  fi
  rm -rf "$bld"
}

ensure_anneal_src
ensure_lean
ensure_rust
ensure_tools

mkdir -p "$CACHE/olean-cache"

VERIFY_ARGS=(
  verify
  --request "$REQ"
  --capture "$CACHE/capture/bin/anneal-rustc-capture"
  --lean "$CACHE/lean/bin/lean"
  --sysroot "$CACHE/rust"
  --olean-cache-dir "$CACHE/olean-cache"
  --artifacts "$TMP_RUN/artifacts"
  --receipt-out "$TMP_RUN/receipt.json"
)
if [ "${ANNEAL_ALLOW_UNSANDBOXED:-0}" = "1" ]; then
  VERIFY_ARGS+=(--allow-unsandboxed-elaboration)
fi

set +e
"$CACHE/cli/bin/cargo-anneal" "${VERIFY_ARGS[@]}"
VERIFY_RC=$?
set -e

if [ -s "$TMP_RUN/receipt.json" ]; then
  echo "--- receipt.json ---"
  cat "$TMP_RUN/receipt.json"
  echo ""
fi

if [ "$VERIFY_RC" -ne 0 ]; then
  exit "$VERIFY_RC"
fi

INSPECT_ARGS=(
  inspect "$TMP_RUN/receipt.json"
  --require-crate-scope
  --verify-artifacts "$TMP_RUN/artifacts"
  --require-exact-artifacts
  --allowed-axioms propext,Quot.sound
  --allow-anneal-unstable capture_alpha,mir_ast,mir_semantics
)
if [ "${ANNEAL_ALLOW_UNSANDBOXED:-0}" != "1" ]; then
  INSPECT_ARGS+=(--require-untainted --require-containment)
fi

"$CACHE/cli/bin/cargo-anneal" "${INSPECT_ARGS[@]}"
