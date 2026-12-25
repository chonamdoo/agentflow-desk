#!/bin/sh
set -eu
unset GIT_DIR GIT_WORK_TREE GIT_IMPLICIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_PREFIX GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_GRAFT_FILE GIT_SHALLOW_FILE \
  GIT_NO_REPLACE_OBJECTS GIT_REPLACE_REF_BASE GIT_CEILING_DIRECTORIES GIT_DISCOVERY_ACROSS_FILESYSTEM \
  GIT_CONFIG GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT GIT_CONFIG_GLOBAL GIT_CONFIG_SYSTEM GIT_CONFIG_NOSYSTEM GIT_EXEC_PATH

MAX_BLOCKS=3
STRICT_MODE=0
PROVIDER=""
REPO_ROOT_ARG=""
HELP_FLAG=0
ARG_ERR=""

while [ "$#" -gt 0 ]; do
  case "$1" in
    --provider)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        ARG_ERR="--provider requires a name"
        break
      fi
      PROVIDER="$2"
      shift 2
      ;;
    --repo-root)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        ARG_ERR="--repo-root requires a path"
        break
      fi
      REPO_ROOT_ARG="$2"
      shift 2
      ;;
    --strict)
      STRICT_MODE=1
      shift
      ;;
    -h|--help)
      HELP_FLAG=1
      shift
      ;;
    -*)
      ARG_ERR="unknown argument: $1"
      break
      ;;
    *)
      if [ -z "$PROVIDER" ]; then
        PROVIDER="$1"
        shift
      else
        ARG_ERR="unknown argument: $1"
        break
      fi
      ;;
  esac
done

if [ "$HELP_FLAG" -eq 1 ]; then
  echo "Usage: sh tools/dev-stop-hook.sh <claude|codex|agy> [--repo-root <path>] [--strict]"
  exit 0
fi

adapter_for() {
  case "$1" in
    claude) printf '%s' claude ;;
    codex) printf '%s' codex ;;
    agy) printf '%s' agy ;;
    *) printf '%s' none ;;
  esac
}

ADAPTER=$(adapter_for "$PROVIDER")

MANAGED=0
if [ -n "${AF_VERIFY_PR+x}" ] || [ -n "${AF_VERIFY_TASK+x}" ] || [ -n "${AF_VERIFY_PROJECT+x}" ]; then
  MANAGED=1
fi
case "${AF_VERIFY_REQUIRED-0}" in
  0) ;;
  *) MANAGED=1 ;;
esac

if [ "${AF_DESK_DEV_HOOKS:-0}" != "1" ] && [ "$MANAGED" -eq 0 ]; then
  if [ "$ADAPTER" = "agy" ]; then
    printf '%s\n' '{"decision":"allow_stop"}'
  fi
  exit 0
fi

json_escape() {
  if command -v node >/dev/null 2>&1; then
    if escaped=$(printf '%s' "$1" | node -e 'const s = require("fs").readFileSync(0,"utf8"); process.stdout.write(JSON.stringify(s));' 2>/dev/null); then
      printf '%s' "$escaped"
      return 0
    fi
  fi
  if command -v python3 >/dev/null 2>&1; then
    if escaped=$(printf '%s' "$1" | PATH="$PATH:/usr/bin:/bin" python3 -I -S -c 'import json,sys; sys.stdout.write(json.dumps(sys.stdin.buffer.read().decode("utf-8","replace")))' 2>/dev/null); then
      printf '%s' "$escaped"
      return 0
    fi
  fi
  if command -v awk >/dev/null 2>&1; then
    printf '%s' "$1" | awk 'BEGIN{ORS=""} { if (NR>1) print "\\n"; gsub(/\\/,"\\\\"); gsub(/"/,"\\\""); gsub(/\t/,"\\t"); gsub(/\r/,"\\r"); print }' | (
      if command -v tr >/dev/null 2>&1; then
        tr -d '\001-\010\013\014\016-\037'
      else
        cat
      fi
    ) | awk 'BEGIN{ORS=""} { printf "\"%s\"", $0 }'
    return 0
  fi
  printf '%s' '"verification blocked"'
}

