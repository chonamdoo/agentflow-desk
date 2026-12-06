#!/bin/sh
set -eu
export LC_ALL=C
script_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
repo_root="${AF_ARCH_REPO_ROOT:-$(CDPATH= cd -- "$script_dir/../.." && pwd)}"
mode="launch-site"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode) [ "$#" -ge 2 ] || { echo "agy-argv-allowlist.sh: --mode requires an argument" >&2; exit 2; }; mode="$2"; shift 2 ;;
    -*) echo "agy-argv-allowlist.sh: unknown option '$1'" >&2; exit 2 ;;
    *) break ;;
  esac
done
case "$mode" in launch-site|subcommand|forbidden-flags) ;; *) echo "agy-argv-allowlist.sh: unknown --mode '$mode'" >&2; exit 2 ;; esac
target="${1:-.}"
set -- agy-check --group argv --mode "$mode"
[ -n "${AF_ARCH_RULE_ID:-}" ] && set -- "$@" --rule "$AF_ARCH_RULE_ID"
set -- "$@" "$target"
[ -n "${AF_ARCH_LINT_BIN:-}" ] && [ -x "$AF_ARCH_LINT_BIN" ] && exec "$AF_ARCH_LINT_BIN" "$@"
target_root="${CARGO_TARGET_DIR:-$repo_root/server-rs/target}"
for bin in "$target_root/debug/af-arch-lint" "$target_root/release/af-arch-lint"; do
  [ -x "$bin" ] && exec "$bin" "$@"
done
exec cargo run --quiet --locked --manifest-path "$repo_root/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint -- "$@"
