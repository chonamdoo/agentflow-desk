#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
MANIFEST="server-rs/Cargo.toml"
NEXTEST_CONFIG_SRC="${MANIFEST%/*}/.config/nextest.toml"
SERVER_PKG="af-desk-server"
SERVER_FEATURE="test-support"
SERVER_CRATE="server-rs/crates/$SERVER_PKG"
MERGED_BIN="all"
NAME_PATTERN='^[A-Za-z0-9_:-]+$'
NESTED_CARGO_PKG="af-desk-tools"
NESTED_CARGO_BINARIES=(release_audit_gate settings_effect_gate prebuilt_test_binaries)
FALLBACK_CPUS=4
TARGET_SECONDS=298
TARGET_REF_CPUS=18
SLOWEST_TEST_LIMIT=10
COUNT_PATTERN='^[1-9][0-9]*$'
NONNEG_COUNT_PATTERN='^(0|[1-9][0-9]{0,8})$'
HASH_PATTERN='^[0-9a-f]{40}$'
MEMORY_DISK_NAME="afm"
MEMORY_DISK_DIR=/var/tmp
MEMORY_DISK_MIN_GB=5
MEMORY_DISK_MAX_GB=6
MEMORY_DISK_DEVICE_PATTERN='^/dev/disk[0-9]+$'
VOLUMES_DIR=/Volumes
MEMORY_VOLUME_PATTERN='^/dev/disk[0-9]+s[0-9]+$'
GIT_SHIM=/usr/bin/git
XCRUN_BIN=/usr/bin/xcrun
NEXTEST_EXTRA_TESTS=(
  "af-protocol lib feature_discovery::tests::ts_gen_declarations_emit_expected_types"
)
TEST_BINS=(
  "af-skills-mcp desk-skills AFDESK_DESK_SKILLS_BIN"
  "af-journey-runner af-journey-runner AFDESK_JOURNEY_RUNNER_BIN"
  "af-qa-node qa-node AFDESK_QA_NODE_BIN"
  "af-desk-tools af-skill-eval-loop AF_SKILL_EVAL_LOOP_BIN"
)

die() {
  echo "FAIL: $*" >&2
  exit 1
}

usage() {
  echo "Usage: bash tools/server-tests.sh [run|list|verify]"
}

[ "$#" -le 1 ] || { usage >&2; exit 2; }
COMMAND="${1:-run}"
case "$COMMAND" in
  run | list | verify) ;;
  -h | --help) usage; exit 0 ;;
  *) usage >&2; exit 2 ;;
esac

