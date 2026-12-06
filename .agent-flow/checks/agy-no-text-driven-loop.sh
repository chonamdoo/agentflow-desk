#!/bin/sh
set -eu
export LC_ALL=C

script_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
lib_dir="$script_dir/lib"

mode="callsite"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode)
      if [ "$#" -lt 2 ]; then
        echo "agy-no-text-driven-loop.sh: --mode requires an argument" >&2
        exit 2
      fi
      mode="$2"
      shift 2
      ;;
    *)
      break
      ;;
  esac
done

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-agy-no-text-driven-loop}"

cd "$target"

if [ ! -d "server-rs/crates" ]; then
  echo "agy-no-text-driven-loop.sh: missing server-rs/crates under $target" >&2
  exit 2
fi

rs_files="$(find server-rs/crates -type f -name '*.rs')"
if [ -z "$rs_files" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

printf '%s\n' "$rs_files" \
  | LC_ALL=C sort \
  | awk -v rule="$rule_id" -v mode="$mode" -f "$lib_dir/rust-lex.awk" -f "$lib_dir/agy-no-text-driven-loop.awk"
