#!/usr/bin/env bash
set -euo pipefail

REPO_ROOT="$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)"
MANIFEST="server-rs/Cargo.toml"
SERVER_PKG="af-desk-server"
SERVER_FEATURE="test-support"
SERVER_CRATE="server-rs/crates/$SERVER_PKG"
MERGED_BIN="all"
MERGED_FILE="$SERVER_CRATE/tests/suite/$MERGED_BIN.rs"
NAME_PATTERN='^[A-Za-z0-9_:-]+$'
NESTED_CARGO_PKG="af-desk-tools"
NESTED_CARGO_BINARIES=(release_audit_gate settings_effect_gate)
NEXTEST_EXTRA_TESTS=(
  "af-protocol lib feature_discovery::tests::ts_gen_declarations_emit_expected_types"
)
TEST_BINS=(
  "af-skills-mcp desk-skills AFDESK_DESK_SKILLS_BIN"
  "af-journey-runner af-journey-runner AFDESK_JOURNEY_RUNNER_BIN"
  "af-qa-node qa-node AFDESK_QA_NODE_BIN"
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
SERVER_TARGETS=()
SERVER_EXPR=""
MERGED_NAMES=" "
OTHER_PKGS=()
OTHER_EXPR=""
NESTED_EXPR=""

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

load_merged() {
  local names gated guarded name file
  local -a sources=()
  [ -f "$MERGED_FILE" ] || die "합친 시험 목록이 없습니다: $MERGED_FILE"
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
  ' "$MERGED_FILE")" || die "$MERGED_FILE 의 줄 형식이 다릅니다. '#[path = \"../<이름>.rs\"]' 다음 줄에 'mod <이름>;' 을 씁니다."

  for name in $names; do
    file="$SERVER_CRATE/tests/$name.rs"
    [ -f "$file" ] || die "$MERGED_FILE 가 없는 시험 파일을 가리킵니다: $file"
    sources+=("$file")
    MERGED_NAMES="$MERGED_NAMES$name "
  done

  guarded="$(grep -lF -- '"--exact"' ${sources[@]+"${sources[@]}"} "$SERVER_CRATE"/tests/*/*.rs || true)"
  [ -z "$guarded" ] || die "자기 실행 파일을 --exact 로 다시 부르는 파일은 합치면 0건이 통과로 보입니다. $MERGED_FILE 에서 빼세요: $guarded"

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
      *" $name "*) ;;
      *) add_server_target "$name" ;;
    esac
  done
}

add_line() {
  local pkg="$1" spec="$2"
  local -a flags=() cargo_flags=() kinds=() filters=() tests=() merged=()
  local i=0 flag after_dashes=0 has_feature=0 expr selected pattern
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
          cargo_flags+=("$flag" "${flags[$i]}")
          if [ "$pkg" = "$SERVER_PKG" ] && [ "$flag" = "--test" ]; then
            case "$MERGED_NAMES" in
              *" ${flags[$i]} "*) merged+=("${flags[$i]}") ;;
              *)
                add_server_target "${flags[$i]}"
                kinds+=("(kind(test) & binary(=${flags[$i]}))")
                ;;
            esac
          else
            kinds+=("(kind(${flag#--}) & binary(=${flags[$i]}))")
          fi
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

  [ "$pkg" != "$SERVER_PKG" ] || [ "$((${#kinds[@]} + ${#merged[@]}))" -gt 0 ] \
    || die "$SERVER_PKG 줄에 --lib, --bins, --bin, --test 가 없습니다."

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
  local binary names=""
  for binary in "${NESTED_CARGO_BINARIES[@]}"; do
    [ -f "server-rs/crates/$NESTED_CARGO_PKG/tests/$binary.rs" ] \
      || die "cargo 를 부르는 시험 파일이 없습니다: $NESTED_CARGO_PKG $binary"
    names="${names:+$names | }binary(=$binary)"
  done
  NESTED_EXPR="package(=$NESTED_CARGO_PKG) & kind(test) & ($names)"
}