emit_pass() {
  if [ "$ADAPTER" = "agy" ]; then
    printf '%s\n' '{"decision":"allow_stop"}'
  fi
  exit 0
}

emit_block() {
  block_count="$1"
  block_msg="$2"
  if [ "$ADAPTER" = "agy" ]; then
    reason_json=$(json_escape "$block_msg")
    printf '{"decision":"continue","reason":%s}\n' "$reason_json"
    printf '%s\n' "$block_msg" >&2
    exit 0
  fi
  printf 'Verification blocked (%s/%s). See diagnostics.\n' "$block_count" "$MAX_BLOCKS"
  printf '%s\n' "$block_msg" >&2
  exit 2
}

emit_release() {
  release_msg="dev-stop-hook: $1; releasing the session without completion. Report this work as unverified and hand it to the supervisor."
  if [ "$ADAPTER" = "agy" ]; then
    printf '%s\n' "$release_msg" >&2
    printf '%s\n' '{"decision":"allow_stop"}'
    exit 0
  fi
  if [ "$STRICT_MODE" -eq 1 ]; then
    printf 'Verification blocked. See diagnostics.\n'
    printf '%s\n' "$release_msg" >&2
    exit 2
  fi
  printf '%s\n' "$release_msg" >&2
  exit 1
}

if [ "$ADAPTER" = "none" ]; then
  if [ -z "$PROVIDER" ]; then
    emit_release "missing provider argument"
  fi
  emit_release "no stop-hook adapter for provider '$PROVIDER'"
fi

if [ -n "$ARG_ERR" ]; then
  emit_release "$ARG_ERR"
fi

