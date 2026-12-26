#!/usr/bin/env bash
set -euo pipefail

dry_run=0
if [ "${1:-}" = "--dry-run" ]; then
  dry_run=1
  shift
fi
if [ "${1:-}" = "--" ]; then
  shift
fi

if [ "$#" -eq 0 ]; then
  printf 'usage: cargo-capped.sh [--dry-run] [--] <cargo args...>\n' >&2
  exit 2
fi

is_pos_int() {
  case "${1:-}" in
    ''|0|*[!0-9]*) return 1 ;;
    *) return 0 ;;
  esac
}

detect_cpus() {
  if command -v sysctl >/dev/null 2>&1 && sysctl -n hw.ncpu >/dev/null 2>&1; then
    sysctl -n hw.ncpu
  elif command -v nproc >/dev/null 2>&1; then
    nproc
  elif command -v getconf >/dev/null 2>&1; then
    getconf _NPROCESSORS_ONLN 2>/dev/null || printf '4'
  else
    printf '4'
  fi
}

hash_string() {
  input="$1"
  if command -v shasum >/dev/null 2>&1; then
    printf '%s' "$input" | shasum -a 256 | awk '{print substr($1, 1, 16)}'
  elif command -v sha256sum >/dev/null 2>&1; then
    printf '%s' "$input" | sha256sum | awk '{print substr($1, 1, 16)}'
  else
    python3 -c 'import hashlib, sys; print(hashlib.sha256(sys.argv[1].encode()).hexdigest()[:16])' "$input"
  fi
}

resolve_repo_key() {
  common_dir="$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null || true)"
  if [ -z "$common_dir" ]; then
    common_dir="$(git rev-parse --git-common-dir 2>/dev/null || true)"
    if [ -n "$common_dir" ]; then
      common_dir="$(CDPATH= cd -- "$common_dir" 2>/dev/null && pwd || printf '%s' "$common_dir")"
    else
      common_dir="$(pwd)"
    fi
  fi
  hash_string "$common_dir"
}

slots="${AF_CARGO_SLOTS:-2}"
if ! is_pos_int "$slots"; then
  printf 'error: AF_CARGO_SLOTS must be a positive integer\n' >&2
  exit 2
fi

cpus="$(detect_cpus)"
if ! is_pos_int "$cpus"; then
  cpus=4
fi

if [ -n "${AF_CARGO_JOBS:-}" ]; then
  jobs="$AF_CARGO_JOBS"
  if ! is_pos_int "$jobs"; then
    printf 'error: AF_CARGO_JOBS must be a positive integer\n' >&2
    exit 2
  fi
else
  jobs=$((cpus / slots))
  if [ "$jobs" -lt 2 ]; then
    jobs=2
  fi
  if [ "$jobs" -gt 6 ]; then
    jobs=6
  fi
fi

rustc_wrapper=""
if [ "${AF_CARGO_SCCACHE:-1}" != "0" ] && command -v sccache >/dev/null 2>&1; then
  rustc_wrapper="sccache"
fi

cargo_incremental="0"
cargo_build_jobs="$jobs"

has_explicit_toolchain=0
case "$1" in
  +*) has_explicit_toolchain=1 ;;
esac

subcmd=""
skip_next=0
for arg in "$@"; do
  if [ "$skip_next" -eq 1 ]; then
    skip_next=0
    continue
  fi
  case "$arg" in
    --) break ;;
    +*) continue ;;
    --manifest-path|--target-dir|--target|--color|--config|-C|-Z)
      skip_next=1
      continue
      ;;
    -*) continue ;;
    *)
      subcmd="$arg"
      break
      ;;
  esac
done

is_edit_loop=0
case "$subcmd" in
  check|c|build|b|test|t|clippy) is_edit_loop=1 ;;
esac

nightly_toolchain=""
zthreads_flag=""
if [ "${AF_CARGO_NIGHTLY:-0}" = "1" ]; then
  nightly_req="${AF_CARGO_NIGHTLY_TOOLCHAIN:-nightly}"
  nightly_ok=0
  if command -v rustup >/dev/null 2>&1; then
    if rustup toolchain list 2>/dev/null | awk -v tc="$nightly_req" '$1 == tc || index($1, tc "-") == 1 { ok=1 } END { exit ok ? 0 : 1 }'; then
      nightly_ok=1
    fi
  fi
  if [ "$nightly_ok" -eq 0 ]; then
    printf 'error: nightly toolchain "%s" not installed; install with: rustup toolchain install %s\n' "$nightly_req" "$nightly_req" >&2
    exit 1
  fi
  if [ "$is_edit_loop" -eq 1 ]; then
    if [ "$has_explicit_toolchain" -eq 0 ]; then
      nightly_toolchain="+${nightly_req}"
    fi
    threads="$jobs"
    if [ "$threads" -gt 8 ]; then
      threads=8
    fi
    zthreads_flag="-Zthreads=${threads}"
  fi
fi