nextest_group() {
  local group="$1" action="$2"
  shift 2
  local -a args=()
  case "$group" in
    server) args=("${SERVER_PKGS[@]}" --features "$SERVER_PKG/$SERVER_FEATURE" "${SERVER_TARGETS[@]}" -E "$SERVER_EXPR") ;;
    other) args=("${OTHER_PKGS[@]}" -E "($OTHER_EXPR) & not ($NESTED_EXPR)") ;;
    nested) args=("${OTHER_PKGS[@]}" -E "($OTHER_EXPR) & ($NESTED_EXPR)") ;;
  esac
  cargo nextest "$action" --locked --manifest-path "$MANIFEST" "${args[@]}" "$@"
}

nextest_names() {
  local group="$1" raw="$WORK_DIR/$1.list"
  nextest_group "$group" list --message-format oneline --color never > "$raw" \
    || die "cargo nextest list 가 실패했습니다 ($group)."
  [ -s "$raw" ] || die "nextest 가 고른 시험이 0건입니다 ($group)."
  awk -v server="$SERVER_PKG" -v suite="$MERGED_BIN" '{
    id = $1
    name = substr($0, length(id) + 2)
    at = index(id, "::")
    pkg = at ? substr(id, 1, at - 1) : id
    target = at ? substr(id, at + 2) : "lib"
    if (pkg == server && target == suite) {
      at = index(name, "::")
      if (!at) { print "FAIL: 파일 이름이 없는 합친 시험: " name > "/dev/stderr"; exit 1 }
      target = substr(name, 1, at - 1)
      name = substr(name, at + 2)
    }
    print pkg, target, name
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
  for group in server other nested; do
    nextest_names "$group" >> "$WORK_DIR/nextest.raw"
  done
  LC_ALL=C sort -u "$WORK_DIR/nextest.raw" > "$WORK_DIR/nextest.names"
}

verify_sets() {
  local index=0 server_count=0 other_count=0 only_cargo only_nextest stale twice extra_count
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
  sed 's/^/추가 시험 (nextest 만): /' "$WORK_DIR/extra.names"
  echo "OK: 고른 시험 집합이 같습니다 (cargo $((server_count + other_count))건, 추가 ${extra_count}건)."
}

build_bin() {
  local pkg="$1" name="$2" built
  built="$(cargo build --locked --manifest-path "$MANIFEST" -p "$pkg" --bin "$name" \
    --message-format=json-render-diagnostics \
    | jq -r --arg name "$name" '
        select(.reason == "compiler-artifact" and .target.name == $name
          and .target.kind == ["bin"] and .executable != null)
        | .executable')" || return 1
  [ -n "$built" ] || return 1
  cp "$built" "$WORK_DIR/$name" || return 1
}

build_server_bin() {
  build_bin "$SERVER_PKG" "$SERVER_PKG" || return 1
  export AFDESK_SERVER_BIN="$WORK_DIR/$SERVER_PKG"
  export AF_DESK_SERVER_BIN="$WORK_DIR/$SERVER_PKG"
}

provide_test_bins() {
  local entry pkg name variable
  for entry in "${TEST_BINS[@]}"; do
    read -r pkg name variable <<< "$entry"
    [ -z "${!variable:-}" ] || continue
    build_bin "$pkg" "$name" || die "시험이 쓰는 실행 파일을 준비하지 못했습니다: $pkg $name"
    export "$variable=$WORK_DIR/$name"
  done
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
  [ "$group" != "nested" ] || serial=(--test-threads 1)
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
  provide_test_bins
  mkdir -m 700 "$WORK_DIR/db-template"
  export AFDESK_TEST_DB_TEMPLATE_DIR="$WORK_DIR/db-template"
  run_group server || status=1
  if ! provide_server_bin; then
    echo "FAIL: 기능 없는 $SERVER_PKG 실행 파일을 준비하지 못했습니다." >&2
    status=1
  fi
  run_group other || status=1
  run_group nested || status=1
  return "$status"
}

load_merged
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
