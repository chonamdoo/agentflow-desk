#!/bin/sh
set -eu

if [ "${AF_DESK_DEV_HOOKS:-0}" != "1" ]; then
  exit 0
fi

SCRIPT_DIR=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
REPO_ROOT=$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)
STRICT_MODE=0

while [ "$#" -gt 0 ]; do
  case "$1" in
    --repo-root)
      if [ "$#" -lt 2 ] || [ -z "$2" ]; then
        echo "claude-dev-hook: --repo-root requires a path" >&2
        exit 2
      fi
      REPO_ROOT=$(CDPATH= cd -- "$2" && pwd)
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
      exit 2
      ;;
  esac
done

LINT_STATUS=0
if [ -n "$(git -C "$REPO_ROOT" diff --cached --name-only 2>/dev/null || true)" ]; then
  if [ -f "$REPO_ROOT/tools/lint-diff.sh" ]; then
    if ! sh "$REPO_ROOT/tools/lint-diff.sh" --repo-root "$REPO_ROOT" --staged; then
      echo "claude-dev-hook: advisory: staged lint-diff reported violations; run 'sh tools/lint-diff.sh --staged' before committing." >&2
      LINT_STATUS=1
    fi
  fi
fi

PORCELAIN=$(git -C "$REPO_ROOT" status --porcelain 2>/dev/null || true)
if [ -n "$PORCELAIN" ]; then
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

if [ "$STRICT_MODE" -eq 1 ] && [ "$LINT_STATUS" -ne 0 ]; then
  exit 1
fi

exit 0
