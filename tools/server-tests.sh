#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
MANIFEST="server-rs/Cargo.toml"
SERVER_PKG="af-desk-server"
SERVER_FEATURE="test-support"
NAME_PATTERN='^[A-Za-z0-9_:-]+$'
NESTED_CARGO_BINARIES=(
  "af-desk-server qa_codemode_mcp_e2e"
  "af-desk-server qa_node_report_evidence_real_node_e2e"
  "af-desk-tools release_audit_gate"
  "af-desk-tools settings_effect_gate"
  "af-skills-sync sync_identity"
  "af-skills-sync sync_matrix"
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

cd "$REPO_ROOT"

cargo nextest --version >/dev/null 2>&1 \
  || die "cargo nextest 가 없습니다. 설치: cargo install --locked cargo-nextest"
command -v jq >/dev/null 2>&1 || die "jq 가 없습니다."

WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-server-tests.XXXXXX")"
trap 'rm -rf "$WORK_DIR"' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

LINE_PKGS=()
LINE_CARGO_FLAGS=()
LINE_FILTERS=()
SERVER_PKGS=()
SERVER_EXPR=""
OTHER_PKGS=()
OTHER_EXPR=""
SERVER_NESTED_EXPR=""
OTHER_NESTED_EXPR=""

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

add_line() {
  local pkg="$1" spec="$2"
  local -a flags=() cargo_flags=() kinds=() filters=() tests=()
  local i=0 flag after_dashes=0 has_feature=0 expr
  checked_name "$pkg"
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
          kinds+=("(kind(${flag#--}) & binary(=${flags[$i]}))")
          cargo_flags+=("$flag" "${flags[$i]}")
          ;;
        --features)
          i=$((i + 1))
          [ "$pkg" = "$SERVER_PKG" ] && [ "${flags[$i]:-}" = "$SERVER_FEATURE" ] \
            || die "모르는 기능 조합: $pkg --features ${flags[$i]:-}"
          has_feature=1
          cargo_flags+=("$flag" "${flags[$i]}")
          ;;
        --) after_dashes=1 ;;
        *) die "모르는 플래그: $flag ($pkg)" ;;
      esac
    fi
    i=$((i + 1))
  done

  expr="package(=$pkg)"
  [ "${#kinds[@]}" -eq 0 ] || expr="$expr & ($(join_or "${kinds[@]}"))"
  [ "${#tests[@]}" -eq 0 ] || expr="$expr & ($(join_or "${tests[@]}"))"

  LINE_PKGS+=("$pkg")
  LINE_CARGO_FLAGS+=("${cargo_flags[*]-}")
  LINE_FILTERS+=("${filters[*]-}")

  if [ "$pkg" = "$SERVER_PKG" ]; then
    [ "$has_feature" -eq 1 ] || die "$SERVER_PKG 줄에 --features $SERVER_FEATURE 가 없습니다."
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
  local entry pkg binary expr
  for entry in "${NESTED_CARGO_BINARIES[@]}"; do
    read -r pkg binary <<< "$entry"
    [ -f "server-rs/crates/$pkg/tests/$binary.rs" ] \
      || die "cargo 를 부르는 시험 파일이 없습니다: $pkg $binary"
    expr="(package(=$pkg) & kind(test) & binary(=$binary))"
    if [ "$pkg" = "$SERVER_PKG" ]; then
      SERVER_NESTED_EXPR="${SERVER_NESTED_EXPR:+$SERVER_NESTED_EXPR | }$expr"
    else
      OTHER_NESTED_EXPR="${OTHER_NESTED_EXPR:+$OTHER_NESTED_EXPR | }$expr"
    fi
  done
}

nextest_group() {
  local group="$1" action="$2"
  shift 2
  local -a server=("${SERVER_PKGS[@]}" --features "$SERVER_PKG/$SERVER_FEATURE" -E)
  local -a other=("${OTHER_PKGS[@]}" -E)
  local -a args=()
  case "$group" in
    server) args=("${server[@]}" "($SERVER_EXPR) & not ($SERVER_NESTED_EXPR)") ;;
    server-nested) args=("${server[@]}" "($SERVER_EXPR) & ($SERVER_NESTED_EXPR)") ;;
    other) args=("${other[@]}" "($OTHER_EXPR) & not ($OTHER_NESTED_EXPR)") ;;
    nested) args=("${other[@]}" "($OTHER_EXPR) & ($OTHER_NESTED_EXPR)") ;;
  esac
  cargo nextest "$action" --locked --manifest-path "$MANIFEST" "${args[@]}" "$@"
}

nextest_names() {
  local group="$1" raw="$WORK_DIR/$1.list"
  nextest_group "$group" list --message-format oneline --color never > "$raw" \
    || die "cargo nextest list 가 실패했습니다 ($group)."
  [ -s "$raw" ] || die "nextest 가 고른 시험이 0건입니다 ($group)."
  awk '{
    id = $1
    name = substr($0, length(id) + 2)
    at = index(id, "::")
    if (at) print substr(id, 1, at - 1), substr(id, at + 2), name
    else print id, "lib", name
  }' "$raw"
}