TMPDIR_BASE="${TMPDIR:-/tmp}"
case "$TMPDIR_BASE" in
  /*) ;;
  *)
    [ -d "$TMPDIR_BASE" ] || die "TMPDIR 폴더가 없습니다: $TMPDIR_BASE"
    TMPDIR_BASE="$(CDPATH= cd -P -- "$TMPDIR_BASE" && pwd -P)"
    ;;
esac
export TMPDIR="$TMPDIR_BASE"

cd "$REPO_ROOT"

cargo nextest --version >/dev/null 2>&1 \
  || die "cargo nextest 가 없습니다. 설치: cargo install --locked cargo-nextest"
command -v jq >/dev/null 2>&1 || die "jq 가 없습니다."
command -v python3 >/dev/null 2>&1 || die "python3 가 없습니다."

TARGET_DIR="${CARGO_TARGET_DIR:-server-rs/target}"
case "$TARGET_DIR" in
  /*) ;;
  *) TARGET_DIR="$REPO_ROOT/$TARGET_DIR" ;;
esac
PLAIN_TARGET_DIR="$TARGET_DIR/plain"
NESTED_TARGET_DIR="$TARGET_DIR/nested"
WARM_JOBS="$FALLBACK_CPUS"
DETECTED_CPUS=0
EFFECTIVE_TARGET_SECONDS="$TARGET_SECONDS"
SCCACHE_MANAGED=0
unset CARGO_BUILD_BUILD_DIR
JOBS=(prepare plain server_build server_warm other_build other_warm feature_build server other nested)
for job in "${JOBS[@]}"; do
  printf -v "STATE_$job" '%s' pending
  printf -v "GROUP_$job" '%s' ""
  printf -v "DUR_$job" '%s' 0
  printf -v "PASS_$job" '%s' 0
  printf -v "FAIL_$job" '%s' 0
  printf -v "IGN_$job" '%s' 0
done

any_group_alive() {
  local group
  for group in "$@"; do
    ! kill -0 -- "-$group" 2>/dev/null || return 0
  done
  return 1
}

signal_groups() {
  local signal="$1" group
  shift
  for group in "$@"; do
    kill "-$signal" -- "-$group" 2>/dev/null || true
  done
}

cleanup() {
  local waited=0 limit="${SERVER_TESTS_STOP_SECONDS:-30}" job group
  local -a groups=()
  trap '' INT TERM HUP PIPE
  echo > /dev/null
  for group in $(jobs -p); do
    groups+=("$group")
  done
  for job in "${JOBS[@]}"; do
    group="GROUP_$job"
    [ -z "${!group}" ] || groups+=("${!group}")
  done
  signal_groups TERM ${groups[@]+"${groups[@]}"}
  while any_group_alive ${groups[@]+"${groups[@]}"}; do
    if [ "$waited" -ge "$((limit * 5))" ]; then
      signal_groups KILL ${groups[@]+"${groups[@]}"}
      break
    fi
    sleep 0.2
    waited=$((waited + 1))
  done
  drop_memory_disk
  rm -rf "$WORK_DIR"
}

drop_memory_disk() {
  if [ -n "$MEMORY_DISK" ]; then
    hdiutil detach "$MEMORY_DISK" -force > /dev/null 2>&1 \
      || echo "경고: 메모리 디스크를 떼지 못했습니다. 직접 떼려면: hdiutil detach $MEMORY_DISK -force" >&2 \
      || true
    MEMORY_DISK=""
  fi
  [ -z "$MEMORY_POINT" ] || rmdir "$MEMORY_POINT" 2>/dev/null || true
  [ -z "$MEMORY_ROOT" ] || rmdir "$MEMORY_ROOT" 2>/dev/null || true
  MEMORY_POINT=""
}

mounted_device() {
  mount | awk -v want="$1" '
    { point = $0; sub(/^[^ ]+ on /, "", point); sub(/ \([^()]*\)$/, "", point) }
    point == want && !found { print $1; found = 1 }
  '
}

process_gone() {
  local message
  message="$(LC_ALL=C kill -0 "$1" 2>&1)" && return 1
  case "$message" in *"No such process"*) return 0 ;; esac
  return 1
}

claim_memory_root() {
  [ ! -L "$1" ] || return 1
  [ -d "$1" ] || mkdir -m 700 "$1" 2>/dev/null || return 1
  [ ! -L "$1" ] && [ -d "$1" ] && [ -O "$1" ] && [ "$(ls -ld "$1" | cut -c1-10)" = drwx------ ]
}

drop_left_memory_disks() {
  local root="$1" point pid physical device
  for point in "$root"/*; do
    pid="${point#"$root/"}"
    [ -d "$point" ] && [ ! -L "$point" ] && [ -O "$point" ] && [[ "$pid" =~ $COUNT_PATTERN ]] || continue
    [ "$pid" = "$$" ] || process_gone "$pid" || continue
    physical="$(cd "$point" && pwd -P)" || continue
    device="$(mounted_device "$physical")" || continue
    [ -n "$device" ] || device="$(mounted_device "$VOLUMES_DIR/$MEMORY_DISK_NAME-$pid")" || continue
    [ -z "$device" ] || hdiutil detach "$device" -force > /dev/null 2>&1 || continue
    rmdir "$point" 2>/dev/null || true
  done
}

mount_memory_disk() {
  local size="$1" name="$2" point="$3" volume taken
  [ ! -e "$VOLUMES_DIR/$name" ] || return 1
  taken="$(mounted_device "$VOLUMES_DIR/$name")" && [ -z "$taken" ] || return 1
  MEMORY_DISK="$(hdiutil attach -nomount "ram://$((size * 2097152))" 2>/dev/null | awk 'NR == 1 { print $1 }')" \
    || MEMORY_DISK=""
  if ! [[ "$MEMORY_DISK" =~ $MEMORY_DISK_DEVICE_PATTERN ]]; then
    MEMORY_DISK=""
    return 1
  fi
  diskutil eraseDisk APFS "$name" "$MEMORY_DISK" > /dev/null 2>&1 || return 1
  volume="$(mounted_device "$VOLUMES_DIR/$name")" || return 1
  [[ "$volume" =~ $MEMORY_VOLUME_PATTERN ]] || return 1
  diskutil unmount "$volume" > /dev/null 2>&1 || return 1
  diskutil mount nobrowse -mountPoint "$point" "$volume" > /dev/null 2>&1 || return 1
  MEMORY_DISK="$volume"
  chmod 700 "$point" && : > "$point/.metadata_never_index"
}

use_memory_disk() {
  local limit="${SERVER_TESTS_MEMORY_DISK_GB:-$MEMORY_DISK_MAX_GB}" root="$MEMORY_DISK_DIR/$MEMORY_DISK_NAME-$UID" bytes size name point
  TEST_TMP_DIR=""
  if [ "$(uname -s)" = Darwin ]; then
    [ "$limit" = 0 ] || [[ "$limit" =~ $COUNT_PATTERN ]] \
      || die "SERVER_TESTS_MEMORY_DISK_GB 는 0 이상의 정수여야 합니다: '$limit'"
    if claim_memory_root "$root"; then
      MEMORY_ROOT="$root"
      drop_left_memory_disks "$root"
    fi
  fi
  if [ "$(uname -s)" = Darwin ] && [ "$limit" != 0 ]; then
    bytes="$(sysctl -n hw.memsize 2>/dev/null)" || bytes=0
    size=$((bytes / 1073741824 / 4))
    [ "$size" -le "$limit" ] || size="$limit"
    name="$MEMORY_DISK_NAME-$$"
    point="$root/$$"
    if [ -n "$MEMORY_ROOT" ] && [ "$size" -ge "$MEMORY_DISK_MIN_GB" ] && mkdir -m 700 "$point" 2>/dev/null; then
      MEMORY_POINT="$point"
      if mount_memory_disk "$size" "$name" "$point"; then
        TEST_TMP_DIR="$point"
        echo "==> [+${SECONDS}s] 시험 임시 폴더: ${size}GB 메모리 디스크 $TEST_TMP_DIR"
      fi
    fi
    if [ -z "$TEST_TMP_DIR" ]; then
      drop_memory_disk
      echo "경고: 메모리 디스크를 만들지 못해 디스크를 씁니다." >&2
    fi
  fi
  [ -n "$TEST_TMP_DIR" ] || echo "==> [+${SECONDS}s] 시험 임시 폴더: 보통 디스크"
}

load_provider_clis() {
  python3 - "$REPO_ROOT" <<'PY'
import pathlib
import re
import sys

root = pathlib.Path(sys.argv[1])
mod_path = root / "server-rs/crates/af-desk-server/src/providers/mod.rs"
policy_path = root / "server-rs/crates/af-policy/src/providers.rs"
providers_dir = mod_path.parent

if not mod_path.is_file():
    sys.exit(f"missing provider registry: {mod_path}")
if not policy_path.is_file():
    sys.exit(f"missing provider policy registry: {policy_path}")

NAME_RE = re.compile(r"^[A-Za-z0-9._-]+$")

def skip_rust_token(src: str, i: int):
    n = len(src)
    ch = src[i]
    if ch == '"':
        j = i + 1
        while j < n:
            if src[j] == "\\":
                j += 2
                continue
            if src[j] == '"':
                return j + 1
            j += 1
        return n
    if ch in ("r", "b") and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")):
        k = i + 1
        if ch == "b" and k < n and src[k] == "r":
            k += 1
        if ch == "b" and k < n and src[k] == '"':
            j = k + 1
            while j < n:
                if src[j] == "\\":
                    j += 2
                    continue
                if src[j] == '"':
                    return j + 1
                j += 1
            return n
        if (ch == "r" or (ch == "b" and k > i + 1)) and k < n and src[k] in '#"':
            hashes = 0
            while k < n and src[k] == "#":
                hashes += 1
                k += 1
            if k < n and src[k] == '"':
                end_tok = '"' + ("#" * hashes)
                end_idx = src.find(end_tok, k + 1)
                return n if end_idx == -1 else end_idx + len(end_tok)
    if ch == "'":
        if i + 2 < n and src[i + 1] == "\\":
            if src[i + 2] == "x" and i + 5 < n and src[i + 5] == "'":
                return i + 6
            if src[i + 2] == "u":
                end_u = src.find("'", i + 3)
                if end_u != -1 and end_u - i <= 12:
                    return end_u + 1
            if i + 3 < n and src[i + 3] == "'":
                return i + 4
        elif i + 2 < n and src[i + 2] == "'":
            return i + 3
    return None

def strip_comments(src: str) -> str:
    out = []
    i = 0
    n = len(src)
    while i < n:
        end_lit = skip_rust_token(src, i)
        if end_lit is not None:
            out.append(src[i:end_lit])
            i = end_lit
            continue
        ch = src[i]
        if ch == "/" and i + 1 < n and src[i + 1] == "/":
            nl = src.find("\n", i + 2)
            if nl == -1:
                break
            out.append("\n")
            i = nl + 1
        elif ch == "/" and i + 1 < n and src[i + 1] == "*":
            depth = 1
            j = i + 2
            while j < n and depth > 0:
                if src[j] == "/" and j + 1 < n and src[j + 1] == "*":
                    depth += 1
                    j += 2
                elif src[j] == "*" and j + 1 < n and src[j + 1] == "/":
                    depth -= 1
                    j += 2
                else:
                    if src[j] == "\n":
                        out.append("\n")
                    j += 1
            i = j
        else:
            out.append(ch)
            i += 1
    return "".join(out)

def brace_block_end(src: str, open_idx: int) -> int:
    depth = 0
    i = open_idx
    n = len(src)
    while i < n:
        end_lit = skip_rust_token(src, i)
        if end_lit is not None:
            i = end_lit
            continue
        ch = src[i]
        if ch == "{":
            depth += 1
        elif ch == "}":
            depth -= 1
            if depth == 0:
                return i
        i += 1
    sys.exit("unterminated brace block in provider registry")

def brace_block(src: str, open_idx: int) -> str:
    return src[open_idx + 1 : brace_block_end(src, open_idx)]

def strip_cfg_test_mods(src: str) -> str:
    out = []
    pos = 0
    pattern = re.compile(r"#\[cfg\(\s*test\s*\)\]\s*(?:pub(?:\([^)]*\))?\s+)?mod\s+[A-Za-z_][A-Za-z0-9_]*\s*\{")
    while True:
        m = pattern.search(src, pos)
        if not m:
            out.append(src[pos:])
            break
        out.append(src[pos : m.start()])
        open_idx = m.end() - 1
        end_idx = brace_block_end(src, open_idx)
        pos = end_idx + 1
    return "".join(out)

def extract_binary_names(src: str) -> list:
    return re.findall(r'\bbinary_name\s*:\s*"([^"]+)"', src)

def strip_attrs(src: str) -> str:
    return re.sub(r"#\[[^\]]*\]", "", src)

mod_src = strip_comments(mod_path.read_text(encoding="utf-8"))
policy_src = strip_comments(policy_path.read_text(encoding="utf-8"))

imports = {}
for m in re.finditer(
    r"(?:pub(?:\([^)]*\))?\s+)?use\s+self::([A-Za-z0-9_]+)::(\{[^}]+\}|[A-Za-z0-9_]+(?:\s+as\s+[A-Za-z0-9_]+)?)\s*;",
    mod_src,
):
    mod_name, body = m.group(1), m.group(2).strip()
    if body.startswith("{") and body.endswith("}"):
        items = [part.strip() for part in body[1:-1].split(",") if part.strip()]
    else:
        items = [body]
    for item in items:
        if item in ("self", "*"):
            continue
        if " as " in item:
            alias = item.split(" as ", 1)[1].strip()
        else:
            alias = item
        if alias:
            imports[alias] = mod_name

sup_match = re.search(r"\bsupported_providers!\s*\{", mod_src)
if not sup_match:
    sys.exit(f"missing supported_providers! in {mod_path}")
sup_block = strip_attrs(brace_block(mod_src, sup_match.end() - 1))
supported = re.findall(r"([A-Za-z_][A-Za-z0-9_]*)\s*=>\s*([A-Za-z_][A-Za-z0-9_]*)", sup_block)
if not supported:
    sys.exit(f"empty supported_providers! in {mod_path}")

pol_match = re.search(r"\bprovider_registry!\s*\{", policy_src)
if not pol_match:
    sys.exit(f"missing provider_registry! in {policy_path}")
pol_block = strip_attrs(brace_block(policy_src, pol_match.end() - 1))
policy_ids = {}
for m in re.finditer(r"([A-Za-z_][A-Za-z0-9_]*)\s*=>\s*ProviderRegistration\s*\{", pol_block):
    variant = m.group(1)
    body = brace_block(pol_block, m.end() - 1)
    id_match = re.search(r'\bid\s*:\s*"([^"]+)"', body)
    if not id_match:
        sys.exit(f"missing id for provider {variant} in {policy_path}")
    policy_ids[variant] = id_match.group(1)

file_cache = {mod_path: mod_src}
seen_ids = set()
rows = []
for variant, adapter in supported:
    pid = policy_ids.get(variant)
    if not pid:
        sys.exit(f"missing ProviderRegistration for {variant} in {policy_path}")
    if not NAME_RE.match(pid):
        sys.exit(f"invalid provider id '{pid}' for {variant}")
    if pid in seen_ids:
        sys.exit(f"duplicate provider id '{pid}'")
    seen_ids.add(pid)
    mod_name = imports.get(adapter)
    adapter_file = (providers_dir / f"{mod_name}.rs") if mod_name else mod_path
    if not adapter_file.is_file():
        sys.exit(f"missing adapter file for {adapter}: {adapter_file}")
    if adapter_file not in file_cache:
        file_cache[adapter_file] = strip_comments(adapter_file.read_text(encoding="utf-8"))
    adapter_src = file_cache[adapter_file]
    impl_match = re.search(
        rf"\bimpl\s+(?:[A-Za-z0-9_:]+::)?ProviderAdapter\s+for\s+{re.escape(adapter)}\b[^{{]*\{{",
        adapter_src,
    )
    if not impl_match:
        sys.exit(f"missing impl ProviderAdapter for {adapter} in {adapter_file}")
    impl_body = brace_block(adapter_src, impl_match.end() - 1)
    desc_match = re.search(
        r"\bconst\s+DESCRIPTOR\s*:\s*ProviderDescriptor\s*=\s*ProviderDescriptor\s*\{",
        impl_body,
    )
    if not desc_match:
        sys.exit(f"missing ProviderDescriptor for {adapter} in {adapter_file}")
    desc_body = brace_block(impl_body, desc_match.end() - 1)
    bin_names = extract_binary_names(desc_body)
    if not bin_names:
        sys.exit(f"missing binary_name for {adapter} in {adapter_file}")
    for candidate in extract_binary_names(impl_body):
        if candidate not in bin_names:
            bin_names.append(candidate)
    non_test_src = strip_cfg_test_mods(adapter_src)
    for candidate in extract_binary_names(non_test_src):
        if candidate not in bin_names:
            bin_names.append(candidate)
    for binary_name in bin_names:
        if not NAME_RE.match(binary_name):
            sys.exit(f"invalid binary_name '{binary_name}' for {adapter}")
        rows.append((binary_name, pid, pid.upper()))

if not rows:
    sys.exit("no registered provider CLIs found")
for binary_name, pid, upper_id in rows:
    print(f"{binary_name}\t{pid}\t{upper_id}")
PY
}

prepend_path_dir() {
  local dir="$1"
  case ":$PATH:" in
    ":$dir:"*) ;;
    *) export PATH="$dir:$PATH" ;;
  esac
}

write_provider_shim() {
  local binary_name="$1" shim="$PROVIDER_BLOCK_BIN/$1" escaped_hit_dir
  escaped_hit_dir="${PROVIDER_HIT_DIR//\'/\'\\\'\'}"
  cat > "$shim" <<SHIM
#!/bin/sh
bin='$binary_name'
hit_dir='$escaped_hit_dir'
test_name="\${NEXTEST_TEST_NAME:-}"
if [ -z "\$test_name" ]; then
  pid="\$PPID"
  hop=0
  while [ "\$hop" -lt 6 ] && [ -n "\$pid" ] && [ "\$pid" -gt 1 ]; do
    cmd_line="\$(ps -o args= -p "\$pid" 2>/dev/null || true)"
    case "\$cmd_line" in
      *" --exact "*)
        test_name="\${cmd_line#* --exact }"
        test_name="\${test_name%% *}"
        break
        ;;
    esac
    next_pid="\$(ps -o ppid= -p "\$pid" 2>/dev/null | tr -d ' ' || true)"
    if [ -z "\$next_pid" ] || [ "\$next_pid" = "\$pid" ]; then
      break
    fi
    pid="\$next_pid"
    hop=\$((hop + 1))
  done
fi
if [ -z "\$test_name" ]; then
  test_name="\${NEXTEST_BINARY_ID:-}"
fi
if [ -z "\$test_name" ]; then
  test_name="\${AF_TEST_CONTEXT:-unknown}"
fi
if [ -d "\$hit_dir" ]; then
  if hit_file="\$(mktemp "\$hit_dir/hit.XXXXXX" 2>/dev/null)"; then
    printf 'binary=%s\ttest=%s\tpid=%s\tppid=%s\n' "\$bin" "\$test_name" "\$\$" "\$PPID" > "\$hit_file"
  else
    printf 'binary=%s\ttest=%s\tpid=%s\tppid=%s\n' "\$bin" "\$test_name" "\$\$" "\$PPID" >> "\$hit_dir/hits.log" 2>/dev/null || true
  fi
fi
printf 'FAIL: blocked real provider CLI %s during server test (%s)\n' "\$bin" "\$test_name" >&2
exit 126
SHIM
  chmod 0755 "$shim"
}

clear_inherited_bypass_env() {
  local key keys
  unset AFDESK_TEST_PROVIDER_BIN AFDESK_ISOLATED_BIN_DIR
  UNSET_BYPASS_ENV_ARGS=(-u AFDESK_TEST_PROVIDER_BIN -u AFDESK_ISOLATED_BIN_DIR)
  keys="$(python3 -c 'import os; [print(k) for k in sorted(os.environ) if k.startswith("AFDESK_TEST_DISCOVERY_BIN_")]')" \
    || die "상속된 AFDESK_TEST_DISCOVERY_BIN_* 목록을 읽지 못했습니다."
  while IFS= read -r key; do
    [ -n "$key" ] || continue
    if [[ "$key" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]]; then
      unset "$key"
    fi
    UNSET_BYPASS_ENV_ARGS+=(-u "$key")
  done <<< "$keys"
}

setup_provider_block() {
  local rows binary_name pid upper_id seen_bins=" "
  rows="$(load_provider_clis)" || die "프로바이더 등록부에서 차단할 CLI 목록을 읽지 못했습니다."
  [ -n "$rows" ] || die "프로바이더 등록부에서 찾은 CLI가 0개입니다."
  clear_inherited_bypass_env
  PROVIDER_BLOCK_BIN="$WORK_DIR/provider-block-bin"
  PROVIDER_HIT_DIR="$WORK_DIR/provider-cli-hits"
  rm -rf "$PROVIDER_BLOCK_BIN" "$PROVIDER_HIT_DIR"
  mkdir -m 700 "$PROVIDER_BLOCK_BIN" "$PROVIDER_HIT_DIR"
  BLOCKED_PROVIDER_BINS=()
  while IFS=$'\t' read -r binary_name pid upper_id; do
    [ -n "$binary_name" ] && [ -n "$pid" ] && [ -n "$upper_id" ] \
      || die "프로바이더 CLI 목록 형식이 잘못됐습니다."
    case "$seen_bins" in
      *" $binary_name "*) ;;
      *)
        seen_bins="$seen_bins$binary_name "
        BLOCKED_PROVIDER_BINS+=("$binary_name")
        write_provider_shim "$binary_name"
        ;;
    esac
  done <<< "$rows"
  [ "${#BLOCKED_PROVIDER_BINS[@]}" -gt 0 ] || die "차단할 프로바이더 CLI가 0개입니다."
  prepend_path_dir "$PROVIDER_BLOCK_BIN"
  export AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1
  echo "==> [+${SECONDS}s] 프로바이더 CLI 차단: ${#BLOCKED_PROVIDER_BINS[@]}개 (${BLOCKED_PROVIDER_BINS[*]})"
}

run_with_sanitized_env() {
  env ${UNSET_BYPASS_ENV_ARGS[@]+"${UNSET_BYPASS_ENV_ARGS[@]}"} AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1 "$@"
}

check_provider_block_hits() {
  local hit_file count=0
  local -a lines=()
  [ -n "$PROVIDER_HIT_DIR" ] && [ -d "$PROVIDER_HIT_DIR" ] || return 0
  for hit_file in "$PROVIDER_HIT_DIR"/*; do
    [ -f "$hit_file" ] || continue
    while IFS= read -r line; do
      [ -n "$line" ] || continue
      lines+=("$line")
      count=$((count + 1))
    done < "$hit_file"
  done
  if [ "$count" -gt 0 ]; then
    echo "FAIL: 차단된 실제 프로바이더 CLI 호출이 감지되었습니다 (${count}건):" >&2
    printf '  %s\n' "${lines[@]}" >&2
    return 1
  fi
  return 0
}

use_direct_git() {
  local real linked direct
  [ "$(command -v git)" = "$GIT_SHIM" ] && [ -x "$XCRUN_BIN" ] || return 0
  real="$("$XCRUN_BIN" -f git 2>/dev/null)" || return 0
  [ "$real" != "$GIT_SHIM" ] && [ -x "$real" ] || return 0
  mkdir -m 700 "$WORK_DIR/git-bin"
  ln -s "$real" "$WORK_DIR/git-bin/git"
  if linked="$("$WORK_DIR/git-bin/git" --exec-path 2>/dev/null)" \
    && direct="$("$real" --exec-path 2>/dev/null)" \
    && [ "$linked" = "$direct" ]; then
    export PATH="$WORK_DIR/git-bin:$PATH"
  else
    rm -rf "$WORK_DIR/git-bin"
  fi
}

SERVER_BIN_META_SCHEMA=1
GIVEN_SERVER_BIN=""
PROVIDER_BLOCK_BIN=""
PROVIDER_HIT_DIR=""
BLOCKED_PROVIDER_BINS=()
UNSET_BYPASS_ENV_ARGS=()
MEMORY_DISK=""
MEMORY_POINT=""
MEMORY_ROOT=""
RUN_NEXTEST_DIR=""
RUN_NEXTEST_CONFIG=""
WORK_DIR="$(mktemp -d "${TMPDIR_BASE%/}/af-server-tests.XXXXXX")"
WORK_DIR="$(CDPATH= cd -P -- "$WORK_DIR" && pwd -P)"
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM
trap 'exit 129' HUP
trap 'trap "" PIPE; exit 141' PIPE

LINE_PKGS=()
LINE_CARGO_FLAGS=()
LINE_FILTERS=()
SERVER_PKGS=()
SERVER_TARGETS=()
SERVER_EXPR=""
MERGED_NAMES=" "
SUITE_PKGS=" "
OTHER_SUITES=""
OTHER_PKGS=()
OTHER_EXPR=""
NESTED_EXPR=""
FEATURE_PKGS=()
FEATURE_FLAGS=()
FEATURE_FILTERS=()
FEATURE_NAMES=()

checked_name() {
  [[ "$1" =~ $NAME_PATTERN ]] || die "SSOT 플래그 값이 잘못됐습니다: '$1'"
}

join_or() {
  local joined="" item
  for item in "$@"; do
    joined="${joined:+$joined | }$item"
  done
  printf '%s' "$joined"
}

add_server_target() {
  case " ${SERVER_TARGETS[*]} " in
    *" --test $1 "*) ;;
    *) SERVER_TARGETS+=(--test "$1") ;;
  esac
}

load_suite() {
  local pkg="$1" crate="server-rs/crates/$1" names guarded name file
  local merged="server-rs/crates/$1/tests/suite/$MERGED_BIN.rs"
  local -a sources=()
  [ -f "$merged" ] || die "합친 시험 목록이 없습니다: $merged"
  names="$(awk '
    function bad() { print "FAIL: " FILENAME ":" NR ": " $0 > "/dev/stderr"; failed = 1; exit 1 }
    /^$/ { if (path != "") bad(); next }
    /^#\[path = "\.\.\/[A-Za-z0-9_\/]+\.rs"\]$/ {
      if (path != "") bad()
      path = $0
      sub(/^#\[path = "\.\.\//, "", path)
      sub(/\.rs"\]$/, "", path)
      next
    }
    /^mod [A-Za-z0-9_]+;$/ {
      name = $2
      sub(/;$/, "", name)
      if (path == "") bad()
      if (path !~ /\//) {
        if (path != name) bad()
        print name
      }
      path = ""
      next
    }
    { bad() }
    END { if (failed || path != "") exit 1 }
  ' "$merged")" || die "$merged 의 줄 형식이 다릅니다. '#[path = \"../<이름>.rs\"]' 다음 줄에 'mod <이름>;' 을 씁니다."

  for name in $names; do
    file="$crate/tests/$name.rs"
    [ -f "$file" ] || die "$merged 가 없는 시험 파일을 가리킵니다: $file"
    sources+=("$file")
    MERGED_NAMES="$MERGED_NAMES$pkg/$name "
  done

  guarded="$(grep -lF -- '"--exact"' ${sources[@]+"${sources[@]}"} "$crate"/tests/*/*.rs || true)"
  [ -z "$guarded" ] || die "자기 실행 파일을 --exact 로 다시 부르는 파일은 합치면 0건이 통과로 보입니다. $merged 에서 빼세요: $guarded"
  SUITE_PKGS="$SUITE_PKGS$pkg "
}

