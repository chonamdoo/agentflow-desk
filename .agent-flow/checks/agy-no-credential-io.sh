#!/bin/sh
set -eu
export LC_ALL=C

script_dir="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
lib_dir="$script_dir/lib"

mode="fs"
while [ "$#" -gt 0 ]; do
  case "$1" in
    --mode)
      if [ "$#" -lt 2 ]; then
        echo "agy-no-credential-io.sh: --mode requires an argument" >&2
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
rule_id="${AF_ARCH_RULE_ID:-agy-no-credential-io}"

cd "$target"

if [ ! -d "server-rs/crates" ] && [ ! -f "server-rs/Cargo.toml" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

file_list=""
if [ -d "server-rs/crates" ]; then
  rs_files="$(find server-rs/crates -type f -name '*.rs')"
  if [ -n "$rs_files" ]; then
    file_list="$rs_files"
  fi
fi

if [ "$mode" = "keychain" ]; then
  if [ -f "server-rs/Cargo.toml" ]; then
    if [ -n "$file_list" ]; then
      file_list="${file_list}
server-rs/Cargo.toml"
    else
      file_list="server-rs/Cargo.toml"
    fi
  fi
  if [ -d "server-rs/crates" ]; then
    cargo_files="$(find server-rs/crates -type f -name 'Cargo.toml')"
    if [ -n "$cargo_files" ]; then
      if [ -n "$file_list" ]; then
        file_list="${file_list}
${cargo_files}"
      else
        file_list="$cargo_files"
      fi
    fi
  fi
fi

if [ -z "$file_list" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

printf '%s\n' "$file_list" \
  | LC_ALL=C sort \
  | awk -v rule="$rule_id" -v mode="$mode" -f "$lib_dir/rust-lex.awk" -f "$lib_dir/agy-no-credential-io.awk"