cargo_names() {
  local index="$1" pkg="${LINE_PKGS[$1]}" raw="$WORK_DIR/cargo.out" map="$WORK_DIR/cargo.map"
  local -a flags=() filters=()
  [ -z "${LINE_CARGO_FLAGS[$index]}" ] || read -r -a flags <<< "${LINE_CARGO_FLAGS[$index]}"
  [ -z "${LINE_FILTERS[$index]}" ] || read -r -a filters <<< "${LINE_FILTERS[$index]}"

  if ! CARGO_TERM_COLOR=never CARGO_TERM_QUIET=false cargo test --locked \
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

  awk -F '\t' -v pkg="$pkg" '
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
      print pkg, current, $0
    }
  ' "$map" "$raw" || die "cargo 시험 목록을 읽지 못했습니다 ($pkg)."
}

collect_nextest() {
  local group
  : > "$WORK_DIR/nextest.raw"
  for group in server other server-nested nested; do
    nextest_names "$group" >> "$WORK_DIR/nextest.raw"
  done
  LC_ALL=C sort -u "$WORK_DIR/nextest.raw" > "$WORK_DIR/nextest.names"
}

verify_sets() {
  local index=0 server_count=0 other_count=0 only_cargo only_nextest twice
  collect_nextest
  twice="$(LC_ALL=C sort "$WORK_DIR/nextest.raw" | uniq -d)"
  if [ -n "$twice" ]; then
    printf '%s\n' "$twice" >&2
    die "두 묶음 이상이 고른 시험이 있습니다."
  fi
  : > "$WORK_DIR/cargo.raw"
  while [ "$index" -lt "${#LINE_PKGS[@]}" ]; do
    cargo_names "$index" >> "$WORK_DIR/cargo.raw"
    index=$((index + 1))
  done
  LC_ALL=C sort -u "$WORK_DIR/cargo.raw" > "$WORK_DIR/cargo.names"
  server_count="$(awk -v p="$SERVER_PKG" '$1 == p' "$WORK_DIR/cargo.names" | wc -l | tr -d ' ')"
  other_count="$(awk -v p="$SERVER_PKG" '$1 != p' "$WORK_DIR/cargo.names" | wc -l | tr -d ' ')"
  [ "$server_count" -gt 0 ] && [ "$other_count" -gt 0 ] \
    || die "cargo test 가 고른 시험이 0건인 묶음이 있습니다 (server=$server_count, other=$other_count)."

  only_cargo="$(LC_ALL=C comm -23 "$WORK_DIR/cargo.names" "$WORK_DIR/nextest.names")"
  only_nextest="$(LC_ALL=C comm -13 "$WORK_DIR/cargo.names" "$WORK_DIR/nextest.names")"
  if [ -n "$only_cargo$only_nextest" ]; then
    echo "--- cargo test 에만 있음 ---" >&2
    [ -z "$only_cargo" ] || printf '%s\n' "$only_cargo" >&2
    echo "--- nextest 에만 있음 ---" >&2
    [ -z "$only_nextest" ] || printf '%s\n' "$only_nextest" >&2
    die "cargo test 와 nextest 가 고른 시험 집합이 다릅니다."
  fi
  echo "OK: 고른 시험 집합이 같습니다 ($((server_count + other_count))건)."
}

build_server_bin() {
  local built
  built="$(cargo build --locked --manifest-path "$MANIFEST" -p "$SERVER_PKG" --bin "$SERVER_PKG" \
    --message-format=json-render-diagnostics \
    | jq -r --arg name "$SERVER_PKG" '
        select(.reason == "compiler-artifact" and .target.name == $name
          and .target.kind == ["bin"] and .executable != null)
        | .executable')" || return 1
  [ -n "$built" ] || return 1
  cp "$built" "$WORK_DIR/$SERVER_PKG" || return 1
  export AFDESK_SERVER_BIN="$WORK_DIR/$SERVER_PKG"
  export AF_DESK_SERVER_BIN="$WORK_DIR/$SERVER_PKG"
}

provide_server_bin() {
  local given="${AFDESK_SERVER_BIN:-${AF_DESK_SERVER_BIN:-}}"
  if [ -n "$given" ]; then
    export AFDESK_SERVER_BIN="${AFDESK_SERVER_BIN:-$given}"
    export AF_DESK_SERVER_BIN="${AF_DESK_SERVER_BIN:-$given}"
    return 0
  fi
  build_server_bin
}

run_group() {
  local group="$1" report_dir="${CARGO_TARGET_DIR:-server-rs/target}/nextest/default" rc=0
  local -a serial=()
  case "$group" in *nested) serial=(--test-threads 1) ;; esac
  rm -f "$report_dir/junit.xml" "$report_dir/junit-$group.xml"
  echo "==> nextest run ($group)"
  nextest_group "$group" run --profile default --retries 0 --no-tests fail \
    ${serial[@]+"${serial[@]}"} || rc=$?
  [ ! -f "$report_dir/junit.xml" ] || cp "$report_dir/junit.xml" "$report_dir/junit-$group.xml"
  [ "$rc" -eq 0 ] || echo "FAIL: nextest 묶음 $group 종료값 $rc" >&2
  return "$rc"
}

run_all() {
  local status=0
  mkdir -m 700 "$WORK_DIR/db-template"
  export AFDESK_TEST_DB_TEMPLATE_DIR="$WORK_DIR/db-template"
  run_group server || status=1
  if ! provide_server_bin; then
    echo "FAIL: 기능 없는 $SERVER_PKG 실행 파일을 준비하지 못했습니다." >&2
    status=1
  fi
  run_group other || status=1
  run_group server-nested || status=1
  run_group nested || status=1
  return "$status"
}

load_ssot
load_nested
case "$COMMAND" in
  run) run_all ;;
  list)
    collect_nextest
    cat "$WORK_DIR/nextest.names"
    ;;
  verify) verify_sets ;;
esac
