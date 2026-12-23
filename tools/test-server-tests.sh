#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
RUNNER="${SERVER_TESTS_UNDER_TEST:-$SCRIPT_DIR/server-tests.sh}"
CONFIG="${SERVER_TESTS_CONFIG_UNDER_TEST:-$REPO_ROOT/server-rs/.config/nextest.toml}"

RAW_TMP_BASE="${TMPDIR:-/tmp}"
TMP_DIR="$(CDPATH= cd -- "$(mktemp -d "${RAW_TMP_BASE%/}/af-test-server-tests.XXXXXX")" && pwd -P)"
trap 'rm -rf "$TMP_DIR"' EXIT

FAKE_REPO="$TMP_DIR/repo"
FAKE_DIR="$TMP_DIR/fake"
FAKE_BIN="$TMP_DIR/bin"
OUT="$TMP_DIR/out"
CALLS="$FAKE_DIR/calls"
RAN="$FAKE_DIR/ran"
NESTED_BINARIES=(
  "af-desk-server qa_codemode_mcp_e2e"
  "af-desk-server qa_node_report_evidence_real_node_e2e"
  "af-desk-tools release_audit_gate"
  "af-desk-tools settings_effect_gate"
  "af-skills-sync sync_identity"
  "af-skills-sync sync_matrix"
)
mkdir -p "$FAKE_REPO/tools" "$FAKE_BIN" "$TMP_DIR/target" "$TMP_DIR/scratch"
cp "$RUNNER" "$FAKE_REPO/tools/server-tests.sh"
for entry in "${NESTED_BINARIES[@]}"; do
  read -r pkg binary <<< "$entry"
  [ -f "$REPO_ROOT/server-rs/crates/$pkg/tests/$binary.rs" ] \
    || { echo "FAIL: nested test file missing: $pkg $binary" >&2; exit 1; }
  mkdir -p "$FAKE_REPO/server-rs/crates/$pkg/tests"
  : > "$FAKE_REPO/server-rs/crates/$pkg/tests/$binary.rs"
done

cat > "$FAKE_REPO/tools/check-adr-ci.sh" <<'SH'
cat "$FAKE_DIR/ssot"
SH

cat > "$FAKE_BIN/cargo" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
command="$1"
shift
args="$*"
group=other
case "$args" in *"--features af-desk-server/test-support"*) group=server ;; esac
serial=""
case "$args" in *"--test-threads 1"*) serial=1 ;; esac
[ -z "$serial" ] || { [ "$group" = server ] && group=server-nested || group=nested; }