load_package_suite() {
  [ -f "server-rs/crates/$1/tests/suite/$MERGED_BIN.rs" ] || return 0
  case "$SUITE_PKGS" in *" $1 "*) return 0 ;; esac
  load_suite "$1"
  OTHER_SUITES=1
}

load_merged() {
  local gated name file
  load_suite "$SERVER_PKG"

  gated=" $(awk '
    function flush() { if (in_test && gated) print name; name = ""; gated = 0 }
    /^\[/ { flush(); in_test = ($0 == "[[test]]") }
    in_test && /^name[ \t]*=/ { split($0, part, "\""); name = part[2] }
    in_test && /^required-features[ \t]*=/ { gated = 1 }
    END { flush() }
  ' "$SERVER_CRATE/Cargo.toml" | tr '\n' ' ')"

  SERVER_TARGETS=(--lib --bins --test "$MERGED_BIN")
  for file in "$SERVER_CRATE"/tests/*.rs; do
    [ -f "$file" ] || continue
    name="${file##*/}"
    name="${name%.rs}"
    case "$MERGED_NAMES$gated" in
      *" $SERVER_PKG/$name "* | *" $name "*) ;;
      *) add_server_target "$name" ;;
    esac
  done
}

add_line() {
  local pkg="$1" spec="$2"
  local -a flags=() cargo_flags=() kinds=() filters=() tests=() merged=() separate=() extra=()
  local i=0 flag after_dashes=0 has_feature=0 expr selected pattern
  checked_name "$pkg"
  [ "$pkg" = "$SERVER_PKG" ] || load_package_suite "$pkg"
  case "$spec" in
    flags:*) spec="${spec#flags:}" ;;
    *) die "SSOT 줄의 형식을 모릅니다: $pkg $spec" ;;
  esac
  [ -z "$spec" ] || IFS='+' read -r -a flags <<< "$spec"

  while [ "$i" -lt "${#flags[@]}" ]; do
    flag="${flags[$i]}"
    if [ "$after_dashes" -eq 1 ]; then
      case "$flag" in -*) die "모르는 플래그: $flag ($pkg)" ;; esac
      checked_name "$flag"
      filters+=("$flag")
      tests+=("test(~$flag)")
    else
      case "$flag" in
        --lib) kinds+=("kind(lib)"); cargo_flags+=("$flag") ;;
        --bins) kinds+=("kind(bin)"); cargo_flags+=("$flag") ;;
        --test | --bin)
          i=$((i + 1))
          checked_name "${flags[$i]:-}"
          cargo_flags+=("$flag" "${flags[$i]}")
          if [ "$flag" = "--test" ] && [[ "$MERGED_NAMES" == *" $pkg/${flags[$i]} "* ]]; then
            merged+=("${flags[$i]}")
          else
            kinds+=("(kind(${flag#--}) & binary(=${flags[$i]}))")
            if [ "$pkg" = "$SERVER_PKG" ] && [ "$flag" = "--test" ]; then
              separate+=("${flags[$i]}")
            fi
          fi
          ;;
        --features)
          i=$((i + 1))
          checked_name "${flags[$i]:-}"
          if [ "$pkg" = "$SERVER_PKG" ] && [ "${flags[$i]}" = "$SERVER_FEATURE" ]; then
            has_feature=1
          else
            extra+=("${flags[$i]}")
          fi
          cargo_flags+=("$flag" "${flags[$i]}")
          ;;
        --) after_dashes=1 ;;
        *) die "모르는 플래그: $flag ($pkg)" ;;
      esac
    fi
    i=$((i + 1))
  done

  [ "$pkg" != "$SERVER_PKG" ] || [ "$((${#kinds[@]} + ${#merged[@]}))" -gt 0 ] \
    || die "$SERVER_PKG 줄에 --lib, --bins, --bin, --test 가 없습니다."
  [ "$pkg" != "$SERVER_PKG" ] || [ "$has_feature" -eq 1 ] \
    || die "$SERVER_PKG 줄에 --features $SERVER_FEATURE 가 없습니다."

  if [ "${#extra[@]}" -gt 0 ]; then
    FEATURE_PKGS+=("$pkg")
    FEATURE_FLAGS+=("${cargo_flags[*]}")
    FEATURE_FILTERS+=("${filters[*]-}")
    FEATURE_NAMES+=("$(IFS=,; echo "${extra[*]}")")
    return 0
  fi
  for selected in ${separate[@]+"${separate[@]}"}; do
    add_server_target "$selected"
  done

  expr="package(=$pkg)"
  if [ "${#merged[@]}" -eq 0 ]; then
    [ "${#kinds[@]}" -eq 0 ] || expr="$expr & ($(join_or "${kinds[@]}"))"
    [ "${#tests[@]}" -eq 0 ] || expr="$expr & ($(join_or "${tests[@]}"))"
  else
    pattern="^($(IFS='|'; echo "${merged[*]}"))::"
    [ "${#filters[@]}" -eq 0 ] || pattern="$pattern.*($(IFS='|'; echo "${filters[*]}"))"
    selected=""
    [ "${#kinds[@]}" -eq 0 ] || selected="$(join_or "${kinds[@]}")"
    [ -z "$selected" ] || [ "${#tests[@]}" -eq 0 ] || selected="(($selected) & ($(join_or "${tests[@]}")))"
    selected="${selected:+$selected | }(kind(test) & binary(=$MERGED_BIN) & test(/$pattern/))"
    expr="$expr & ($selected)"
  fi

  LINE_PKGS+=("$pkg")
  LINE_CARGO_FLAGS+=("${cargo_flags[*]-}")
  LINE_FILTERS+=("${filters[*]-}")

  if [ "$pkg" = "$SERVER_PKG" ]; then
    SERVER_PKGS=(-p "$pkg")
    SERVER_EXPR="${SERVER_EXPR:+$SERVER_EXPR | }($expr)"
  else
    case " ${OTHER_PKGS[*]-} " in
      *" $pkg "*) ;;
      *) OTHER_PKGS+=(-p "$pkg") ;;
    esac
    OTHER_EXPR="${OTHER_EXPR:+$OTHER_EXPR | }($expr)"
  fi
}

