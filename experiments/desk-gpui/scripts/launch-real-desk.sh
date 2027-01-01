#!/usr/bin/env sh
set -eu

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd -P)"
ROOT_DIR="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd -P)"
REPO_ROOT="$(CDPATH= cd -- "$ROOT_DIR/../.." && pwd -P)"
MANIFEST="$ROOT_DIR/Cargo.toml"
SERVER_MANIFEST="$REPO_ROOT/server-rs/Cargo.toml"
BIN="$ROOT_DIR/target/release/desk-gpui"
SERVER_RELEASE_BIN="$REPO_ROOT/server-rs/target/release/af-desk-server"
SERVER_DEBUG_BIN="$REPO_ROOT/server-rs/target/debug/af-desk-server"

PRIMARY_LOCAL_PORT="4317"

normalize_path() {
  raw_path="$1"
  case "$raw_path" in
    /*) abs_path="$raw_path" ;;
    *) abs_path="$PWD/$raw_path" ;;
  esac
  while [ "$abs_path" != "/" ]; do
    case "$abs_path" in
      */) abs_path="${abs_path%/}" ;;
      *) break ;;
    esac
  done
  cur="$abs_path"
  tail=""
  while [ ! -d "$cur" ] && [ "$cur" != "/" ]; do
    seg="$(basename -- "$cur")"
    parent="$(dirname -- "$cur")"
    if [ "$parent" = "$cur" ]; then
      break
    fi
    if [ "$seg" != "." ]; then
      if [ -n "$tail" ]; then
        tail="$seg/$tail"
      else
        tail="$seg"
      fi
    fi
    cur="$parent"
  done
  if [ -d "$cur" ]; then
    cur="$(CDPATH= cd -- "$cur" 2>/dev/null && pwd -P || printf '%s' "$cur")"
  fi
  if [ -n "$tail" ]; then
    if [ "$cur" = "/" ]; then
      abs_path="/$tail"
    else
      abs_path="$cur/$tail"
    fi
  else
    abs_path="$cur"
  fi
  printf '%s' "$abs_path"
}

is_linked_worktree_root() {
  dot_git="$1/.git"
  if [ ! -f "$dot_git" ]; then
    return 1
  fi
  first_line="$(head -n 1 "$dot_git" 2>/dev/null || true)"
  case "$first_line" in
    gitdir:*) ;;
    *) return 1 ;;
  esac
  gitdir_path="$(printf '%s' "${first_line#gitdir:}" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//' | tr '\\' '/')"
  while [ "$gitdir_path" != "/" ]; do
    case "$gitdir_path" in
      */) gitdir_path="${gitdir_path%/}" ;;
      *) break ;;
    esac
  done
  after_git="$gitdir_path"
  case "$gitdir_path" in
    */.git/*) after_git="${gitdir_path##*/.git/}" ;;
    .git/*) after_git="${gitdir_path#.git/}" ;;
  esac
  case "/$after_git/" in
    */modules/*) return 1 ;;
  esac
  case "$gitdir_path" in
    */worktrees/*)
      wt_leaf="${gitdir_path##*/worktrees/}"
      case "$wt_leaf" in
        ''|.|..|*/*) return 1 ;;
        *) return 0 ;;
      esac
      ;;
  esac
  return 1
}

is_primary_data_dir() {
  candidate="$(normalize_path "$1")"
  if [ -z "${HOME:-}" ]; then
    return 1
  fi
  home_norm="$(normalize_path "$HOME")"
  primary_af="$home_norm/.agentflow-desk"
  primary_legacy="$home_norm/.codeden"
  case "$candidate" in
    "$primary_af"|"$primary_af"/*|"$primary_legacy"|"$primary_legacy"/*)
      return 0
      ;;
  esac
  return 1
}

is_isolated_port() {
  port_val="$1"
  case "$port_val" in
    ''|*[!0-9]*) return 1 ;;
  esac
  if [ "${#port_val}" -gt 5 ]; then
    return 1
  fi
  if [ "$port_val" -gt 65535 ]; then
    return 1
  fi
  if [ "$port_val" -eq "$PRIMARY_LOCAL_PORT" ]; then
    return 1
  fi
  return 0
}

sanitize_slug() {
  cleaned="$(printf '%s' "$1" | LC_ALL=C tr -cs 'A-Za-z0-9_-' '-' | sed 's/^-*//;s/-*$//' | LC_ALL=C cut -c1-48)"
  if [ -z "$cleaned" ]; then
    cleaned="worktree"
  fi
  printf '%s' "$cleaned"
}