select_tests() {
  local expr="" packages=" " previous="" arg condition
  for arg in "$@"; do
    case "$previous" in
      -p) packages="$packages$arg " ;;
      -E) expr="$arg" ;;
    esac
    previous="$arg"
  done
  condition="$(printf '%s' "$expr" | sed -E \
    -e 's/package\(=([^()]*)\)/(pkg=="\1")/g' \
    -e 's/kind\(([a-z]+)\)/(kind=="\1")/g' \
    -e 's/binary\(=([^()]*)\)/(bin=="\1")/g' \
    -e 's/test\(~([^()]*)\)/index(name,"\1")/g' \
    -e 's/ & / \&\& /g' -e 's/ \| / || /g' -e 's/not \(/!(/g')"
  awk -v packages="$packages" "{ pkg = \$1; kind = \$2; bin = \$3; name = \$4 }
    index(packages, \" \" pkg \" \") && ($condition) {
      id = pkg
      if (kind == \"test\") id = pkg \"::\" bin
      if (kind == \"bin\") id = pkg \"::bin/\" bin
      print id, name
    }" "$FAKE_DIR/universe"
}

case "$command" in
  nextest)
    action="$1"
    case "$action" in
      --version)
        [ -z "${FAKE_NO_NEXTEST:-}" ] || { echo "error: no such command: nextest" >&2; exit 101; }
        echo "cargo-nextest 0.0.0"
        ;;
      list)
        echo "nextest list $args" >> "$FAKE_DIR/calls"
        select_tests "$@"
        [ -z "${FAKE_LEAK:-}" ] || echo "$FAKE_LEAK"
        ;;
      run)
        echo "nextest run $group $args" >> "$FAKE_DIR/calls"
        select_tests "$@" | sed "s/^/$group /" >> "$FAKE_DIR/ran"
        echo "env $group AFDESK=${AFDESK_SERVER_BIN:-} AF_DESK=${AF_DESK_SERVER_BIN:-}" >> "$FAKE_DIR/calls"
        echo "template $group ${AFDESK_TEST_DB_TEMPLATE_DIR:-} $(ls -ld "${AFDESK_TEST_DB_TEMPLATE_DIR:-}" 2>/dev/null | cut -c1-10)" >> "$FAKE_DIR/calls"
        [ -z "${AFDESK_SERVER_BIN:-}" ] || [ ! -f "$AFDESK_SERVER_BIN" ] || echo "bin-exists $group" >> "$FAKE_DIR/calls"
        mkdir -p "$CARGO_TARGET_DIR/nextest/default"
        echo "$group" > "$CARGO_TARGET_DIR/nextest/default/junit.xml"
        [ "${FAKE_FAIL_GROUP:-}" != "$group" ] || exit 100
        ;;
    esac
    ;;
  build)
    echo "build $args" >> "$FAKE_DIR/calls"
    [ -z "${FAKE_FAIL_BUILD:-}" ] || exit 101
    echo "binary" > "$CARGO_TARGET_DIR/af-desk-server"
    printf '{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"af-desk-server"},"executable":"%s"}\n' "$CARGO_TARGET_DIR/af-desk-server"
    ;;
  test)
    echo "test $args" >> "$FAKE_DIR/calls"
    pkg="$(printf '%s\n' "$args" | sed -n 's/.* -p \([^ ]*\).*/\1/p')"
    cat "$FAKE_DIR/cargo-$pkg"
    [ "${FAKE_FAIL_LIST:-}" != "$pkg" ] || exit 101
    ;;
esac
SH
chmod +x "$FAKE_BIN/cargo"

artifact() {
  printf '{"reason":"compiler-artifact","target":{"kind":["%s"],"name":"%s"},"executable":"/t/debug/deps/%s"}\n' "$1" "$2" "$3"
}