load_ssot() {
  local ssot kind manifest pkg spec
  ssot="$(bash tools/check-adr-ci.sh --print-ssot)" || die "--print-ssot 가 실패했습니다."
  while IFS='|' read -r kind manifest pkg spec; do
    [ "$kind" = "TEST" ] && [ "$manifest" = "$MANIFEST" ] || continue
    add_line "$pkg" "$spec"
  done <<< "$ssot"
  [ -n "$SERVER_EXPR" ] || die "SSOT에 $SERVER_PKG 시험 줄이 0건입니다."
  [ -n "$OTHER_EXPR" ] || die "SSOT에 나머지 패키지 시험 줄이 0건입니다."
}

load_nested() {
  local binary names=""
  for binary in "${NESTED_CARGO_BINARIES[@]}"; do
    [ -f "server-rs/crates/$NESTED_CARGO_PKG/tests/$binary.rs" ] \
      || die "cargo 를 부르는 시험 파일이 없습니다: $NESTED_CARGO_PKG $binary"
    names="${names:+$names | }binary(=$binary)"
  done
  NESTED_EXPR="package(=$NESTED_CARGO_PKG) & kind(test) & ($names)"
}

select_other_targets() {
  local metadata="$WORK_DIR/cargo.json" names name
  [ -s "$metadata" ] \
    || cargo metadata --format-version 1 --locked --manifest-path "$MANIFEST" > "$metadata" \
    || return 1
  names="$(jq -r --arg packages " ${OTHER_PKGS[*]} " --arg merged "$MERGED_NAMES" '
    [.packages[] | .name as $pkg | select($packages | contains(" \($pkg) ")) | .targets[]
      | select(.kind == ["test"] and ((.["required-features"] // []) | length) == 0)
      | .name as $name | select($merged | contains(" \($pkg)/\($name) ") | not) | $name] | unique[]
  ' "$metadata")" || return 1
  [ -n "$names" ] || return 1
  SELECT+=(--lib --bins)
  for name in $names; do
    SELECT+=(--test "$name")
  done
}

group_select() {
  case "$1" in
    server) SELECT=("${SERVER_PKGS[@]}" --features "$SERVER_PKG/$SERVER_FEATURE" "${SERVER_TARGETS[@]}") ;;
    *)
      SELECT=("${OTHER_PKGS[@]}")
      [ -z "$OTHER_SUITES" ] || select_other_targets || return 1
      ;;
  esac
}

group_expr() {
  case "$1" in
    server) printf '%s' "$SERVER_EXPR" ;;
    other) printf '%s' "($OTHER_EXPR) & not ($NESTED_EXPR)" ;;
    nested) printf '%s' "($OTHER_EXPR) & ($NESTED_EXPR)" ;;
  esac
}

nextest_group() {
  local group="$1" action="$2"
  shift 2
  group_select "$group" || return 1
  run_with_sanitized_env cargo nextest "$action" --locked --manifest-path "$MANIFEST" "${SELECT[@]}" -E "$(group_expr "$group")" "$@"
}

nextest_names() {
  local group="$1" raw="$WORK_DIR/$1.list"
  nextest_group "$group" list --message-format oneline --color never > "$raw" \
    || die "cargo nextest list 가 실패했습니다 ($group)."
  [ -s "$raw" ] || die "nextest 가 고른 시험이 0건입니다 ($group)."
  awk -v suites="$SUITE_PKGS" -v suite="$MERGED_BIN" '{
    id = $1
    name = substr($0, length(id) + 2)
    at = index(id, "::")
    pkg = at ? substr(id, 1, at - 1) : id
    target = at ? substr(id, at + 2) : "lib"
    if (target == suite && index(suites, " " pkg " ")) {
      at = index(name, "::")
      if (!at) { print "FAIL: 파일 이름이 없는 합친 시험: " name > "/dev/stderr"; exit 1 }
      target = substr(name, 1, at - 1)
      name = substr(name, at + 2)
    }
    print pkg, target, name
  }' "$raw"
}

cargo_names() {
  local pkg="$1" raw="$WORK_DIR/cargo.out" map="$WORK_DIR/cargo.map"
  local -a flags=() filters=()
  [ -z "$2" ] || read -r -a flags <<< "$2"
  [ -z "$3" ] || read -r -a filters <<< "$3"

  if ! CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false run_with_sanitized_env cargo test --locked \
    --manifest-path "$MANIFEST" -p "$pkg" ${flags[@]+"${flags[@]}"} \
    --message-format=json-render-diagnostics -- --list ${filters[@]+"${filters[@]}"} > "$raw" 2>&1; then
    grep -v '^{' "$raw" >&2 || true
    die "cargo test --list 가 실패했습니다 ($pkg)."
  fi

  { grep '^{' "$raw" || true; } | jq -r '
    select(.reason == "compiler-artifact" and .executable != null)
    | .target.kind[0] as $kind
    | [
        (.executable | split("/") | last),
        (if $kind == "test" then .target.name
         elif $kind == "bin" or $kind == "example" or $kind == "bench" then $kind + "/" + .target.name
         else "lib" end)
      ]
    | @tsv' > "$map" || die "cargo 의 JSON 출력을 읽지 못했습니다 ($pkg)."
  [ -s "$map" ] || die "cargo 가 만든 시험 실행 파일이 0개입니다 ($pkg)."

  awk -F '\t' -v pkg="$pkg" -v suites="$SUITE_PKGS" -v suite="$MERGED_BIN" '
    NR == FNR { label[$1] = $2; next }
    /^ +Running .*\)$/ {
      file = $0
      sub(/\)$/, "", file)
      sub(/.*\(/, "", file)
      sub(/.*\//, "", file)
      if (!(file in label)) { print "FAIL: 모르는 실행 파일: " file > "/dev/stderr"; exit 1 }
      current = label[file]
      next
    }
    /^ +Doc-tests / { current = "doctest"; next }
    /: test$/ {
      if (current == "") { print "FAIL: 실행 파일을 알 수 없는 시험: " $0 > "/dev/stderr"; exit 1 }
      sub(/: test$/, "")
      target = current
      name = $0
      if (target == suite && index(suites, " " pkg " ")) {
        at = index(name, "::")
        if (!at) { print "FAIL: 파일 이름이 없는 합친 시험: " name > "/dev/stderr"; exit 1 }
        target = substr(name, 1, at - 1)
        name = substr(name, at + 2)
      }
      print pkg, target, name
    }
  ' "$map" "$raw" || die "cargo 시험 목록을 읽지 못했습니다 ($pkg)."
}

use_sccache() {
  if [ "${AF_SCCACHE_OFF:-0}" = 1 ] || [ "${AFDESK_B_OFF:-0}" = 1 ] || [ "${AF_B_OFF:-0}" = 1 ]; then
    [ -n "${RUSTC_WRAPPER+x}" ] || export RUSTC_WRAPPER=""
    return 0
  fi
  [ -z "${RUSTC_WRAPPER+x}" ] || return 0
  [ -z "${CARGO_BUILD_RUSTC_WRAPPER+x}" ] || return 0
  command -v sccache >/dev/null 2>&1 || return 0
  export RUSTC_WRAPPER="sccache"
  unset CARGO_INCREMENTAL
  unset CARGO_BUILD_INCREMENTAL
  export CARGO_PROFILE_DEV_INCREMENTAL="${CARGO_PROFILE_DEV_INCREMENTAL:-false}"
  export CARGO_PROFILE_TEST_INCREMENTAL="${CARGO_PROFILE_TEST_INCREMENTAL:-false}"
  export CARGO_PROFILE_DEV_CODEGEN_UNITS="${CARGO_PROFILE_DEV_CODEGEN_UNITS:-256}"
  export CARGO_PROFILE_TEST_CODEGEN_UNITS="${CARGO_PROFILE_TEST_CODEGEN_UNITS:-256}"
  export SCCACHE_IGNORE_SERVER_IO_ERROR="${SCCACHE_IGNORE_SERVER_IO_ERROR:-1}"
  SCCACHE_MANAGED=1
}

list_feature_line() {
  local index="$1" raw="$WORK_DIR/feature.list"
  local -x CARGO_TARGET_DIR="$NESTED_TARGET_DIR"
  local -x CARGO_BUILD_BUILD_DIR="$TARGET_DIR"
  cargo_names "${FEATURE_PKGS[$index]}" "${FEATURE_FLAGS[$index]}" "${FEATURE_FILTERS[$index]}" > "$raw"
  [ -s "$raw" ] \
    || die "기능 줄이 고른 시험이 0건입니다: -p ${FEATURE_PKGS[$index]} ${FEATURE_FLAGS[$index]}"
  sed "s/\$/ [features: ${FEATURE_NAMES[$index]}]/" "$raw" >> "$WORK_DIR/feature.names"
}

collect_features() {
  local index=0
  : > "$WORK_DIR/feature.names"
  while [ "$index" -lt "${#FEATURE_PKGS[@]}" ]; do
    list_feature_line "$index"
    index=$((index + 1))
  done
}

