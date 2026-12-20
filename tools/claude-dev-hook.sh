#!/bin/sh
set -eu
unset GIT_DIR GIT_WORK_TREE GIT_IMPLICIT_WORK_TREE GIT_COMMON_DIR GIT_INDEX_FILE GIT_PREFIX GIT_NAMESPACE \
  GIT_OBJECT_DIRECTORY GIT_ALTERNATE_OBJECT_DIRECTORIES GIT_GRAFT_FILE GIT_SHALLOW_FILE \
  GIT_NO_REPLACE_OBJECTS GIT_REPLACE_REF_BASE GIT_CEILING_DIRECTORIES GIT_DISCOVERY_ACROSS_FILESYSTEM \
  GIT_CONFIG GIT_CONFIG_PARAMETERS GIT_CONFIG_COUNT GIT_CONFIG_GLOBAL GIT_CONFIG_SYSTEM GIT_CONFIG_NOSYSTEM GIT_EXEC_PATH

MANAGED=0
if [ -n "${AF_VERIFY_PR+x}" ] || [ -n "${AF_VERIFY_TASK+x}" ] || [ -n "${AF_VERIFY_PROJECT+x}" ]; then
  MANAGED=1
fi
case "${AF_VERIFY_REQUIRED-0}" in
  0) ;;
  *) MANAGED=1 ;;
esac

if [ "${AF_DESK_DEV_HOOKS:-0}" != "1" ] && [ "$MANAGED" -eq 0 ]; then
  exit 0
fi

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
deny_stop() {
  printf '%s\n' 'Verification blocked. See diagnostics.'
  exit 2
}

STRICT_MODE=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --repo-root)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "claude-dev-hook: --repo-root requires a path" >&2
        deny_stop
      fi
      REPO_ROOT=$(CDPATH= cd -- "$2" && pwd) || deny_stop
      shift 2
      ;;
    --strict)
      STRICT_MODE=1
      shift
      ;;
    -h|--help)
      echo "Usage: sh tools/claude-dev-hook.sh [--repo-root <path>] [--strict]"
      exit 0
      ;;
    *)
      echo "claude-dev-hook: unknown argument: $1" >&2
      deny_stop
      ;;
  esac
done

release_without_completion() {
  echo "claude-dev-hook: $1; releasing the session without completion. Report this work as unverified and hand it to the supervisor." >&2
  exit 1
}

BLOCKED=0
block() {
  echo "claude-dev-hook: $1" >&2
  BLOCKED=1
}

if [ "${AF_DESK_DEV_HOOKS:-0}" = "1" ]; then
  LINTER="$REPO_ROOT/tools/lint-diff.sh"
  if ! STAGED=$(git -C "$REPO_ROOT" diff --cached --name-only 2>/dev/null); then
    block "cannot read staged files; staged lint did not run."
  elif [ -n "$STAGED" ]; then
    if [ ! -f "$LINTER" ] || [ ! -r "$LINTER" ]; then
      block "tools/lint-diff.sh is missing or unreadable; staged lint did not run."
    elif ! sh "$LINTER" --repo-root "$REPO_ROOT" --staged </dev/null >&2; then
      block "staged lint-diff reported violations; fix them and run 'sh tools/lint-diff.sh --staged'."
    fi
  fi

  if ! PORCELAIN=$(git -C "$REPO_ROOT" status --porcelain); then
    block "cannot read the working tree status."
  elif [ -n "$PORCELAIN" ]; then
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
      echo "claude-dev-hook: advisory: working tree touched scoped areas; verify instructions/commands in: $CHECKED" >&2
    fi
  fi
fi

if [ "$MANAGED" -eq 1 ]; then
  if ! (cd "$REPO_ROOT" && sh "$SCRIPT_DIR/local-verification/complete.sh" claude) </dev/null >/dev/null; then
    block "this managed task is not verified. Fix the reason above, or report it as unverified and hand it to the supervisor. Do not start reviewers from this session."
  fi
fi

if [ "$BLOCKED" -eq 0 ]; then
  exit 0
fi
if [ "$STRICT_MODE" -eq 1 ] || [ -t 0 ]; then
  deny_stop
fi
REPEATED=0
if STOP_INPUT=$(/bin/cat); then
  if command -v node >/dev/null 2>&1; then
    printf "%s" "$STOP_INPUT" | node -e "
let data;
const raw = require(\"fs\").readFileSync(0,\"utf8\");
try { data = JSON.parse(raw); } catch (error) { if (!(error instanceof SyntaxError)) throw error; }
process.exitCode = data?.stop_hook_active === true ? 10 : 11;
" 2>/dev/null || REPEATED=$?
  fi
  if [ "$REPEATED" != 10 ] && [ "$REPEATED" != 11 ]; then
    REPEATED=0
    printf "%s" "$STOP_INPUT" | PATH="$PATH:/usr/bin:/bin" python3 -I -S -c "
import json,sys
raw = sys.stdin.buffer.read()
try:
    event = json.loads(raw)
except ValueError:
    event = None
sys.exit(10 if isinstance(event,dict) and event.get(\"stop_hook_active\") is True else 11)
" 2>/dev/null || REPEATED=$?
  fi
fi
case "$REPEATED" in
  10) release_without_completion "still failing after one blocked stop" ;;
  11) deny_stop ;;
  *) release_without_completion "could not read the Stop event" ;;
esac