reset_fixtures() {
  rm -rf "$FAKE_DIR"
  mkdir -p "$FAKE_DIR"
  : > "$CALLS"
  : > "$RAN"
  cat > "$FAKE_DIR/ssot" <<'SSOT'
SSOT_TOTAL_STAGES=1
STAGE|1|x|run_stage_1|x|x
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+alpha+--bin+desk-doctor+--test+qa_codemode_mcp_e2e+--test+qa_node_report_evidence_real_node_e2e
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--lib+--+one::+two
TEST|server-rs/Cargo.toml|af-protocol|flags:
TEST|server-rs/Cargo.toml|af-review-gate|flags:--lib+--bins
TEST|server-rs/Cargo.toml|af-desk-tools|flags:
TEST|server-rs/Cargo.toml|af-skills-sync|flags:--test+list_pages+--test+sync_identity+--test+sync_matrix
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--unknown
SSOT
  cat > "$FAKE_DIR/universe" <<'UNIVERSE'
af-desk-server test alpha a_test
af-desk-server bin desk-doctor doctor_test
af-desk-server lib - one::lib_test
af-desk-server test qa_codemode_mcp_e2e codemode_test
af-desk-server test qa_node_report_evidence_real_node_e2e node_test
af-protocol lib - z_test
af-review-gate lib - gate_test
af-review-gate bin af-review-gate gate_test
af-desk-tools test feature_map_cli map_test
af-desk-tools test release_audit_gate audit_test
af-desk-tools test settings_effect_gate effect_test
af-skills-sync test list_pages pages_test
af-skills-sync test sync_identity identity_test
af-skills-sync test sync_matrix matrix_test
UNIVERSE
  {
    artifact test alpha alpha-1
    artifact bin desk-doctor desk_doctor-2
    artifact lib af_desk_server af_desk_server-3
    artifact test qa_codemode_mcp_e2e qa_codemode_mcp_e2e-7
    artifact test qa_node_report_evidence_real_node_e2e qa_node_report_evidence_real_node_e2e-8
    printf '     Running unittests src/lib.rs (t/debug/deps/af_desk_server-3)\n'
    printf 'one::lib_test: test\n\n1 test, 0 benchmarks\n'
    printf '     Running tests/alpha.rs (t/debug/deps/alpha-1)\n'
    printf 'a_test: test\n'
    printf '     Running unittests src/bin/desk_doctor.rs (t/debug/deps/desk_doctor-2)\n'
    printf 'doctor_test: test\n'
    printf '     Running tests/qa_codemode_mcp_e2e.rs (t/debug/deps/qa_codemode_mcp_e2e-7)\n'
    printf 'codemode_test: test\n'
    printf '     Running tests/qa_node_report_evidence_real_node_e2e.rs (t/debug/deps/qa_node_report_evidence_real_node_e2e-8)\n'
    printf 'node_test: test\n'
  } > "$FAKE_DIR/cargo-af-desk-server"
  {
    artifact test feature_map_cli feature_map_cli-9
    artifact test release_audit_gate release_audit_gate-10
    artifact test settings_effect_gate settings_effect_gate-11
    printf '     Running tests/feature_map_cli.rs (t/debug/deps/feature_map_cli-9)\n'
    printf 'map_test: test\n'
    printf '     Running tests/release_audit_gate.rs (t/debug/deps/release_audit_gate-10)\n'
    printf 'audit_test: test\n'
    printf '     Running tests/settings_effect_gate.rs (t/debug/deps/settings_effect_gate-11)\n'
    printf 'effect_test: test\n'
  } > "$FAKE_DIR/cargo-af-desk-tools"
  {
    artifact test list_pages list_pages-12
    artifact test sync_identity sync_identity-13
    artifact test sync_matrix sync_matrix-14
    printf '     Running tests/list_pages.rs (t/debug/deps/list_pages-12)\n'
    printf 'pages_test: test\n'
    printf '     Running tests/sync_identity.rs (t/debug/deps/sync_identity-13)\n'
    printf 'identity_test: test\n'
    printf '     Running tests/sync_matrix.rs (t/debug/deps/sync_matrix-14)\n'
    printf 'matrix_test: test\n'
  } > "$FAKE_DIR/cargo-af-skills-sync"
  {
    artifact lib af_protocol af_protocol-4
    printf '     Running unittests src/lib.rs (t/debug/deps/af_protocol-4)\n'
    printf 'z_test: test\n   Doc-tests af_protocol\n'
  } > "$FAKE_DIR/cargo-af-protocol"
  {
    artifact lib af_review_gate af_review_gate-5
    artifact bin af-review-gate af_review_gate-6
    printf '     Running unittests src/lib.rs (t/debug/deps/af_review_gate-5)\n'
    printf 'gate_test: test\n'
    printf '     Running unittests src/main.rs (t/debug/deps/af_review_gate-6)\n'
    printf 'gate_test: test\n'
  } > "$FAKE_DIR/cargo-af-review-gate"
}

CASE=""
fail() {
  echo "FAIL [$SHELL_BIN] $CASE: $*" >&2
  echo "--- output ---" >&2
  cat "$OUT" >&2
  echo "--- calls ---" >&2
  cat "$CALLS" >&2
  exit 1
}