collect_nextest() {
  local group
  : > "$WORK_DIR/nextest.raw"
  for group in server other nested; do
    nextest_names "$group" >> "$WORK_DIR/nextest.raw"
  done
  LC_ALL=C sort -u "$WORK_DIR/nextest.raw" > "$WORK_DIR/nextest.names"
}

verify_sets() {
  local index=0 server_count=0 other_count=0 only_cargo only_nextest stale twice extra_count
  setup_provider_block
  collect_nextest
  twice="$(LC_ALL=C sort "$WORK_DIR/nextest.raw" | uniq -d)"
  if [ -n "$twice" ]; then
    printf '%s\n' "$twice" >&2
    die "두 묶음 이상이 고른 시험이 있습니다."
  fi
  : > "$WORK_DIR/cargo.raw"
  while [ "$index" -lt "${#LINE_PKGS[@]}" ]; do
    cargo_names "${LINE_PKGS[$index]}" "${LINE_CARGO_FLAGS[$index]}" "${LINE_FILTERS[$index]}" \
      >> "$WORK_DIR/cargo.raw"
    index=$((index + 1))
  done
  LC_ALL=C sort -u "$WORK_DIR/cargo.raw" > "$WORK_DIR/cargo.names"
  server_count="$(awk -v p="$SERVER_PKG" '$1 == p' "$WORK_DIR/cargo.names" | wc -l | tr -d ' ')"
  other_count="$(awk -v p="$SERVER_PKG" '$1 != p' "$WORK_DIR/cargo.names" | wc -l | tr -d ' ')"
  [ "$server_count" -gt 0 ] && [ "$other_count" -gt 0 ] \
    || die "cargo test 가 고른 시험이 0건인 묶음이 있습니다 (server=$server_count, other=$other_count)."

  only_cargo="$(LC_ALL=C comm -23 "$WORK_DIR/cargo.names" "$WORK_DIR/nextest.names")"
  printf '%s\n' ${NEXTEST_EXTRA_TESTS[@]+"${NEXTEST_EXTRA_TESTS[@]}"} | sed '/^$/d' | LC_ALL=C sort -u > "$WORK_DIR/extra.names"
  LC_ALL=C comm -13 "$WORK_DIR/cargo.names" "$WORK_DIR/nextest.names" > "$WORK_DIR/only_nextest.names"
  only_nextest="$(LC_ALL=C comm -23 "$WORK_DIR/only_nextest.names" "$WORK_DIR/extra.names")"
  stale="$(LC_ALL=C comm -13 "$WORK_DIR/only_nextest.names" "$WORK_DIR/extra.names")"
  if [ -n "$only_cargo$only_nextest$stale" ]; then
    echo "--- cargo test 에만 있음 ---" >&2
    [ -z "$only_cargo" ] || printf '%s\n' "$only_cargo" >&2
    echo "--- nextest 에만 있음 ---" >&2
    [ -z "$only_nextest" ] || printf '%s\n' "$only_nextest" >&2
    echo "--- NEXTEST_EXTRA_TESTS 에 있지만 nextest 에만 있지 않음 ---" >&2
    [ -z "$stale" ] || printf '%s\n' "$stale" >&2
    die "cargo test 와 nextest 가 고른 시험 집합이 다릅니다."
  fi
  extra_count="$(wc -l < "$WORK_DIR/extra.names" | tr -d ' ')"
  collect_features
  check_provider_block_hits || die "verify 중 차단된 실제 프로바이더 CLI 호출이 감지되었습니다."
  sed 's/^/추가 시험 (nextest 만): /' "$WORK_DIR/extra.names"
  sed 's/^/기능 시험 (cargo test 로 따로): /' "$WORK_DIR/feature.names"
  echo "OK: 고른 시험 집합이 같습니다 (cargo $((server_count + other_count))건, 추가 ${extra_count}건)."
}

build_bin() {
  local pkg="$1" name="$2" built
  shift 2
  built="$(cargo build --locked --manifest-path "$MANIFEST" -p "$pkg" --bin "$name" \
    --message-format=json-render-diagnostics "$@" \
    | jq -r --arg name "$name" '
        select(.reason == "compiler-artifact" and .target.name == $name
          and .target.kind == ["bin"] and .executable != null)
        | .executable')" || return 1
  [ -n "$built" ] || return 1
  cp "$built" "$WORK_DIR/$name" || return 1
}

provide_test_bins() {
  local entry pkg name variable
  for entry in "${TEST_BINS[@]}"; do
    read -r pkg name variable <<< "$entry"
    [ -z "${!variable:-}" ] || continue
    build_bin "$pkg" "$name" || die "시험이 쓰는 실행 파일을 준비하지 못했습니다: $pkg $name"
  done
}

export_test_bins() {
  local entry pkg name variable
  for entry in "${TEST_BINS[@]}"; do
    read -r pkg name variable <<< "$entry"
    [ -n "${!variable:-}" ] || export "$variable=$WORK_DIR/$name"
  done
}

sha256_file() {
  if command -v shasum >/dev/null 2>&1; then
    shasum -a 256 "$1" | awk '{print $1}'
  else
    sha256sum "$1" | awk '{print $1}'
  fi
}