leaf_configs=()
if [ "${AF_CARGO_LEAF_INCREMENTAL:-0}" = "1" ] && [ "$is_edit_loop" -eq 1 ]; then
  seen_pkgs=""
  expect_pkg=0
  for arg in "$@"; do
    if [ "$expect_pkg" -eq 1 ]; then
      pkg="$arg"
      expect_pkg=0
    else
      case "$arg" in
        --) break ;;
        -p|--package)
          expect_pkg=1
          continue
          ;;
        --package=*)
          pkg="${arg#--package=}"
          ;;
        -p*)
          pkg="${arg#-p}"
          ;;
        *) continue ;;
      esac
    fi
    if [ -z "$pkg" ]; then
      continue
    fi
    case " $seen_pkgs " in
      *" $pkg "*) ;;
      *)
        seen_pkgs="${seen_pkgs} ${pkg}"
        leaf_configs+=(--config "profile.dev.package.${pkg}.incremental=true")
        ;;
    esac
  done
fi

final_rustflags="${RUSTFLAGS:-}"
if [ -n "$zthreads_flag" ]; then
  case " $final_rustflags " in
    *" -Zthreads="*) ;;
    *)
      if [ -n "$final_rustflags" ]; then
        final_rustflags="${final_rustflags} ${zthreads_flag}"
      else
        final_rustflags="$zthreads_flag"
      fi
      ;;
  esac
fi

cargo_cmd=(cargo)
if [ -n "$nightly_toolchain" ]; then
  cargo_cmd+=("$nightly_toolchain")
fi
if [ "${#leaf_configs[@]}" -gt 0 ]; then
  cargo_cmd+=("${leaf_configs[@]}")
fi
cargo_cmd+=("$@")

repo_key="$(resolve_repo_key)"
lock_base="${AF_CARGO_LOCK_DIR:-${TMPDIR:-/tmp}/af-cargo-slots-${repo_key}}"
mkdir -p -- "$lock_base"

run_payload() {
  slot_idx="$1"
  slot_file="$2"
  backend="$3"
  if [ "$dry_run" -eq 1 ]; then
    printf 'lock_backend=%s\n' "$backend"
    printf 'lock_slot=%s\n' "$slot_idx"
    printf 'lock_file=%s\n' "$slot_file"
    printf 'repo_key=%s\n' "$repo_key"
    printf 'slots=%s\n' "$slots"
    printf 'cpus=%s\n' "$cpus"
    printf 'CARGO_BUILD_JOBS=%s\n' "$cargo_build_jobs"
    printf 'CARGO_INCREMENTAL=%s\n' "$cargo_incremental"
    printf 'RUSTC_WRAPPER=%s\n' "$rustc_wrapper"
    printf 'RUSTFLAGS=%s\n' "$final_rustflags"
    printf 'cmd='
    first=1
    for tok in "${cargo_cmd[@]}"; do
      if [ "$first" -eq 1 ]; then
        printf '%s' "$tok"
        first=0
      else
        printf ' %s' "$tok"
      fi
    done
    printf '\n'
    return 0
  fi

  export CARGO_BUILD_JOBS="$cargo_build_jobs"
  export CARGO_INCREMENTAL="$cargo_incremental"
  if [ -n "$rustc_wrapper" ]; then
    export RUSTC_WRAPPER="$rustc_wrapper"
  else
    unset RUSTC_WRAPPER || true
  fi
  if [ -n "$final_rustflags" ]; then
    export RUSTFLAGS="$final_rustflags"
  fi
  unset AF_CAPPED_DRY_RUN AF_CAPPED_REPO_KEY AF_CAPPED_SLOTS AF_CAPPED_CPUS AF_CAPPED_BUILD_JOBS AF_CAPPED_INCREMENTAL AF_CAPPED_RUSTC_WRAPPER AF_CAPPED_RUSTFLAGS
  exec "${cargo_cmd[@]}"
}