SCRIPT_PATH="$0"
case "$SCRIPT_PATH" in
  */*) SCRIPT_DIR_RAW="${SCRIPT_PATH%/*}" ;;
  *) SCRIPT_DIR_RAW="." ;;
esac
[ -n "$SCRIPT_DIR_RAW" ] || SCRIPT_DIR_RAW="/"
SCRIPT_DIR=$(CDPATH= cd -- "$SCRIPT_DIR_RAW" && pwd)
if [ -n "$REPO_ROOT_ARG" ]; then
  REPO_ROOT=$(CDPATH= cd -- "$REPO_ROOT_ARG" 2>/dev/null && pwd) || emit_release "invalid --repo-root path: $REPO_ROOT_ARG"
else
  REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." 2>/dev/null && pwd) || emit_release "cannot resolve repository root"
fi

DIAG_TMP=""
COMPLETE_TMP=""
DIFF_TMP=""
if command -v mktemp >/dev/null 2>&1; then
  DIAG_TMP=$(mktemp "${TMPDIR:-/tmp}/af-stop-diag.XXXXXX" 2>/dev/null || true)
fi
if [ -z "$DIAG_TMP" ]; then
  DIAG_TMP="${TMPDIR:-/tmp}/af-stop-diag.$$"
  : > "$DIAG_TMP" 2>/dev/null || true
fi
cleanup_diag() {
  if [ -n "$DIAG_TMP" ]; then
    rm -f "$DIAG_TMP" 2>/dev/null || true
  fi
  if [ -n "$COMPLETE_TMP" ]; then
    rm -f "$COMPLETE_TMP" 2>/dev/null || true
  fi
  if [ -n "$DIFF_TMP" ]; then
    rm -f "$DIFF_TMP" 2>/dev/null || true
  fi
}
trap cleanup_diag EXIT

hash_stdin() {
  HEX=""
  if command -v shasum >/dev/null 2>&1; then
    if out=$(shasum -a 256 2>/dev/null); then
      set -- $out
      HEX="${1:-}"
    fi
  fi
  if [ -z "$HEX" ] && command -v sha256sum >/dev/null 2>&1; then
    if out=$(sha256sum 2>/dev/null); then
      set -- $out
      HEX="${1:-}"
    fi
  fi
  if [ -z "$HEX" ] && command -v node >/dev/null 2>&1; then
    HEX=$(node -e 'const c=require("crypto"),f=require("fs");process.stdout.write(c.createHash("sha256").update(f.readFileSync(0)).digest("hex"))' 2>/dev/null || true)
  fi
  if [ -z "$HEX" ] && command -v python3 >/dev/null 2>&1; then
    HEX=$(PATH="$PATH:/usr/bin:/bin" python3 -I -S -c 'import hashlib,sys;sys.stdout.write(hashlib.sha256(sys.stdin.buffer.read()).hexdigest())' 2>/dev/null || true)
  fi
  case "$HEX" in
    ''|*[!0-9a-f]*) return 1 ;;
  esac
  [ "${#HEX}" -eq 64 ] || return 1
  printf '%s' "$HEX"
}

parse_event() {
  EVENT_OK="bad"
  FIRST_STOP="cont"
  SESSION_ID=""
  if [ -t 0 ]; then
    return 0
  fi
  STOP_INPUT=""
  if ! STOP_INPUT=$(/bin/cat 2>/dev/null); then
    return 0
  fi
  PARSED=""
  if command -v node >/dev/null 2>&1; then
    PARSED=$(printf '%s' "$STOP_INPUT" | node -e '
const fs = require("fs");
const provider = process.argv[1];
const raw = fs.readFileSync(0, "utf8");
let data;
try {
  data = JSON.parse(raw);
} catch (error) {
  if (!(error instanceof SyntaxError)) throw error;
  console.log("bad\ncont\n");
  process.exit(0);
}
if (!data || typeof data !== "object" || Array.isArray(data)) {
  console.log("bad\ncont\n");
  process.exit(0);
}
const id = provider === "agy" ? data.conversationId : data.session_id;
if (typeof id !== "string" || id.trim() === "" || /[\r\n\0]/.test(id)) {
  console.log("bad\ncont\n");
  process.exit(0);
}
let first = false;
if (provider === "agy") {
  first = typeof data.executionNum === "number" && Number.isInteger(data.executionNum) && data.executionNum === 0;
} else {
  first = data.stop_hook_active === false;
}
console.log(`ok\n${first ? "first" : "cont"}\n${id}`);
' "$ADAPTER" 2>/dev/null || true)
  fi
  if [ -z "$PARSED" ] && command -v python3 >/dev/null 2>&1; then
    PARSED=$(printf '%s' "$STOP_INPUT" | PATH="$PATH:/usr/bin:/bin" python3 -I -S -c '
import json, sys
provider = sys.argv[1]
raw = sys.stdin.buffer.read()
try:
    data = json.loads(raw)
except (ValueError, UnicodeDecodeError):
    print("bad\ncont\n", end="")
    sys.exit(0)
if not isinstance(data, dict):
    print("bad\ncont\n", end="")
    sys.exit(0)
sid = data.get("conversationId" if provider == "agy" else "session_id")
if not isinstance(sid, str) or sid.strip() == "" or any(c in sid for c in "\r\n\0"):
    print("bad\ncont\n", end="")
    sys.exit(0)
if provider == "agy":
    ex = data.get("executionNum")
    first = isinstance(ex, int) and not isinstance(ex, bool) and ex == 0
else:
    first = data.get("stop_hook_active") is False
state = "first" if first else "cont"
print(f"ok\n{state}\n{sid}")
' "$ADAPTER" 2>/dev/null || true)
  fi
  [ -n "$PARSED" ] || return 0
  if ! {
    IFS= read -r EVENT_OK &&
    IFS= read -r FIRST_STOP &&
    IFS= read -r SESSION_ID
  } <<EOF
$PARSED
EOF
  then
    EVENT_OK="bad"
    FIRST_STOP="cont"
    SESSION_ID=""
    return 0
  fi
  case "$EVENT_OK" in
    ok) ;;
    *) EVENT_OK="bad"; FIRST_STOP="cont"; SESSION_ID=""; return 0 ;;
  esac
  case "$FIRST_STOP" in
    first|cont) ;;
    *) EVENT_OK="bad"; FIRST_STOP="cont"; SESSION_ID=""; return 0 ;;
  esac
  if [ -z "$SESSION_ID" ]; then
    EVENT_OK="bad"
    FIRST_STOP="cont"
  fi
}

resolve_git_dir() {
  if [ -d "$REPO_ROOT/.git" ]; then
    GIT_DIR_ABS="$REPO_ROOT/.git"
    return 0
  fi
  if [ -f "$REPO_ROOT/.git" ] && IFS= read -r gitdir_line < "$REPO_ROOT/.git"; then
    case "$gitdir_line" in
      "gitdir: "*)
        GIT_DIR_RAW="${gitdir_line#gitdir: }"
        case "$GIT_DIR_RAW" in
          /*) GIT_DIR_ABS="$GIT_DIR_RAW" ;;
          *) GIT_DIR_ABS="$REPO_ROOT/$GIT_DIR_RAW" ;;
        esac
        [ -d "$GIT_DIR_ABS" ] && return 0
        ;;
    esac
  fi
  GIT_DIR_RAW=$(git -C "$REPO_ROOT" rev-parse --git-dir 2>/dev/null) || return 1
  [ -n "$GIT_DIR_RAW" ] || return 1
  case "$GIT_DIR_RAW" in
    /*) GIT_DIR_ABS="$GIT_DIR_RAW" ;;
    *) GIT_DIR_ABS="$REPO_ROOT/$GIT_DIR_RAW" ;;
  esac
}

has_any_state_file() {
  resolve_git_dir || return 1
  sdir="$GIT_DIR_ABS/af-dev-stop-hook"
  [ -d "$sdir" ] || return 1
  for sf in "$sdir/${PROVIDER}-"*.state; do
    [ -e "$sf" ] && return 0
  done
  return 1
}

resolve_state_paths() {
  resolve_git_dir || return 1
  STATE_KEY=$(printf '%s\0%s' "$PROVIDER" "$SESSION_ID" | hash_stdin) || return 1
  STATE_DIR="$GIT_DIR_ABS/af-dev-stop-hook"
  STATE_FILE="$STATE_DIR/${PROVIDER}-${STATE_KEY}.state"
  LOG_FILE="$STATE_DIR/last-${PROVIDER}-${STATE_KEY}.log"
}

read_state() {
  PREV_COUNT=0
  PREV_STATE=""
  PREV_REASON=""
  STATE_CORRUPT=0
  [ -e "$1" ] || return 0
  if [ ! -f "$1" ] || [ ! -r "$1" ]; then
    STATE_CORRUPT=1
    return 0
  fi
  if ! {
    IFS= read -r PREV_COUNT &&
    IFS= read -r PREV_STATE &&
    IFS= read -r PREV_REASON
  } < "$1"; then
    STATE_CORRUPT=1
    return 0
  fi
  case "$PREV_COUNT" in
    ''|*[!0-9]*) STATE_CORRUPT=1; return 0 ;;
  esac
  if [ "${#PREV_COUNT}" -gt 7 ]; then
    STATE_CORRUPT=1
    return 0
  fi
  case "$PREV_STATE" in
    ''|*[!0-9a-f]*) STATE_CORRUPT=1; return 0 ;;
  esac
  case "$PREV_REASON" in
    ''|*[!0-9a-f]*) STATE_CORRUPT=1; return 0 ;;
  esac
  if [ "${#PREV_STATE}" -ne 64 ] || [ "${#PREV_REASON}" -ne 64 ]; then
    STATE_CORRUPT=1
    return 0
  fi
}

hash_untracked_files() {
  untracked_list=$(git -C "$REPO_ROOT" -c core.quotepath=false ls-files --others --exclude-standard 2>/dev/null || true)
  [ -n "$untracked_list" ] || return 0
  printf '%s\n' "$untracked_list"
  if ! printf '%s\n' "$untracked_list" | git -C "$REPO_ROOT" hash-object --stdin-paths 2>/dev/null; then
    printf '%s\n' "$untracked_list" | while IFS= read -r rel; do
      [ -n "$rel" ] || continue
      git -C "$REPO_ROOT" hash-object -- "$rel" 2>/dev/null || printf '%s\n' 'unreadable'
    done
  fi
}

compute_state_hash() {
  HEAD_SHA=$(git -C "$REPO_ROOT" rev-parse --verify HEAD 2>/dev/null || printf '%s' 'no-head')
  {
    printf '%s\0' "$HEAD_SHA"
    git -C "$REPO_ROOT" status --porcelain=v1 -z 2>/dev/null || true
    printf '\0'
    git -C "$REPO_ROOT" diff --cached --binary 2>/dev/null || true
    printf '\0'
    git -C "$REPO_ROOT" diff --binary 2>/dev/null || true
    printf '\0'
    hash_untracked_files
  } | hash_stdin
}

first_diag_line() {
  FOUND=""
  DIAG_SRC="${2:-$DIAG_TMP}"
  TAB=$(printf '\t')
  CR=$(printf '\r')
  if [ -n "$DIAG_SRC" ] && [ -r "$DIAG_SRC" ]; then
    while IFS= read -r line; do
      case "$line" in
        *[!" $TAB$CR"]*)
          FOUND="$line"
          break
          ;;
      esac
    done < "$DIAG_SRC"
  fi
  if [ -z "$FOUND" ]; then
    FOUND="$1"
  fi
  if [ "${#FOUND}" -gt 200 ]; then
    FOUND=$(printf '%.200s' "$FOUND")
  fi
  printf '%s' "$FOUND"
}

BLOCKED=0
UNFIXABLE=0
UNFIXABLE_MSG=""
REASON_CODES=""
REASON_FALLBACK=""
RERUN_CMD=""

add_reason() {
  code="$1"
  summary="$2"
  cmd="$3"
  BLOCKED=1
  if [ -z "$REASON_CODES" ]; then
    REASON_CODES="$code"
    REASON_FALLBACK="$summary"
    RERUN_CMD="$cmd"
  else
    REASON_CODES="${REASON_CODES},$code"
    REASON_FALLBACK="${REASON_FALLBACK}; $summary"
    RERUN_CMD="${RERUN_CMD}; $cmd"
  fi
}

mark_unfixable() {
  UNFIXABLE=1
  if [ -z "$UNFIXABLE_MSG" ]; then
    UNFIXABLE_MSG="$1"
  else
    UNFIXABLE_MSG="${UNFIXABLE_MSG}; $1"
  fi
}

pick_newest_exec() {
  cache_dir="$1"
  [ -d "$cache_dir" ] || return 1
  set -- "$cache_dir"/af-adr-lint-*
  [ -e "$1" ] || [ -L "$1" ] || return 1
  if [ "$#" -eq 1 ]; then
    [ -f "$1" ] && [ -x "$1" ] || return 1
    printf '%s' "$1"
    return 0
  fi
  best=$(
    ls -1t -- "$@" 2>/dev/null | while IFS= read -r cand; do
      if [ -f "$cand" ] && [ -x "$cand" ]; then
        printf '%s\n' "$cand"
        break
      fi
    done
  )
  [ -n "$best" ] || return 1
  printf '%s' "$best"
}

resolve_af_adr_lint_bin() {
  LINT_BIN=""
  LINT_BIN_STATE="missing"
  if [ -n "${AF_ADR_LINT_BIN+x}" ] && [ -n "$AF_ADR_LINT_BIN" ]; then
    if [ -f "$AF_ADR_LINT_BIN" ] && [ -x "$AF_ADR_LINT_BIN" ]; then
      LINT_BIN="$AF_ADR_LINT_BIN"
      LINT_BIN_STATE="found"
      return 0
    fi
    LINT_BIN_STATE="missing_explicit"
    return 1
  fi
  if [ -n "${XDG_CACHE_HOME:-}" ]; then
    cache_base="$XDG_CACHE_HOME"
  elif [ -n "${HOME:-}" ]; then
    cache_base="$HOME/.cache"
  else
    cache_base=""
  fi
  if [ -n "$cache_base" ]; then
    if cand=$(pick_newest_exec "$cache_base/agentflow-desk/af-adr-lint/bin") && [ -n "$cand" ]; then
      LINT_BIN="$cand"
      LINT_BIN_STATE="found"
      return 0
    fi
  fi
  if [ -n "${CARGO_TARGET_DIR:-}" ]; then
    if cand=$(pick_newest_exec "$CARGO_TARGET_DIR/af-adr-lint-cache/bin") && [ -n "$cand" ]; then
      LINT_BIN="$cand"
      LINT_BIN_STATE="found"
      return 0
    fi
  fi
  if [ -n "$cache_base" ]; then
    if cand=$(pick_newest_exec "$cache_base/af-desk-lint-target/.af-adr-lint-cache/bin") && [ -n "$cand" ]; then
      LINT_BIN="$cand"
      LINT_BIN_STATE="found"
      return 0
    fi
  fi
  for target_dir in "${CARGO_TARGET_DIR:-}" "$REPO_ROOT/server-rs/target"; do
    [ -n "$target_dir" ] || continue
    for profile in release debug; do
      cand="$target_dir/$profile/af-adr-lint"
      if [ -f "$cand" ] && [ -x "$cand" ]; then
        LINT_BIN="$cand"
        LINT_BIN_STATE="found"
        return 0
      fi
    done
  done
  return 1
}

is_lint_bin_stale() {
  lint_bin="$1"
  src_dir="$REPO_ROOT/server-rs/crates/af-adr-lint/src"
  [ -d "$src_dir" ] || return 1
  newer=$(find "$src_dir" -type f -newer "$lint_bin" 2>/dev/null | head -n 1 || true)
  [ -n "$newer" ]
}

run_legacy_staged_lint() {
  LINTER="$REPO_ROOT/tools/lint-diff.sh"
  if ! STAGED=$(git -C "$REPO_ROOT" diff --cached --name-only 2>>"$DIAG_TMP"); then
    mark_unfixable "cannot read staged files; staged lint did not run"
  elif [ -n "$STAGED" ]; then
    if [ ! -f "$LINTER" ] || [ ! -r "$LINTER" ]; then
      mark_unfixable "tools/lint-diff.sh is missing or unreadable; staged lint did not run"
    elif ! sh "$LINTER" --repo-root "$REPO_ROOT" --staged </dev/null >>"$DIAG_TMP" 2>&1; then
      printf '%s\n' "dev-stop-hook: staged lint-diff reported violations; fix them and run 'sh tools/lint-diff.sh --staged'." >>"$DIAG_TMP"
      add_reason "staged_lint" "staged lint-diff reported violations" "sh tools/lint-diff.sh --staged"
    fi
  fi
}

run_fast_diff_lint() {
  if [ "${AFDESK_B_OFF:-0}" = "1" ] || [ "${AF_STOP_HOOK_FAST_OFF:-0}" = "1" ] || [ "${AF_STOP_HOOK_STRICT_LINT:-0}" = "1" ]; then
    run_legacy_staged_lint
    return 0
  fi
  if [ -z "${AF_ADR_LINT_BIN:-}" ] && [ ! -d "$REPO_ROOT/server-rs/crates/af-adr-lint/src" ]; then
    run_legacy_staged_lint
    return 0
  fi
  if ! resolve_af_adr_lint_bin; then
    if [ "$LINT_BIN_STATE" = "missing_explicit" ]; then
      echo "dev-stop-hook: advisory: AF_ADR_LINT_BIN ($AF_ADR_LINT_BIN) is missing or not executable; skipping fast lint. Run 'sh tools/lint-diff.sh --staged' before commit." >&2
      return 0
    fi
    echo "dev-stop-hook: advisory: no cached af-adr-lint binary found; skipping fast lint. Run 'sh tools/lint-diff.sh --staged' before commit." >&2
    return 0
  fi
  if is_lint_bin_stale "$LINT_BIN"; then
    echo "dev-stop-hook: advisory: cached af-adr-lint ($LINT_BIN) is older than server-rs/crates/af-adr-lint/src; skipping fast lint. Run 'sh tools/lint-diff.sh --staged' before commit." >&2
    return 0
  fi
  if command -v mktemp >/dev/null 2>&1; then
    DIFF_TMP=$(mktemp "${TMPDIR:-/tmp}/af-stop-diff.XXXXXX" 2>/dev/null || true)
  fi
  if [ -z "$DIFF_TMP" ]; then
    DIFF_TMP="${TMPDIR:-/tmp}/af-stop-diff.$$"
    : > "$DIFF_TMP" 2>/dev/null || true
  fi
  if ! git -C "$REPO_ROOT" -c core.quotepath=false diff --unified=3 --no-ext-diff --no-color HEAD >"$DIFF_TMP" 2>/dev/null; then
    if ! git -C "$REPO_ROOT" rev-parse --verify HEAD >/dev/null 2>&1; then
      if ! git -C "$REPO_ROOT" -c core.quotepath=false diff --unified=3 --no-ext-diff --no-color --cached >"$DIFF_TMP" 2>>"$DIAG_TMP"; then
        mark_unfixable "cannot read staged diff; fast lint did not run"
        rm -f "$DIFF_TMP" 2>/dev/null || true
        DIFF_TMP=""
        return 0
      fi
    else
      mark_unfixable "cannot read working tree diff; fast lint did not run"
      rm -f "$DIFF_TMP" 2>/dev/null || true
      DIFF_TMP=""
      return 0
    fi
  fi
  if [ -s "$DIFF_TMP" ]; then
    if ! "$LINT_BIN" --repo-root "$REPO_ROOT" --diff-file "$DIFF_TMP" </dev/null >>"$DIAG_TMP" 2>&1; then
      printf '%s\n' "dev-stop-hook: staged/unstaged lint-diff reported violations; fix them and run 'sh tools/lint-diff.sh --staged'." >>"$DIAG_TMP"
      add_reason "staged_lint" "staged/unstaged lint-diff reported violations" "sh tools/lint-diff.sh --staged"
    fi
  fi
  rm -f "$DIFF_TMP" 2>/dev/null || true
  DIFF_TMP=""
}

if [ "${AF_DESK_DEV_HOOKS:-0}" = "1" ]; then
  if ! PORCELAIN=$(git -C "$REPO_ROOT" status --porcelain 2>>"$DIAG_TMP"); then
    mark_unfixable "cannot read the working tree status"
  elif [ -n "$PORCELAIN" ]; then
    run_fast_diff_lint
    CHECKED=""
    for area in server-rs app experiments/desk-gpui mobile; do
      if printf '%s\n' "$PORCELAIN" | grep -q -E "^.. (\"?${area}/|.* -> \"?${area}/)" && [ -f "$REPO_ROOT/$area/AGENTS.md" ]; then
        if [ -z "$CHECKED" ]; then
          CHECKED="$area/AGENTS.md"
        else
          CHECKED="$CHECKED, $area/AGENTS.md"
        fi
      fi
    done
    if [ -n "$CHECKED" ]; then
      echo "dev-stop-hook: advisory: working tree touched scoped areas; verify instructions/commands in: $CHECKED" >&2
    fi
  fi
fi

if [ "$MANAGED" -eq 1 ]; then
  COMPLETE_SH="$SCRIPT_DIR/local-verification/complete.sh"
  if [ ! -f "$COMPLETE_SH" ] || [ ! -r "$COMPLETE_SH" ]; then
    mark_unfixable "tools/local-verification/complete.sh is missing or unreadable"
  else
    if command -v mktemp >/dev/null 2>&1; then
      COMPLETE_TMP=$(mktemp "${TMPDIR:-/tmp}/af-stop-complete.XXXXXX" 2>/dev/null || true)
    fi
    if [ -z "$COMPLETE_TMP" ]; then
      COMPLETE_TMP="${TMPDIR:-/tmp}/af-stop-complete.$$"
      : > "$COMPLETE_TMP" 2>/dev/null || true
    fi
    COMPLETE_RC=0
    (cd "$REPO_ROOT" && sh "$COMPLETE_SH" "$PROVIDER") </dev/null >/dev/null 2>"$COMPLETE_TMP" || COMPLETE_RC=$?
    if [ -r "$COMPLETE_TMP" ]; then
      /bin/cat "$COMPLETE_TMP" >>"$DIAG_TMP" 2>/dev/null || true
    fi
    case "$COMPLETE_RC" in
      0) ;;
      3)
        DETAIL=$(first_diag_line "managed verification cannot be fixed in this session" "$COMPLETE_TMP")
        mark_unfixable "$DETAIL"
        ;;
      *)
        add_reason "managed_unverified" "managed task is not verified" "sh tools/local-verification/complete.sh $PROVIDER"
        ;;
    esac
    rm -f "$COMPLETE_TMP" 2>/dev/null || true
    COMPLETE_TMP=""
  fi
fi

if [ "$UNFIXABLE" -eq 1 ]; then
  emit_release "$UNFIXABLE_MSG"
fi

if [ "$BLOCKED" -eq 0 ]; then
  if has_any_state_file; then
    parse_event
    if [ "$EVENT_OK" = "ok" ] && resolve_state_paths 2>/dev/null; then
      rm -f "$STATE_FILE" 2>/dev/null || true
    fi
  fi
  emit_pass
fi

if [ "$STRICT_MODE" -eq 1 ] && [ "$ADAPTER" != "agy" ]; then
  if [ -n "$DIAG_TMP" ] && [ -r "$DIAG_TMP" ]; then
    /bin/cat "$DIAG_TMP" >&2 2>/dev/null || true
  fi
  printf 'Verification blocked. See diagnostics.\n'
  printf 'dev-stop-hook: %s\n' "$REASON_FALLBACK" >&2
  exit 2
fi

parse_event
if [ "$EVENT_OK" != "ok" ]; then
  if [ -n "$DIAG_TMP" ] && [ -r "$DIAG_TMP" ]; then
    /bin/cat "$DIAG_TMP" >&2 2>/dev/null || true
  fi
  emit_release "could not read a valid Stop event and session id"
fi

if ! resolve_state_paths; then
  emit_release "could not resolve counter path under git-dir"
fi

if ! mkdir -p "$STATE_DIR" 2>/dev/null; then
  emit_release "could not create counter directory under git-dir"
fi

if [ "$FIRST_STOP" = "first" ]; then
  rm -f "$STATE_FILE" 2>/dev/null || true
fi

read_state "$STATE_FILE"
if [ "$STATE_CORRUPT" -eq 1 ]; then
  emit_release "stop-hook counter file is corrupted"
fi

STATE_HASH=$(compute_state_hash) || emit_release "could not compute workspace state hash"
REASON_HASH=$({
  printf '%s\n' "$REASON_CODES"
  if [ -n "$DIAG_TMP" ] && [ -r "$DIAG_TMP" ]; then
    /bin/cat "$DIAG_TMP" 2>/dev/null || true
  fi
} | hash_stdin) || emit_release "could not compute failure reason hash"

if [ "$PREV_COUNT" -ge 1 ] && [ "$PREV_STATE" = "$STATE_HASH" ] && [ "$PREV_REASON" = "$REASON_HASH" ]; then
  emit_release "same HEAD, index/worktree state, and failure reason repeated"
fi

NEXT_COUNT=$((PREV_COUNT + 1))
if [ "$NEXT_COUNT" -gt "$MAX_BLOCKS" ]; then
  emit_release "still failing after $MAX_BLOCKS blocked stops"
fi

TMP_STATE="${STATE_FILE}.tmp.$$"
if ! printf '%s\n%s\n%s\n' "$NEXT_COUNT" "$STATE_HASH" "$REASON_HASH" > "$TMP_STATE" 2>/dev/null; then
  rm -f "$TMP_STATE" 2>/dev/null || true
  emit_release "could not write stop-hook counter file"
fi
if ! mv "$TMP_STATE" "$STATE_FILE" 2>/dev/null; then
  rm -f "$TMP_STATE" 2>/dev/null || true
  emit_release "could not update stop-hook counter file"
fi

SAVED_LOG="$LOG_FILE"
if ! { [ -n "$DIAG_TMP" ] && [ -r "$DIAG_TMP" ] && /bin/cat "$DIAG_TMP" > "$LOG_FILE" 2>/dev/null; }; then
  SAVED_LOG="$DIAG_TMP"
fi

SUMMARY=$(first_diag_line "$REASON_FALLBACK")
if [ "$SUMMARY" = "$REASON_FALLBACK" ]; then
  BODY="$SUMMARY"
else
  BODY="$REASON_FALLBACK: $SUMMARY"
fi
BLOCK_MSG="dev-stop-hook: $BODY ($NEXT_COUNT/$MAX_BLOCKS). Re-run: $RERUN_CMD. Full log: $SAVED_LOG"
emit_block "$NEXT_COUNT" "$BLOCK_MSG"