canonical_path_if_exists() {
  local raw="$1" target dir base hops=0
  [ -e "$raw" ] || return 1
  while [ -L "$raw" ]; do
    hops=$((hops + 1))
    [ "$hops" -le 40 ] || return 1
    target="$(readlink "$raw")" || return 1
    case "$target" in
      /*) raw="$target" ;;
      *) raw="$(dirname -- "$raw")/$target" ;;
    esac
  done
  dir="$(dirname -- "$raw")"
  base="$(basename -- "$raw")"
  dir="$(CDPATH= cd -P -- "$dir" && pwd -P)" || return 1
  printf '%s/%s\n' "$dir" "$base"
}

server_bin_paths_match() {
  local a="$1" b="$2" ca cb
  [ "$a" = "$b" ] && return 0
  ca="$(canonical_path_if_exists "$a")" && cb="$(canonical_path_if_exists "$b")" && [ "$ca" = "$cb" ]
}

trim_env_value() {
  local val="$1"
  val="${val#"${val%%[![:space:]]*}"}"
  val="${val%"${val##*[![:space:]]}"}"
  printf '%s' "$val"
}

resolve_server_bin_env() {
  local primary alias
  primary="$(trim_env_value "${AFDESK_SERVER_BIN:-}")"
  alias="$(trim_env_value "${AF_DESK_SERVER_BIN:-}")"
  GIVEN_SERVER_BIN=""
  if [ -n "$primary" ] && [ -n "$alias" ]; then
    server_bin_paths_match "$primary" "$alias" \
      || die "AFDESK_SERVER_BIN ($primary) and AF_DESK_SERVER_BIN ($alias) mismatch"
    GIVEN_SERVER_BIN="$primary"
  elif [ -n "$primary" ]; then
    GIVEN_SERVER_BIN="$primary"
  elif [ -n "$alias" ]; then
    GIVEN_SERVER_BIN="$alias"
  fi
}

current_cargo_lock_sha256() {
  if [ -f "$REPO_ROOT/server-rs/Cargo.lock" ]; then
    sha256_file "$REPO_ROOT/server-rs/Cargo.lock"
  else
    printf ''
  fi
}

current_rustc_version() {
  local rustc_bin="${RUSTC:-rustc}"
  "$rustc_bin" --version 2>/dev/null | sed -n '1p' || printf ''
}

features_to_json() {
  if [ "$#" -eq 0 ]; then
    printf '[]'
  else
    printf '%s\n' "$@" | jq -R . | jq -sc 'map(select(length > 0)) | sort | unique'
  fi
}

write_server_bin_meta() {
  local bin="$1" profile="$2" lock_sha rustc_ver features_json tmp
  shift 2
  lock_sha="$(current_cargo_lock_sha256)"
  rustc_ver="$(current_rustc_version)"
  features_json="$(features_to_json "$@")"
  tmp="$(mktemp "$bin.meta.json.tmp.XXXXXX")" || return 1
  if ! jq -cn \
    --argjson schemaVersion "$SERVER_BIN_META_SCHEMA" \
    --arg worktreeTree "$TREE_HASH" \
    --arg cargoLockSha256 "$lock_sha" \
    --arg rustcVersion "$rustc_ver" \
    --arg profile "$profile" \
    --argjson features "$features_json" \
    '{
      schemaVersion: $schemaVersion,
      worktreeTree: $worktreeTree,
      cargoLockSha256: $cargoLockSha256,
      rustcVersion: $rustcVersion,
      profile: $profile,
      features: $features
    }' > "$tmp"; then
    rm -f "$tmp"
    return 1
  fi
  if ! mv -f "$tmp" "$bin.meta.json"; then
    rm -f "$tmp"
    return 1
  fi
}

resolve_server_bin_meta_path() {
  local bin="$1" real
  if [ -f "$bin.meta.json" ]; then
    printf '%s\n' "$bin.meta.json"
    return 0
  fi
  if real="$(canonical_path_if_exists "$bin")" && [ -f "$real.meta.json" ]; then
    printf '%s\n' "$real.meta.json"
    return 0
  fi
  return 1
}

validate_server_bin_meta() {
  local bin="$1" want_profile="$2" meta lock_sha rustc_ver features_json
  shift 2
  meta="$(resolve_server_bin_meta_path "$bin")" || return 0
  lock_sha="$(current_cargo_lock_sha256)"
  rustc_ver="$(current_rustc_version)"
  features_json="$(features_to_json "$@")"
  jq -e \
    --argjson wantSchema "$SERVER_BIN_META_SCHEMA" \
    --arg wantTree "$TREE_HASH" \
    --arg wantLock "$lock_sha" \
    --arg wantRustc "$rustc_ver" \
    --arg wantProfile "$want_profile" \
    --argjson wantFeatures "$features_json" \
    '
      .schemaVersion == $wantSchema
      and .worktreeTree == $wantTree
      and ($wantLock == "" or .cargoLockSha256 == $wantLock)
      and ($wantRustc == "" or .rustcVersion == $wantRustc)
      and .profile == $wantProfile
      and ((.features // null) | type == "array")
      and (.features | all(type == "string"))
      and ((.features | map(select(length > 0)) | sort | unique) == $wantFeatures)
    ' "$meta" > /dev/null 2>&1
}

use_plain_server_bin() {
  if [ "$STATE_plain" = given ] && [ -n "$GIVEN_SERVER_BIN" ]; then
    export AFDESK_SERVER_BIN="$GIVEN_SERVER_BIN"
    export AF_DESK_SERVER_BIN="$GIVEN_SERVER_BIN"
  elif [ "$STATE_plain" = ok ]; then
    export AFDESK_SERVER_BIN="$WORK_DIR/$SERVER_PKG"
    export AF_DESK_SERVER_BIN="$WORK_DIR/$SERVER_PKG"
  else
    export CARGO_TARGET_DIR="$NESTED_TARGET_DIR"
  fi
}

build_group() {
  local group="$1" built="$WORK_DIR/$1.binaries.json"
  group_select "$group" || return 1
  cargo nextest list --locked --manifest-path "$MANIFEST" "${SELECT[@]}" \
    --list-type binaries-only --message-format json > "$built" || return 1
  [ -s "$built" ] || { echo "FAIL: nextest 묶음 $group 의 시험 실행 파일 목록이 비었습니다." >&2; return 1; }
}

warm_group() {
  local group="$1" built="$WORK_DIR/$1.binaries.json" paths="$WORK_DIR/$1.warm.paths"
  if ! jq -ej '[."rust-binaries"[]? | ."binary-path" | select(type == "string")] | unique | map(. + "\u0000") | add' \
      "$built" > "$paths" \
    || [ ! -s "$paths" ] \
    || ! run_with_sanitized_env xargs -0 -n 1 -P "$WARM_JOBS" sh -c 'exec "$1" --list --format terse < /dev/null' _ < "$paths" > /dev/null; then
    echo "FAIL: nextest 묶음 $group 의 시험 실행 파일을 미리 실행하지 못했습니다." >&2
    return 1
  fi
}

run_once() {
  run_with_sanitized_env "$1" --help > /dev/null 2>&1 < /dev/null || true
}

prepare_nextest_config() {
  [ -f "$NEXTEST_CONFIG_SRC" ] && [ -r "$NEXTEST_CONFIG_SRC" ] \
    || die "nextest 설정 파일이 없거나 읽을 수 없습니다: $NEXTEST_CONFIG_SRC"
  RUN_NEXTEST_DIR="$WORK_DIR/nextest"
  RUN_NEXTEST_CONFIG="$WORK_DIR/nextest.toml"
  rm -rf "$RUN_NEXTEST_DIR" "$RUN_NEXTEST_CONFIG"
  mkdir -m 700 "$RUN_NEXTEST_DIR" || die "nextest 결과 폴더를 만들지 못했습니다: $RUN_NEXTEST_DIR"
  python3 - "$NEXTEST_CONFIG_SRC" "$RUN_NEXTEST_CONFIG" "$RUN_NEXTEST_DIR" <<'PY' \
    || die "실행별 nextest 설정 파일을 만들지 못했습니다: $NEXTEST_CONFIG_SRC"
import json
import os
import pathlib
import re
import sys

try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
store_dir = sys.argv[3]
text = src.read_text(encoding="utf-8")

def strip_toml_comment(line):
    quote = ""
    escaped = False
    for idx, ch in enumerate(line):
        if quote == '"':
            if escaped:
                escaped = False
            elif ch == "\\":
                escaped = True
            elif ch == '"':
                quote = ""
        elif quote == "'":
            if ch == "'":
                quote = ""
        elif ch in ('"', "'"):
            quote = ch
        elif ch == "#":
            return line[:idx]
    return line

if tomllib is not None:
    data = tomllib.loads(text)
    if "store" in data:
        sys.exit("nextest.toml에 이미 [store] 설정이 있습니다.")
    profiles = data.get("profile", {})
    if isinstance(profiles, dict):
        for name, cfg in profiles.items():
            if not isinstance(cfg, dict):
                continue
            junit = cfg.get("junit")
            if isinstance(junit, dict) and "path" in junit:
                path_val = junit["path"]
                if not isinstance(path_val, str) or path_val != "junit.xml":
                    sys.exit(f"nextest.toml profile.{name}.junit.path 가 'junit.xml' 이 아닙니다: {path_val!r}")
else:
    section = ""
    for raw in text.splitlines():
        stripped = strip_toml_comment(raw).strip()
        if not stripped:
            continue
        header = re.match(r"^\[\[?([^\[\]]+?)\]\]?$", stripped)
        if header:
            section = re.sub(r"\s+", "", header.group(1))
            if section == "store" or section.startswith("store."):
                sys.exit("nextest.toml에 이미 [store] 설정이 있습니다.")
            continue
        kv = re.match(r"^([A-Za-z0-9_.\-]+)\s*=\s*(.+)$", stripped)
        if not kv:
            continue
        key = kv.group(1)
        val = kv.group(2).strip()
        full_key = f"{section}.{key}" if section else key
        if full_key == "store" or full_key.startswith("store."):
            sys.exit("nextest.toml에 이미 [store] 설정이 있습니다.")
        if re.match(r"^profile\.[^.]+\.junit\.path$", full_key):
            qm = re.match(r'^("(?:\\.|[^"])*"|\x27[^\x27]*\x27)$', val)
            if qm and qm.group(1).startswith('"'):
                parsed_val = json.loads(qm.group(1))
            elif qm:
                parsed_val = qm.group(1)[1:-1]
            else:
                parsed_val = val
            if parsed_val != "junit.xml":
                sys.exit(f"nextest.toml {full_key} 가 'junit.xml' 이 아닙니다: {parsed_val!r}")

sep = "" if not text or text.endswith("\n") else "\n"
rendered = f"{text}{sep}\n[store]\ndir = {json.dumps(store_dir, ensure_ascii=False)}\n"
if tomllib is not None:
    parsed = tomllib.loads(rendered)
    if parsed.get("store", {}).get("dir") != store_dir:
        sys.exit("생성된 nextest.toml store.dir 검증에 실패했습니다.")

fd = os.open(dst, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, "w", encoding="utf-8") as fh:
    fh.write(rendered)
PY
}

test_group() {
  local group="$1" built="$2" threads="$3" rc=0 report="$TARGET_DIR/nextest"
  local junit="$RUN_NEXTEST_DIR/$group/junit.xml" tmp_junit=""
  [ -z "$TEST_TMP_DIR" ] || local -x TMPDIR="$TEST_TMP_DIR"
  rm -f "$junit"
  (
    [ "$SCCACHE_MANAGED" != 1 ] || unset RUSTC_WRAPPER
    run_with_sanitized_env cargo nextest run --config-file "$RUN_NEXTEST_CONFIG" \
      --cargo-metadata "$WORK_DIR/cargo.json" \
      --binaries-metadata "$WORK_DIR/$built.binaries.json" -E "$(group_expr "$group")" \
      --profile "$group" --retries 0 --no-tests fail --test-threads "$threads"
  ) || rc=$?
  if junit_counts "$junit" > /dev/null 2>&1; then
    if ! mkdir -p "$report/default" \
      || ! tmp_junit="$(mktemp "$report/default/.junit-$group.xml.tmp.XXXXXX")" \
      || ! cp "$junit" "$tmp_junit" \
      || ! mv -f "$tmp_junit" "$report/default/junit-$group.xml"; then
      [ -z "$tmp_junit" ] || rm -f "$tmp_junit"
      echo "경고: JUnit 결과를 복사하지 못했습니다 ($group): $report/default/junit-$group.xml" >&2
    fi
  elif [ "$rc" -eq 0 ]; then
    echo "FAIL: nextest 묶음 $group 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다: $junit" >&2
    rc=1
  else
    echo "경고: nextest 묶음 $group 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다: $junit" >&2
  fi
  [ "$rc" -eq 0 ] || echo "FAIL: nextest 묶음 $group 종료값 $rc" >&2
  return "$rc"
}

job_prepare() {
  cargo metadata --format-version 1 --locked --manifest-path "$MANIFEST" > "$WORK_DIR/cargo.json" || return 1
  provide_test_bins
}

job_plain() {
  build_bin "$SERVER_PKG" "$SERVER_PKG" --target-dir "$PLAIN_TARGET_DIR" \
    || { echo "FAIL: 기능 없는 $SERVER_PKG 실행 파일을 준비하지 못했습니다." >&2; return 1; }
  write_server_bin_meta "$WORK_DIR/$SERVER_PKG" debug \
    || { echo "FAIL: 기능 없는 $SERVER_PKG 메타데이터를 쓰지 못했습니다." >&2; return 1; }
  run_once "$WORK_DIR/$SERVER_PKG"
}

job_server_build() {
  build_group server
}

job_server_warm() {
  local rc=0
  run_once "$TARGET_DIR/debug/$SERVER_PKG" &
  warm_group server || rc=$?
  wait
  return "$rc"
}

job_server() {
  unset AFDESK_SERVER_BIN AF_DESK_SERVER_BIN
  test_group server server "$SERVER_THREADS"
}

job_other_build() {
  build_group other
}

job_other_warm() {
  warm_group other
}

job_feature_build() {
  local index=0
  local -a args=()
  while [ "$index" -lt "${#FEATURE_PKGS[@]}" ]; do
    read -r -a args <<< "${FEATURE_FLAGS[$index]}"
    CARGO_TARGET_DIR="$NESTED_TARGET_DIR" CARGO_BUILD_BUILD_DIR="$TARGET_DIR" \
      run_with_sanitized_env cargo test --locked --manifest-path "$MANIFEST" \
      -p "${FEATURE_PKGS[$index]}" "${args[@]}" -- --list > /dev/null
    index=$((index + 1))
  done
}

job_other() {
  use_plain_server_bin
  test_group other other "$OTHER_THREADS"
}

run_feature_line() {
  local index="$1" pkg="${FEATURE_PKGS[$1]}" out="$WORK_DIR/feature.out" rc=0 ran
  local -a args=() filters=()
  unset AFDESK_SERVER_BIN AF_DESK_SERVER_BIN
  read -r -a args <<< "${FEATURE_FLAGS[$index]}"
  if [ -n "${FEATURE_FILTERS[$index]}" ]; then
    read -r -a filters <<< "${FEATURE_FILTERS[$index]}"
    args+=(-- "${filters[@]}")
  fi
  echo "==> 기능 줄: cargo test -p $pkg ${args[*]}"
  CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false \
    CARGO_TARGET_DIR="$NESTED_TARGET_DIR" CARGO_BUILD_BUILD_DIR="$TARGET_DIR" \
    AF_TEST_CONTEXT="feature:$pkg" \
    run_with_sanitized_env cargo test --no-fail-fast --locked --manifest-path "$MANIFEST" -p "$pkg" "${args[@]}" \
    > "$out" 2>&1 || rc=$?
  cat "$out"
  cat "$out" >> "$WORK_DIR/feature.log"
  ran="$(awk '
    /^test result: / { for (i = 2; i <= NF; i++) if ($i == "passed;" || $i == "failed;") total += $(i - 1) }
    END { print total + 0 }
  ' "$out")" || return 1
  if [ "$rc" -ne 0 ]; then
    echo "FAIL: 기능 줄 종료값 $rc: -p $pkg ${args[*]}" >&2
    return 1
  fi
  if [ "$ran" -eq 0 ]; then
    echo "FAIL: 기능 줄이 실행한 시험이 0건입니다: -p $pkg ${args[*]}" >&2
    return 1
  fi
}

job_nested() {
  local lists="$WORK_DIR/other.binaries.json" rc index=0
  [ "$STATE_server_build" != ok ] || lists="$WORK_DIR/server.binaries.json:$lists"
  set +e
  (
    set -e
    export AFDESK_TEST_BINARIES="$lists"
    export AFDESK_TEST_BINARIES_TREE="$TREE_HASH"
    use_plain_server_bin
    export CARGO_TARGET_DIR="$NESTED_TARGET_DIR"
    test_group nested other "$NESTED_THREADS"
  )
  rc=$?
  set -e
  : > "$WORK_DIR/feature.log"
  while [ "$index" -lt "${#FEATURE_PKGS[@]}" ]; do
    run_feature_line "$index" || rc=1
    index=$((index + 1))
  done
  return "$rc"
}

first_runs_done() {
  local job state
  for job in plain server_warm other_warm; do
    state="STATE_$job"
    case "${!state}" in pending | running) return 1 ;; esac
  done
}

job_gate() {
  GATE=wait
  case "$1" in
    prepare | plain) GATE=start ;;
    server_build)
      case "$STATE_prepare" in ok) GATE=start ;; esac
      ;;
    server_warm)
      case "$STATE_server_build" in
        ok) GATE=start ;;
        fail | skipped) GATE=skip ;;
      esac
      ;;
    other_warm | feature_build)
      case "$STATE_other_build" in
        ok) GATE=start ;;
        fail | skipped) GATE=skip ;;
      esac
      ;;
    server)
      case "$STATE_server_build" in
        ok) case "$STATE_server_warm" in ok | fail) GATE=start ;; esac ;;
        fail | skipped) GATE=skip ;;
      esac
      ;;
    other_build)
      case "$STATE_server_build" in ok | fail) GATE=start ;; esac
      ;;
    other | nested)
      case "$STATE_other_build" in
        ok)
          first_runs_done || return 0
          if [ "$1" = other ] && [ "$STATE_plain" != fail ]; then
            GATE=start
          else
            case "$STATE_feature_build" in ok | fail) GATE=start ;; esac
          fi
          ;;
        fail | skipped) GATE=skip ;;
      esac
      ;;
  esac
}

start_job() {
  local job="$1"
  echo "==> [+${SECONDS}s] $job 시작"
  printf -v "BEGAN_$job" '%s' "$SECONDS"
  set -m
  (
    trap - EXIT INT TERM HUP
    trap '' TTIN TTOU
    set +e
    (
      set -e
      "job_$job"
    )
    echo "$?" > "$WORK_DIR/$job.rc"
  ) > "$WORK_DIR/$job.log" 2>&1 < /dev/null &
  printf -v "GROUP_$job" '%s' "$!"
  set +m
  printf -v "STATE_$job" '%s' running
}

finish_job() {
  local job="$1" group="GROUP_$1" began="BEGAN_$1" rc state=ok dur
  [ -f "$WORK_DIR/$job.rc" ] || ! kill -0 "${!group}" 2>/dev/null || return 0
  wait "${!group}" 2>/dev/null || true
  rc="$(cat "$WORK_DIR/$job.rc" 2>/dev/null || echo 1)"
  [ "$rc" = 0 ] || state=fail
  dur=$((SECONDS - ${!began}))
  printf -v "STATE_$job" '%s' "$state"
  printf -v "DUR_$job" '%s' "$dur"
  echo "==> [+${SECONDS}s] $job 끝: 종료값 $rc, ${dur}초"
  cat "$WORK_DIR/$job.log"
  echo "<== $job 출력 끝"
  kill -0 -- "-${!group}" 2>/dev/null || printf -v "$group" '%s' ""
}

junit_counts() {
  local file="$1" out
  if [ ! -f "$file" ] || [ -L "$file" ] || [ ! -r "$file" ] || [ ! -s "$file" ]; then
    printf '0 0 0\n'
    return 1
  fi
  if ! out="$(python3 - "$file" <<'PY'
import re
import sys
import xml.etree.ElementTree as ET

NUM_RE = re.compile(r"^[0-9]+$")

def attr_int(elem, name):
    val = elem.attrib.get(name)
    if val is None:
        return None
    if not NUM_RE.match(val):
        sys.exit(1)
    return int(val)

try:
    root = ET.parse(sys.argv[1]).getroot()
except (ET.ParseError, OSError):
    sys.exit(1)

if root.tag not in ("testsuites", "testsuite"):
    sys.exit(1)

has_root = False
root_tests = root_failures = root_errors = root_skipped = 0
suite_tests = suite_failures = suite_errors = suite_disabled = suite_skipped = 0

if root.tag == "testsuites":
    v = attr_int(root, "tests")
    if v is not None:
        has_root = True
        root_tests = v
    v = attr_int(root, "failures")
    if v is not None:
        root_failures = v
    v = attr_int(root, "errors")
    if v is not None:
        root_errors = v
    v = attr_int(root, "skipped")
    if v is not None:
        root_skipped = v
    suites = root.findall(".//testsuite")
else:
    suites = [root]

for suite in suites:
    v = attr_int(suite, "tests")
    if v is not None:
        suite_tests += v
    v = attr_int(suite, "failures")
    if v is not None:
        suite_failures += v
    v = attr_int(suite, "errors")
    if v is not None:
        suite_errors += v
    v = attr_int(suite, "disabled")
    if v is not None:
        suite_disabled += v
    v = attr_int(suite, "skipped")
    if v is not None:
        suite_skipped += v

tag_skipped = sum(1 for _ in root.iter("skipped"))
tests = root_tests if has_root else suite_tests
failed = (root_failures if has_root else suite_failures) + (root_errors if has_root else suite_errors)
ignored = root_skipped
if ignored == 0:
    ignored = suite_skipped + suite_disabled
if ignored == 0:
    ignored = tag_skipped
passed = tests - failed - ignored
if passed < 0:
    passed = 0
print(f"{passed} {failed} {ignored}")
PY
)"; then
    printf '0 0 0\n'
    return 1
  fi
  printf '%s\n' "$out"
}

cargo_log_counts() {
  local file="$1"
  [ -f "$file" ] || { printf '0 0 0\n'; return 0; }
  awk '
    /^test result: / {
      for (i = 2; i <= NF; i++) {
        if ($i == "passed;") passed += $(i - 1)
        else if ($i == "failed;") failed += $(i - 1)
        else if ($i == "ignored;") ignored += $(i - 1)
      }
    }
    END { printf "%d %d %d\n", passed + 0, failed + 0, ignored + 0 }
  ' "$file"
}

record_group_counts() {
  local group="$1" p=0 f=0 i=0 cp=0 cf=0 ci=0 counts=""
  local junit="$RUN_NEXTEST_DIR/$group/junit.xml"
  if counts="$(junit_counts "$junit" 2>/dev/null)"; then
    read -r p f i <<< "$counts"
  fi
  if [ "$group" = nested ]; then
    read -r cp cf ci <<< "$(cargo_log_counts "$WORK_DIR/feature.log")"
    p=$((p + cp))
    f=$((f + cf))
    i=$((i + ci))
  fi
  printf -v "PASS_$group" '%s' "$p"
  printf -v "FAIL_$group" '%s' "$f"
  printf -v "IGN_$group" '%s' "$i"
}

timing_guard_disabled() {
  [ "${AF_TEST_TIME_GUARD_OFF:-0}" = 1 ] \
    || [ "${AFDESK_B_OFF:-0}" = 1 ] \
    || [ "${AF_B_OFF:-0}" = 1 ]
}

resolve_target_seconds() {
  local val="${SERVER_TESTS_TARGET_SECONDS:-$TARGET_SECONDS}"
  [[ "$val" =~ $NONNEG_COUNT_PATTERN ]] \
    || die "SERVER_TESTS_TARGET_SECONDS 는 0 이상의 정수여야 합니다: '$val'"
  EFFECTIVE_TARGET_SECONDS="$val"
}

slowest_tests_json() {
  local report="$1" limit="$SLOWEST_TEST_LIMIT"
  python3 - "$report" "$limit" <<'PY'
import json
import pathlib
import sys
import xml.etree.ElementTree as ET

report = pathlib.Path(sys.argv[1])
limit = int(sys.argv[2])
rows = []
for group in ("server", "other", "nested"):
    path = report / group / "junit.xml"
    if not path.is_file() or path.is_symlink():
        continue
    try:
        if path.stat().st_size == 0:
            continue
        root = ET.parse(path).getroot()
    except (ET.ParseError, OSError):
        continue
    if root.tag not in ("testsuites", "testsuite"):
        continue
    for case in root.iter("testcase"):
        raw_time = case.attrib.get("time")
        if raw_time is None:
            continue
        try:
            seconds = float(raw_time)
        except ValueError:
            continue
        if seconds < 0:
            continue
        rows.append({
            "group": group,
            "classname": case.attrib.get("classname", ""),
            "name": case.attrib.get("name", ""),
            "raw_seconds": seconds,
        })
rows.sort(key=lambda item: (-item["raw_seconds"], item["group"], item["classname"], item["name"]))
top = [
    {
        "group": item["group"],
        "classname": item["classname"],
        "name": item["name"],
        "seconds": round(item["raw_seconds"], 3),
    }
    for item in rows[:limit]
]
print(json.dumps(top, ensure_ascii=False))
PY
}

write_timing_tsv() {
  local tsv="$1"
  shift
  {
    printf 'phase\tstate\tseconds\tpassed\tfailed\tignored\n'
    printf '%s\n' "$@"
  } > "$tsv"
}

write_timing_json() {
  local json="$1" status="$2" slowest_json="$3"
  shift 3
  jq -Rn \
    --argjson exitCode "$status" \
    --argjson server "$SERVER_THREADS" \
    --argjson other "$OTHER_THREADS" \
    --argjson nested "$NESTED_THREADS" \
    --argjson targetSeconds "$EFFECTIVE_TARGET_SECONDS" \
    --argjson slowestTests "$slowest_json" '
      [inputs | select(length > 0) | split("\t") | {
        phase: .[0],
        state: .[1],
        seconds: (.[2] | tonumber),
        passed: (.[3] | tonumber),
        failed: (.[4] | tonumber),
        ignored: (.[5] | tonumber)
      }] | {
        schemaVersion: 1,
        exitCode: $exitCode,
        targetSeconds: $targetSeconds,
        threads: { server: $server, other: $other, nested: $nested },
        phases: .,
        slowestTests: $slowestTests
      }
    ' < <(printf '%s\n' "$@") > "$json"
}

write_timing_report() {
  local status="$1" init_dur="$2" report_start="$3" run_start="$4"
  local report_dir="$TARGET_DIR/nextest/default"
  local tsv="$report_dir/timings.tsv"
  local json="$report_dir/timings.json"
  local total_passed=0 total_failed=0 total_ignored=0
  local total_state="ok" report_dur total_dur job slowest_json='[]' slowest_count=0
  local state_var dur_var pass_var fail_var ign_var
  local -a rows=()
  [ "$status" -eq 0 ] || total_state="fail"
  for job in server other nested; do
    pass_var="PASS_$job"
    fail_var="FAIL_$job"
    ign_var="IGN_$job"
    total_passed=$((total_passed + ${!pass_var}))
    total_failed=$((total_failed + ${!fail_var}))
    total_ignored=$((total_ignored + ${!ign_var}))
  done
  report_dur=$((SECONDS - report_start))
  total_dur=$((SECONDS - run_start))
  if ! timing_guard_disabled; then
    slowest_json="$(slowest_tests_json "$RUN_NEXTEST_DIR" 2>/dev/null || printf '[]')"
    slowest_count="$(printf '%s' "$slowest_json" | jq -r 'length' 2>/dev/null || printf '0')"
  fi
  rows+=("init	ok	$init_dur	0	0	0")
  for job in "${JOBS[@]}"; do
    state_var="STATE_$job"
    dur_var="DUR_$job"
    pass_var="PASS_$job"
    fail_var="FAIL_$job"
    ign_var="IGN_$job"
    rows+=("$job	${!state_var}	${!dur_var}	${!pass_var}	${!fail_var}	${!ign_var}")
  done
  rows+=("report	ok	$report_dur	0	0	0")
  rows+=("total	$total_state	$total_dur	$total_passed	$total_failed	$total_ignored")

  local wrote_report=0
  if mkdir -p "$report_dir"; then
    if write_timing_tsv "$tsv" "${rows[@]}"; then
      if write_timing_json "$json" "$status" "$slowest_json" "${rows[@]}"; then
        wrote_report=1
      else
        echo "경고: 시간 요약 JSON을 쓰지 못했습니다: $json" >&2
      fi
    else
      echo "경고: 시간 요약 TSV를 쓰지 못했습니다: $tsv" >&2
    fi
  else
    echo "경고: 시간 요약 폴더를 만들지 못했습니다: $report_dir" >&2
  fi

  echo "==> 단계별 시간 요약 (초 / 통과 / 실패 / 무시):"
  printf '%-14s %-8s %7s %7s %7s %7s\n' phase state seconds passed failed ignored
  printf '%s\n' "${rows[@]}" | awk -F '\t' '{ printf "%-14s %-8s %7s %7s %7s %7s\n", $1, $2, $3, $4, $5, $6 }'
  if ! timing_guard_disabled && [ "$slowest_count" -gt 0 ]; then
    echo "==> 가장 긴 시험 상위 ${SLOWEST_TEST_LIMIT}개:"
    printf '%s' "$slowest_json" | jq -r '.[] | "  \(.seconds)s\t\(.group)\t\(.classname)\t\(.name)"'
  fi
  [ "$wrote_report" -eq 0 ] || echo "==> 시간 요약 파일: $tsv, $json"
  if ! timing_guard_disabled && [ "$EFFECTIVE_TARGET_SECONDS" -gt 0 ] && [ "$total_dur" -gt "$EFFECTIVE_TARGET_SECONDS" ]; then
    echo "경고: 전체 시험 시간 ${total_dur}초가 목표 ${EFFECTIVE_TARGET_SECONDS}초(CPU ${TARGET_REF_CPUS}개 기준, 현재 CPU ${DETECTED_CPUS}개)를 넘었습니다. 실패로 처리하지 않습니다." >&2
  fi
}

resolve_threads() {
  local cpus reason="" name variable value
  cpus="$(getconf _NPROCESSORS_ONLN 2>/dev/null)" || reason="getconf _NPROCESSORS_ONLN 이 실패했습니다"
  if [ -z "$reason" ] && ! [[ "$cpus" =~ $COUNT_PATTERN ]]; then
    reason="getconf _NPROCESSORS_ONLN 의 값이 1 이상의 정수가 아닙니다: '$cpus'"
  fi
  if [ -n "$reason" ]; then
    cpus="$FALLBACK_CPUS"
    echo "CPU 수를 알 수 없어 $cpus 로 계산합니다: $reason" >&2
  fi
  WARM_JOBS="$cpus"
  DETECTED_CPUS="$cpus"
  if [ "$cpus" -ge 16 ]; then
    SERVER_THREADS=$((cpus * 8 / 9))
    OTHER_THREADS=$((cpus * 4 / 9))
  else
    SERVER_THREADS=$((cpus * 2 / 3))
    OTHER_THREADS=$((cpus / 3))
  fi
  NESTED_THREADS=1
  if [ "$cpus" -ge 12 ]; then
    NESTED_THREADS=2
  fi
  [ "$SERVER_THREADS" -ge 1 ] || SERVER_THREADS=1
  [ "$OTHER_THREADS" -ge 1 ] || OTHER_THREADS=1
  [ "$SERVER_THREADS" -le "$cpus" ] || SERVER_THREADS="$cpus"
  [ "$OTHER_THREADS" -le "$cpus" ] || OTHER_THREADS="$cpus"
  if [ -n "${AF_SERVER_TESTS_NESTED_JOBS+x}" ]; then
    value="$AF_SERVER_TESTS_NESTED_JOBS"
    [[ "$value" =~ $COUNT_PATTERN ]] || die "AF_SERVER_TESTS_NESTED_JOBS 는 1 이상의 정수여야 합니다: '$value'"
    NESTED_THREADS="$value"
  fi
  for name in SERVER OTHER NESTED; do
    variable="SERVER_TEST_THREADS_$name"
    [ -n "${!variable+x}" ] || continue
    value="${!variable}"
    [[ "$value" =~ $COUNT_PATTERN ]] || die "$variable 는 1 이상의 정수여야 합니다: '$value'"
    printf -v "${name}_THREADS" '%s' "$value"
  done
  echo "==> 시험 스레드: server=$SERVER_THREADS other=$OTHER_THREADS nested=$NESTED_THREADS (CPU $cpus)"
}

work_tree_hash() (
  trap - EXIT INT TERM HUP
  local name index objects
  local -a safe_git=(git -c core.fsmonitor=false -c core.splitIndex=false)
  for name in "${!GIT_@}"; do
    unset "$name"
  done
  index="$("${safe_git[@]}" rev-parse --git-path index)" || exit 1
  objects="$("${safe_git[@]}" rev-parse --git-path objects)" || exit 1
  case "$objects" in
    /*) ;;
    *) objects="$REPO_ROOT/$objects" ;;
  esac
  mkdir "$WORK_DIR/tree-objects" || exit 1
  [ ! -f "$index" ] || cp -p "$index" "$WORK_DIR/tree-index" || exit 1
  export GIT_INDEX_FILE="$WORK_DIR/tree-index"
  export GIT_OBJECT_DIRECTORY="$WORK_DIR/tree-objects"
  export GIT_ALTERNATE_OBJECT_DIRECTORIES="$objects"
  "${safe_git[@]}" add -A >&2 || exit 1
  "${safe_git[@]}" write-tree
)

prune_objects() (
  trap - EXIT INT TERM HUP
  target="$1"
  errors="$2"
  dir="$target/debug/deps"
  [ "$target" = "$TARGET_DIR" ] || [ ! -L "$target" ] || return 0
  [ -d "$dir" ] && [ ! -L "$target/debug" ] || return 0
  rc=0
  find "$dir" -maxdepth 1 -type f -name '*.rcgu.o' -cmin +60 -print -delete 2> "$errors" || rc=$?
  if [ "$rc" -ne 0 ] || [ -s "$errors" ]; then
    echo "경고: 오래된 *.rcgu.o 를 다 지우지 못했습니다: $dir" >&2
    sed -n '1,3p' "$errors" >&2
  fi
)

prune_old_objects() {
  local target pid index=0 matched failed
  local -a pids=()
  for target in "$TARGET_DIR" "$PLAIN_TARGET_DIR" "$NESTED_TARGET_DIR"; do
    prune_objects "$target" "$WORK_DIR/unpruned.$index" > "$WORK_DIR/pruned.$index" &
    pids+=("$!")
    index=$((index + 1))
  done
  for pid in "${pids[@]}"; do
    wait "$pid" || true
  done
  matched="$(cat "$WORK_DIR"/pruned.* | wc -l)"
  failed="$(cat /dev/null "$WORK_DIR"/unpruned.* 2>/dev/null | wc -l)" || true
  echo "==> [+${SECONDS}s] 오래된 *.rcgu.o 삭제: $((matched - failed))개"
}

prune_nested_fixture_artifacts() (
  trap - EXIT INT TERM HUP
  dir="$NESTED_TARGET_DIR/debug"
  [ ! -L "$NESTED_TARGET_DIR" ] && [ -d "$dir" ] && [ ! -L "$dir" ] || return 0
  for sub in deps .fingerprint incremental; do
    [ -d "$dir/$sub" ] && [ ! -L "$dir/$sub" ] || continue
    find "$dir/$sub" -maxdepth 1 -cmin +60 \( \
      -name 'af-journey-fixture-*' -o -name 'af_journey_fixture_*' -o -name 'libaf_journey_fixture_*' -o \
      -name 'journey_*' -o \
      -name 'sample-crate-*' -o -name 'sample_crate_*' -o -name 'libsample_crate_*' -o \
      -name 'sample_e2e_*' \
    \) -exec rm -rf -- {} + 2>/dev/null || true
  done
)

run_all() {
  local job state busy group path status=0 report="$TARGET_DIR/nextest" index=0
  local run_start="$SECONDS" init_dur report_start
  resolve_server_bin_env
  resolve_target_seconds
  resolve_threads
  prepare_nextest_config
  unset AFDESK_TEST_BINARIES AFDESK_TEST_BINARIES_TREE
  TREE_HASH="$(work_tree_hash)" && [[ "$TREE_HASH" =~ $HASH_PATTERN ]] \
    || die "작업 폴더의 git tree 해시를 계산하지 못했습니다."
  echo "==> [+${SECONDS}s] 작업 폴더 tree: $TREE_HASH"
  prune_old_objects
  prune_nested_fixture_artifacts
  for group in server other nested; do
    rm -f "$report/$group/junit.xml" "$report/default/junit-$group.xml"
  done
  for path in "$report/default/timings.tsv" "$report/default/timings.json"; do
    [ -d "$path" ] && [ ! -L "$path" ] || rm -f "$path"
  done
  if [ -n "$GIVEN_SERVER_BIN" ]; then
    if validate_server_bin_meta "$GIVEN_SERVER_BIN" debug; then
      STATE_plain=given
    else
      echo "경고: 미리 빌드한 $SERVER_PKG 메타데이터가 맞지 않아 다시 빌드합니다: $GIVEN_SERVER_BIN" >&2
      GIVEN_SERVER_BIN=""
      unset AFDESK_SERVER_BIN AF_DESK_SERVER_BIN
    fi
  fi
  use_memory_disk
  mkdir -m 700 "${TEST_TMP_DIR:-$WORK_DIR}/db-template"
  export AFDESK_TEST_DB_TEMPLATE_DIR="${TEST_TMP_DIR:-$WORK_DIR}/db-template"
  use_direct_git
  setup_provider_block
  init_dur=$((SECONDS - run_start))

  while :; do
    busy=0
    for job in "${JOBS[@]}"; do
      state="STATE_$job"
      if [ "${!state}" = pending ]; then
        job_gate "$job"
        case "$GATE" in
          start) start_job "$job" ;;
          skip)
            printf -v "$state" '%s' skipped
            echo "==> [+${SECONDS}s] $job 건너뜀: 앞 단계 실패"
            ;;
        esac
      fi
      if [ "${!state}" = running ]; then
        finish_job "$job"
        if [ "$job" = prepare ] && [ "$STATE_prepare" = ok ]; then
          export_test_bins
        fi
      fi
      case "${!state}" in pending | running) busy=1 ;; esac
    done
    [ "$STATE_prepare" != fail ] || break
    [ "$busy" -eq 1 ] || break
    sleep 0.2
  done

  report_start="$SECONDS"
  for group in server other nested; do
    record_group_counts "$group"
  done
  for job in "${JOBS[@]}"; do
    state="STATE_$job"
    case "${!state}" in
      fail | skipped)
        echo "FAIL: 단계 $job: ${!state}" >&2
        status=1
        ;;
    esac
  done
  while [ "$STATE_nested" = skipped ] && [ "$index" -lt "${#FEATURE_PKGS[@]}" ]; do
    echo "FAIL: 기능 줄을 돌리지 못했습니다: -p ${FEATURE_PKGS[$index]} ${FEATURE_FLAGS[$index]}" >&2
    index=$((index + 1))
  done
  check_provider_block_hits || status=1
  write_timing_report "$status" "$init_dur" "$report_start" "$run_start"
  echo "==> [+${SECONDS}s] 모두 끝: 종료값 $status"
  return "$status"
}

use_sccache
load_merged
load_ssot
load_nested
case "$COMMAND" in
  run) run_all ;;
  list)
    collect_nextest
    collect_features
    cat "$WORK_DIR/nextest.names" "$WORK_DIR/feature.names"
    ;;
  verify) verify_sets ;;
esac