run_with_payload_env() {
  export AF_CAPPED_DRY_RUN="$dry_run"
  export AF_CAPPED_REPO_KEY="$repo_key"
  export AF_CAPPED_SLOTS="$slots"
  export AF_CAPPED_CPUS="$cpus"
  export AF_CAPPED_BUILD_JOBS="$cargo_build_jobs"
  export AF_CAPPED_INCREMENTAL="$cargo_incremental"
  export AF_CAPPED_RUSTC_WRAPPER="$rustc_wrapper"
  export AF_CAPPED_RUSTFLAGS="$final_rustflags"

  if command -v flock >/dev/null 2>&1; then
    while :; do
      idx=0
      while [ "$idx" -lt "$slots" ]; do
        slot_file="${lock_base}/slot-${idx}.lock"
        exec 9>"$slot_file"
        if flock -n 9; then
          run_payload "$idx" "$slot_file" "flock"
          exit "$?"
        fi
        exec 9>&-
        idx=$((idx + 1))
      done
      sleep 0.2
    done
  fi

  if command -v lockf >/dev/null 2>&1; then
    marker_file="${lock_base}/.acquired.$$"
    rm -f -- "$marker_file"
    trap 'rm -f -- "$marker_file"' EXIT
    while :; do
      idx=0
      while [ "$idx" -lt "$slots" ]; do
        slot_file="${lock_base}/slot-${idx}.lock"
        rc=0
        lockf -s -k -t 0 "$slot_file" bash -c '
          marker="$1"
          slot_idx="$2"
          slot_file="$3"
          shift 3
          : > "$marker"
          if [ "$AF_CAPPED_DRY_RUN" = "1" ]; then
            printf "lock_backend=lockf\n"
            printf "lock_slot=%s\n" "$slot_idx"
            printf "lock_file=%s\n" "$slot_file"
            printf "repo_key=%s\n" "$AF_CAPPED_REPO_KEY"
            printf "slots=%s\n" "$AF_CAPPED_SLOTS"
            printf "cpus=%s\n" "$AF_CAPPED_CPUS"
            printf "CARGO_BUILD_JOBS=%s\n" "$AF_CAPPED_BUILD_JOBS"
            printf "CARGO_INCREMENTAL=%s\n" "$AF_CAPPED_INCREMENTAL"
            printf "RUSTC_WRAPPER=%s\n" "$AF_CAPPED_RUSTC_WRAPPER"
            printf "RUSTFLAGS=%s\n" "$AF_CAPPED_RUSTFLAGS"
            printf "cmd="
            first=1
            for tok in "$@"; do
              if [ "$first" -eq 1 ]; then
                printf "%s" "$tok"
                first=0
              else
                printf " %s" "$tok"
              fi
            done
            printf "\n"
            exit 0
          fi
          export CARGO_BUILD_JOBS="$AF_CAPPED_BUILD_JOBS"
          export CARGO_INCREMENTAL="$AF_CAPPED_INCREMENTAL"
          if [ -n "$AF_CAPPED_RUSTC_WRAPPER" ]; then
            export RUSTC_WRAPPER="$AF_CAPPED_RUSTC_WRAPPER"
          else
            unset RUSTC_WRAPPER || true
          fi
          if [ -n "$AF_CAPPED_RUSTFLAGS" ]; then
            export RUSTFLAGS="$AF_CAPPED_RUSTFLAGS"
          fi
          unset AF_CAPPED_DRY_RUN AF_CAPPED_REPO_KEY AF_CAPPED_SLOTS AF_CAPPED_CPUS AF_CAPPED_BUILD_JOBS AF_CAPPED_INCREMENTAL AF_CAPPED_RUSTC_WRAPPER AF_CAPPED_RUSTFLAGS
          exec "$@"
        ' _ "$marker_file" "$idx" "$slot_file" "${cargo_cmd[@]}" || rc=$?
        if [ -f "$marker_file" ]; then
          rm -f -- "$marker_file"
          exit "$rc"
        fi
        idx=$((idx + 1))
      done
      sleep 0.2
    done
  fi

  exec python3 -c '
import fcntl, os, subprocess, sys, time

lock_base = sys.argv[1]
slots = int(sys.argv[2])
cmd = sys.argv[3:]
dry_run = os.environ["AF_CAPPED_DRY_RUN"] == "1"

while True:
    for idx in range(slots):
        slot_file = os.path.join(lock_base, f"slot-{idx}.lock")
        fd = open(slot_file, "a+")
        try:
            fcntl.flock(fd.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            fd.close()
            continue
        try:
            if dry_run:
                print("lock_backend=python-flock")
                print(f"lock_slot={idx}")
                print(f"lock_file={slot_file}")
                for key in (
                    "AF_CAPPED_REPO_KEY",
                    "AF_CAPPED_SLOTS",
                    "AF_CAPPED_CPUS",
                    "AF_CAPPED_BUILD_JOBS",
                    "AF_CAPPED_INCREMENTAL",
                    "AF_CAPPED_RUSTC_WRAPPER",
                    "AF_CAPPED_RUSTFLAGS",
                ):
                    label = key.removeprefix("AF_CAPPED_").lower() if key in ("AF_CAPPED_REPO_KEY", "AF_CAPPED_SLOTS", "AF_CAPPED_CPUS") else key.removeprefix("AF_CAPPED_")
                    if label == "BUILD_JOBS":
                        label = "CARGO_BUILD_JOBS"
                    elif label == "INCREMENTAL":
                        label = "CARGO_INCREMENTAL"
                    print(f"{label}={os.environ[key]}")
                print("cmd=" + " ".join(cmd))
                sys.exit(0)
            env = os.environ.copy()
            env["CARGO_BUILD_JOBS"] = env["AF_CAPPED_BUILD_JOBS"]
            env["CARGO_INCREMENTAL"] = env["AF_CAPPED_INCREMENTAL"]
            wrapper = env["AF_CAPPED_RUSTC_WRAPPER"]
            if wrapper:
                env["RUSTC_WRAPPER"] = wrapper
            else:
                env.pop("RUSTC_WRAPPER", None)
            rustflags = env["AF_CAPPED_RUSTFLAGS"]
            if rustflags:
                env["RUSTFLAGS"] = rustflags
            for key in list(env):
                if key.startswith("AF_CAPPED_"):
                    del env[key]
            sys.exit(subprocess.call(cmd, env=env))
        finally:
            fd.close()
    time.sleep(0.2)
' "$lock_base" "$slots" "${cargo_cmd[@]}"
}

run_with_payload_env