runner() {
  local rc=0
  env -u AFDESK_SERVER_BIN -u AF_DESK_SERVER_BIN \
    PATH="$FAKE_BIN:$PATH" FAKE_DIR="$FAKE_DIR" CARGO_TARGET_DIR="$TMP_DIR/target" TMPDIR="$TMP_DIR/scratch" \
    "$@" > "$OUT" 2>&1 || rc=$?
  return "$rc"
}

run_ok() {
  runner "$@" || fail "expected success, got $?"
}

run_blocked() {
  if runner "$@"; then
    fail "expected failure"
  fi
}

has() {
  grep -qF -- "$2" "$1" || fail "missing '$2' in ${1##*/}"
}

lacks() {
  if grep -qF -- "$2" "$1"; then
    fail "unexpected '$2' in ${1##*/}"
  fi
}

ran_in() {
  sed -n "s/^$1 //p" "$RAN" | LC_ALL=C sort
}

drop_tests() {
  grep -vE -- "$1" "$FAKE_DIR/universe" > "$FAKE_DIR/universe.next" || true
  mv "$FAKE_DIR/universe.next" "$FAKE_DIR/universe"
}

bad_ssot_line() {
  CASE="bad SSOT: $1"
  reset_fixtures
  printf 'TEST|server-rs/Cargo.toml|%s\n' "$1" >> "$FAKE_DIR/ssot"
  run_blocked "${run[@]}" run
  lacks "$CALLS" "nextest run"
  lacks "$CALLS" "build "
}

config_has() {
  grep -qxF -- "$1" "$CONFIG" || { echo "FAIL: nextest.toml misses: $1" >&2; exit 1; }
}

config_has "fail-fast = false"
config_has "retries = 0"
config_has "path = \"junit.xml\""
if grep -q "terminate-after" "$CONFIG"; then
  echo "FAIL: nextest.toml must not terminate slow tests" >&2
  exit 1
fi

shells=(bash)
if ! [ "$(command -v bash)" -ef /bin/bash ]; then
  shells+=(/bin/bash)
fi