derive_worktree_data_dir() {
  wt_name="$1"
  repo_path="$2"
  if [ -n "$wt_name" ]; then
    slug="$(sanitize_slug "$wt_name")"
  else
    base_slug="$(sanitize_slug "$(basename -- "$repo_path")")"
    hash_num="$(printf '%s' "$repo_path" | cksum | awk '{print $1}')"
    hash_hex="$(printf '%08x' "$hash_num")"
    slug="${base_slug}-${hash_hex}"
  fi
  tmp_base="${TMPDIR:-/tmp}"
  while [ "$tmp_base" != "/" ]; do
    case "$tmp_base" in
      */) tmp_base="${tmp_base%/}" ;;
      *) break ;;
    esac
  done
  printf '%s/agentflow-desk-worktrees/%s' "$tmp_base" "$slug"
}

refuse_unisolated_worktree() {
  reason="$1"
  printf 'refused: %s\n' "$reason" >&2
  printf '  Run with isolated worktree mode:\n' >&2
  printf '    sh experiments/desk-gpui/scripts/launch-real-desk.sh --worktree\n' >&2
  printf '  Or pass explicit isolated --data-dir and --port (not ~/.agentflow-desk or port %s):\n' "$PRIMARY_LOCAL_PORT" >&2
  printf '    sh experiments/desk-gpui/scripts/launch-real-desk.sh --data-dir /tmp/afdesk-wt --port 0\n' >&2
  exit 2
}

DRY_RUN=0
BUILD_PROFILE="release"
WORKTREE_MODE=0
WORKTREE_NAME=""
EXPLICIT_DATA_DIR=""
EXPLICIT_PORT=""
REMOTE_MODE=0

remaining=$#
while [ "$remaining" -gt 0 ]; do
  arg="$1"
  shift
  remaining=$((remaining - 1))
  case "$arg" in
    --)
      set -- "$@" --
      while [ "$remaining" -gt 0 ]; do
        set -- "$@" "$1"
        shift
        remaining=$((remaining - 1))
      done
      ;;
    --dry-run)
      DRY_RUN=1
      ;;
    --debug)
      BUILD_PROFILE="debug"
      ;;
    --release)
      BUILD_PROFILE="release"
      ;;
    --worktree)
      WORKTREE_MODE=1
      if [ "$remaining" -gt 0 ]; then
        case "$1" in
          -*) ;;
          *)
            WORKTREE_NAME="$1"
            shift
            remaining=$((remaining - 1))
            ;;
        esac
      fi
      ;;
    --worktree=*)
      WORKTREE_MODE=1
      WORKTREE_NAME="${arg#--worktree=}"
      ;;
    --data-dir|--home)
      if [ "$remaining" -eq 0 ]; then
        printf 'refused: %s requires a directory path\n' "$arg" >&2
        exit 2
      fi
      EXPLICIT_DATA_DIR="$1"
      shift
      remaining=$((remaining - 1))
      ;;
    --data-dir=*)
      EXPLICIT_DATA_DIR="${arg#--data-dir=}"
      ;;
    --home=*)
      EXPLICIT_DATA_DIR="${arg#--home=}"
      ;;
    --port)
      if [ "$remaining" -eq 0 ]; then
        printf 'refused: --port requires a port number\n' >&2
        exit 2
      fi
      EXPLICIT_PORT="$1"
      shift
      remaining=$((remaining - 1))
      ;;
    --port=*)
      EXPLICIT_PORT="${arg#--port=}"
      ;;
    --remote|--remote-ssh)
      if [ "$remaining" -eq 0 ] || [ -z "$1" ]; then
        printf 'refused: %s requires a non-empty remote target\n' "$arg" >&2
        exit 2
      fi
      REMOTE_MODE=1
      set -- "$@" "$arg" "$1"
      shift
      remaining=$((remaining - 1))
      ;;
    --remote=*|--remote-ssh=*)
      remote_val="${arg#*=}"
      if [ -z "$remote_val" ]; then
        printf 'refused: %s requires a non-empty remote target\n' "${arg%%=*}" >&2
        exit 2
      fi
      REMOTE_MODE=1
      set -- "$@" "$arg"
      ;;
    *)
      set -- "$@" "$arg"
      ;;
  esac
done

IS_LINKED_WORKTREE=0
if is_linked_worktree_root "$REPO_ROOT"; then
  IS_LINKED_WORKTREE=1
fi

case "${AFDESK_WORKTREE_ISOLATED:-0}" in
  1|true|TRUE|yes|YES)
    if [ "$REMOTE_MODE" -eq 0 ]; then
      WORKTREE_MODE=1
    fi
    ;;
esac

EFFECTIVE_DATA_DIR="$EXPLICIT_DATA_DIR"
EFFECTIVE_PORT="$EXPLICIT_PORT"
ISOLATED=0