for SHELL_BIN in "${shells[@]}"; do
  run=("$SHELL_BIN" "$FAKE_REPO/tools/server-tests.sh")

  CASE="run succeeds"
  reset_fixtures
  run_ok "${run[@]}"
  server_args="-p af-desk-server --features af-desk-server/test-support -E"
  server_expr="((package(=af-desk-server) & ((kind(test) & binary(=alpha)) | (kind(bin) & binary(=desk-doctor)) | (kind(test) & binary(=qa_codemode_mcp_e2e)) | (kind(test) & binary(=qa_node_report_evidence_real_node_e2e)))) | (package(=af-desk-server) & (kind(lib)) & (test(~one::) | test(~two))))"
  server_nested="((package(=af-desk-server) & kind(test) & binary(=qa_codemode_mcp_e2e)) | (package(=af-desk-server) & kind(test) & binary(=qa_node_report_evidence_real_node_e2e)))"
  other_args="-p af-protocol -p af-review-gate -p af-desk-tools -p af-skills-sync -E"
  other_expr="((package(=af-protocol)) | (package(=af-review-gate) & (kind(lib) | kind(bin))) | (package(=af-desk-tools)) | (package(=af-skills-sync) & ((kind(test) & binary(=list_pages)) | (kind(test) & binary(=sync_identity)) | (kind(test) & binary(=sync_matrix)))))"
  other_nested="((package(=af-desk-tools) & kind(test) & binary(=release_audit_gate)) | (package(=af-desk-tools) & kind(test) & binary(=settings_effect_gate)) | (package(=af-skills-sync) & kind(test) & binary(=sync_identity)) | (package(=af-skills-sync) & kind(test) & binary(=sync_matrix)))"
  base="run --locked --manifest-path server-rs/Cargo.toml"
  tail_args="--profile default --retries 0 --no-tests fail"
  has "$CALLS" "nextest run server $base $server_args $server_expr & not $server_nested $tail_args"
  has "$CALLS" "nextest run other $base $other_args $other_expr & not $other_nested $tail_args"
  has "$CALLS" "nextest run server-nested $base $server_args $server_expr & $server_nested $tail_args --test-threads 1"
  has "$CALLS" "nextest run nested $base $other_args $other_expr & $other_nested $tail_args --test-threads 1"
  [ "$(grep -c -- '--test-threads' "$CALLS")" = 2 ] || fail "only nested groups may be serial"
  [ "$(ran_in server)" = 'af-desk-server one::lib_test
af-desk-server::alpha a_test
af-desk-server::bin/desk-doctor doctor_test' ] || fail "server group: $(ran_in server)"
  [ "$(ran_in other)" = 'af-desk-tools::feature_map_cli map_test
af-protocol z_test
af-review-gate gate_test
af-review-gate::bin/af-review-gate gate_test
af-skills-sync::list_pages pages_test' ] || fail "other group: $(ran_in other)"
  [ "$(ran_in server-nested)" = 'af-desk-server::qa_codemode_mcp_e2e codemode_test
af-desk-server::qa_node_report_evidence_real_node_e2e node_test' ] || fail "server-nested group: $(ran_in server-nested)"
  [ "$(ran_in nested)" = 'af-desk-tools::release_audit_gate audit_test
af-desk-tools::settings_effect_gate effect_test
af-skills-sync::sync_identity identity_test
af-skills-sync::sync_matrix matrix_test' ] || fail "nested group: $(ran_in nested)"
  [ "$(wc -l < "$RAN" | tr -d ' ')" = 14 ] || fail "tests lost or run twice"
  [ "$(cut -d' ' -f2- "$RAN" | LC_ALL=C sort -u | wc -l | tr -d ' ')" = 14 ] || fail "tests lost or run twice"
  lacks "$CALLS" "desk-protocol"
  has "$CALLS" "build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server"
  lacks "$CALLS" "build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server --features"
  order="$(awk '/^nextest run / { print $3 } /^build / { print "build" }' "$CALLS" | tr '\n' ' ')"
  [ "$order" = "server build other server-nested nested " ] || fail "call order: $order"
  has "$CALLS" "env server AFDESK= AF_DESK="
  has "$CALLS" "bin-exists other"
  copied="$(sed -n 's/^env other AFDESK=\([^ ]*\) .*/\1/p' "$CALLS")"
  has "$CALLS" "env other AFDESK=$copied AF_DESK=$copied"
  case "$copied" in
    "$TMP_DIR/scratch/"*) ;;
    *) fail "server binary not copied outside target: $copied" ;;
  esac
  [ ! -e "$copied" ] || fail "temporary server binary left behind"
  template="$(sed -n 's/^template server \([^ ]*\) .*/\1/p' "$CALLS")"
  case "$template" in
    "$TMP_DIR/scratch/"*) ;;
    *) fail "DB template folder not passed: $template" ;;
  esac
  for group in server other server-nested nested; do
    has "$CALLS" "template $group $template drwx------"
  done
  [ -z "$(ls -A "$TMP_DIR/scratch")" ] || fail "temporary folder left behind"
  for group in server other server-nested nested; do
    [ "$(cat "$TMP_DIR/target/nextest/default/junit-$group.xml")" = "$group" ] || fail "$group junit lost"
  done

  CASE="given AFDESK_SERVER_BIN is used"
  reset_fixtures
  run_ok AFDESK_SERVER_BIN=/given/a "${run[@]}" run
  lacks "$CALLS" "build "
  has "$CALLS" "env other AFDESK=/given/a AF_DESK=/given/a"

  CASE="given AF_DESK_SERVER_BIN is used"
  reset_fixtures
  run_ok AF_DESK_SERVER_BIN=/given/b "${run[@]}" run
  lacks "$CALLS" "build "
  has "$CALLS" "env other AFDESK=/given/b AF_DESK=/given/b"

  for group in server other server-nested nested; do
    CASE="$group group fails"
    reset_fixtures
    run_blocked FAKE_FAIL_GROUP="$group" "${run[@]}" run
    has "$OUT" "nextest 묶음 $group 종료값 100"
    for later in server other server-nested nested; do
      has "$CALLS" "nextest run $later "
    done
  done

  CASE="server binary build fails"
  reset_fixtures
  run_blocked FAKE_FAIL_BUILD=1 "${run[@]}" run
  has "$CALLS" "nextest run other "
  has "$CALLS" "nextest run nested "

  bad_ssot_line "af-protocol|flags:--doc"
  has "$OUT" "--doc"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--lib+--+--skip"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--lib+--+a)|all("
  bad_ssot_line "af-desk-server|flags:--features+other+--lib"
  bad_ssot_line "af-protocol|flags:--features+test-support"
  bad_ssot_line "af-desk-server|flags:--lib"
  bad_ssot_line "af-protocol|flags:--test"
  bad_ssot_line "af-protocol|--lib"

  for entry in "${NESTED_BINARIES[@]}"; do
    read -r pkg binary <<< "$entry"
    CASE="nested test file is gone: $binary"
    reset_fixtures
    mv "$FAKE_REPO/server-rs/crates/$pkg/tests/$binary.rs" "$TMP_DIR/moved.rs"
    run_blocked "${run[@]}" run
    mv "$TMP_DIR/moved.rs" "$FAKE_REPO/server-rs/crates/$pkg/tests/$binary.rs"
    has "$OUT" "$pkg $binary"
    lacks "$CALLS" "nextest run"
  done

  for missing in af-desk-server 'af-protocol|af-review-gate|af-desk-tools|af-skills-sync'; do
    CASE="SSOT has no lines for $missing"
    reset_fixtures
    grep -vE "\\|($missing)\\|" "$FAKE_DIR/ssot" > "$FAKE_DIR/ssot.next"
    mv "$FAKE_DIR/ssot.next" "$FAKE_DIR/ssot"
    run_blocked "${run[@]}" run
    has "$OUT" "0건"
    lacks "$CALLS" "nextest run"
  done

  CASE="nextest missing"
  reset_fixtures
  run_blocked FAKE_NO_NEXTEST=1 "${run[@]}" run
  has "$OUT" "cargo install --locked cargo-nextest"
  lacks "$CALLS" "nextest run"

  CASE="list output"
  reset_fixtures
  run_ok "${run[@]}" list
  expected='af-desk-server alpha a_test
af-desk-server bin/desk-doctor doctor_test
af-desk-server lib one::lib_test
af-desk-server qa_codemode_mcp_e2e codemode_test
af-desk-server qa_node_report_evidence_real_node_e2e node_test
af-desk-tools feature_map_cli map_test
af-desk-tools release_audit_gate audit_test
af-desk-tools settings_effect_gate effect_test
af-protocol lib z_test
af-review-gate bin/af-review-gate gate_test
af-review-gate lib gate_test
af-skills-sync list_pages pages_test
af-skills-sync sync_identity identity_test
af-skills-sync sync_matrix matrix_test'
  [ "$(cat "$OUT")" = "$expected" ] || fail "list output differs"

  for case_spec in \
    'server=^af-desk-server (test alpha|bin|lib) ' \
    'server-nested=^af-desk-server test qa_' \
    'other=^af-(protocol|review-gate) |test (feature_map_cli|list_pages) ' \
    'nested=test (release_audit_gate|settings_effect_gate|sync_identity|sync_matrix) '; do
    CASE="list selects nothing in ${case_spec%%=*}"
    reset_fixtures
    drop_tests "${case_spec#*=}"
    run_blocked "${run[@]}" list
    has "$OUT" "0건입니다 (${case_spec%%=*})"
  done

  CASE="verify succeeds"
  reset_fixtures
  run_ok "${run[@]}" verify
  has "$OUT" "OK"
  has "$OUT" "14건"
  has "$CALLS" "test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test alpha --bin desk-doctor --test qa_codemode_mcp_e2e --test qa_node_report_evidence_real_node_e2e --message-format=json-render-diagnostics -- --list"
  has "$CALLS" "test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --lib --message-format=json-render-diagnostics -- --list one:: two"

  CASE="verify: a test is in two groups"
  reset_fixtures
  run_blocked FAKE_LEAK="af-protocol z_test" "${run[@]}" verify
  has "$OUT" "af-protocol lib z_test"
  has "$OUT" "두 묶음 이상"

  CASE="verify: only cargo has a test"
  reset_fixtures
  printf 'extra_cargo: test\n' >> "$FAKE_DIR/cargo-af-review-gate"
  run_blocked "${run[@]}" verify
  has "$OUT" "af-review-gate bin/af-review-gate extra_cargo"

  CASE="verify: only nextest has a test"
  reset_fixtures
  echo "af-protocol lib - extra_nextest" >> "$FAKE_DIR/universe"
  run_blocked "${run[@]}" verify
  has "$OUT" "af-protocol lib extra_nextest"

  CASE="verify: doctest is a difference"
  reset_fixtures
  printf 'src/lib.rs - item (line 3): test\n' >> "$FAKE_DIR/cargo-af-protocol"
  run_blocked "${run[@]}" verify
  has "$OUT" "af-protocol doctest src/lib.rs - item (line 3)"

  CASE="verify: cargo list fails"
  reset_fixtures
  run_blocked FAKE_FAIL_LIST=af-protocol "${run[@]}" verify
  has "$OUT" "cargo test --list"

  CASE="verify: unknown executable"
  reset_fixtures
  printf '     Running tests/ghost.rs (t/debug/deps/ghost-9)\nghost: test\n' >> "$FAKE_DIR/cargo-af-protocol"
  run_blocked "${run[@]}" verify
  has "$OUT" "ghost-9"

  CASE="verify: test without executable header"
  reset_fixtures
  { artifact lib af_protocol af_protocol-4; printf 'z_test: test\n'; } > "$FAKE_DIR/cargo-af-protocol"
  run_blocked "${run[@]}" verify
  has "$OUT" "실행 파일을 알 수 없는 시험"

  CASE="verify: zero tests on both sides"
  reset_fixtures
  drop_tests '^af-(protocol|review-gate|desk-tools|skills-sync) '
  run_blocked "${run[@]}" verify
  has "$OUT" "0건"
  reset_fixtures
  for pkg in af-protocol af-review-gate af-desk-tools af-skills-sync; do
    grep -v ': test$' "$FAKE_DIR/cargo-$pkg" > "$FAKE_DIR/cargo.next"
    mv "$FAKE_DIR/cargo.next" "$FAKE_DIR/cargo-$pkg"
  done
  run_blocked "${run[@]}" verify
  has "$OUT" "0건인 묶음"

  CASE="live SSOT is fully understood"
  reset_fixtures
  bash "$REPO_ROOT/tools/check-adr-ci.sh" --print-ssot > "$FAKE_DIR/ssot"
  run_ok "${run[@]}" run
  for entry in "${NESTED_BINARIES[@]}"; do
    read -r pkg binary <<< "$entry"
    group=nested
    [ "$pkg" != af-desk-server ] || group=server-nested
    [ "$(awk -v id="$pkg::$binary" '$2 == id { print $1 }' "$RAN")" = "$group" ] \
      || fail "live SSOT does not run $pkg $binary only in $group"
  done
  has "$CALLS" "nextest run server "
  has "$CALLS" "nextest run other "

  echo "ok: $SHELL_BIN"
done

echo "PASS: tools/test-server-tests.sh"