if [ "$REMOTE_MODE" -eq 1 ]; then
  if [ -n "$EFFECTIVE_PORT" ]; then
    set -- --port "$EFFECTIVE_PORT" "$@"
  fi
  if [ -n "$EFFECTIVE_DATA_DIR" ]; then
    set -- --data-dir "$EFFECTIVE_DATA_DIR" "$@"
  fi
elif [ "$WORKTREE_MODE" -eq 1 ]; then
  if [ -n "$EFFECTIVE_DATA_DIR" ]; then
    if is_primary_data_dir "$EFFECTIVE_DATA_DIR"; then
      refuse_unisolated_worktree "--worktree cannot target the primary Nara data directory ($EFFECTIVE_DATA_DIR)"
    fi
  else
    EFFECTIVE_DATA_DIR="$(derive_worktree_data_dir "$WORKTREE_NAME" "$REPO_ROOT")"
  fi
  if [ -n "$EFFECTIVE_PORT" ]; then
    if ! is_isolated_port "$EFFECTIVE_PORT"; then
      refuse_unisolated_worktree "--worktree requires an isolated --port (0 or != $PRIMARY_LOCAL_PORT), got '$EFFECTIVE_PORT'"
    fi
  else
    EFFECTIVE_PORT="0"
  fi
  ISOLATED=1
  set -- --data-dir "$EFFECTIVE_DATA_DIR" --port "$EFFECTIVE_PORT" "$@"
elif [ "$IS_LINKED_WORKTREE" -eq 1 ]; then
  if [ -z "$EFFECTIVE_DATA_DIR" ] || [ -z "$EFFECTIVE_PORT" ]; then
    refuse_unisolated_worktree "unisolated local Nara launch from linked git worktree ($REPO_ROOT)"
  fi
  if is_primary_data_dir "$EFFECTIVE_DATA_DIR"; then
    refuse_unisolated_worktree "linked git worktree launch cannot target primary Nara data directory ($EFFECTIVE_DATA_DIR)"
  fi
  if ! is_isolated_port "$EFFECTIVE_PORT"; then
    refuse_unisolated_worktree "linked git worktree launch requires an isolated --port (0 or != $PRIMARY_LOCAL_PORT), got '$EFFECTIVE_PORT'"
  fi
  ISOLATED=1
  set -- --data-dir "$EFFECTIVE_DATA_DIR" --port "$EFFECTIVE_PORT" "$@"
else
  if [ -n "$EFFECTIVE_PORT" ]; then
    set -- --port "$EFFECTIVE_PORT" "$@"
  fi
  if [ -n "$EFFECTIVE_DATA_DIR" ]; then
    set -- --data-dir "$EFFECTIVE_DATA_DIR" "$@"
  fi
fi

if [ "$BUILD_PROFILE" = "debug" ]; then
  BIN="$ROOT_DIR/target/debug/desk-gpui"
else
  BIN="$ROOT_DIR/target/release/desk-gpui"
fi

if [ "$DRY_RUN" -eq 1 ]; then
  printf 'dry-run: repo=%s linked_worktree=%s isolated=%s data_dir=%s port=%s profile=%s\n' \
    "$REPO_ROOT" "$IS_LINKED_WORKTREE" "$ISOLATED" "${EFFECTIVE_DATA_DIR:-default}" "${EFFECTIVE_PORT:-default}" "$BUILD_PROFILE"
  exit 0
fi

if [ ! -x "$BIN" ]; then
  if [ "$BUILD_PROFILE" = "debug" ]; then
    python3 "$REPO_ROOT/tools/dev-check.py" --wait 120 build --manifest-path "$MANIFEST"
  else
    python3 "$REPO_ROOT/tools/dev-check.py" --wait 120 build --release --manifest-path "$MANIFEST"
  fi
fi

if [ -z "${AFDESK_SERVER_BIN:-}" ] && [ -z "${AFDESK_RUST_SERVER_BIN:-}" ] && [ ! -x "$SERVER_RELEASE_BIN" ] && [ ! -x "$SERVER_DEBUG_BIN" ]; then
  if [ "$BUILD_PROFILE" = "debug" ]; then
    python3 "$REPO_ROOT/tools/dev-check.py" --parallel --wait 120 build --manifest-path "$SERVER_MANIFEST" --offline --locked -p af-desk-server --bin af-desk-server
  else
    python3 "$REPO_ROOT/tools/dev-check.py" --wait 120 build --release --manifest-path "$SERVER_MANIFEST" --offline --locked
  fi
fi

unset AFDESK_WORKTREE_ISOLATED
exec "$BIN" "$@"
