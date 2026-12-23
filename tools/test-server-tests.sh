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
mkdir -p "$FAKE_REPO/tools" "$FAKE_BIN" "$TMP_DIR/target" "$TMP_DIR/scratch"
cp "$RUNNER" "$FAKE_REPO/tools/server-tests.sh"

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
        cat "$FAKE_DIR/list-$group"
        ;;
      run)
        echo "nextest run $group $args" >> "$FAKE_DIR/calls"
        echo "env $group AFDESK=${AFDESK_SERVER_BIN:-} AF_DESK=${AF_DESK_SERVER_BIN:-}" >> "$FAKE_DIR/calls"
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
  cat > "$FAKE_DIR/ssot" <<'SSOT'
SSOT_TOTAL_STAGES=1
STAGE|1|x|run_stage_1|x|x
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+alpha+--bin+desk-doctor
TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--lib+--+one::+two
TEST|server-rs/Cargo.toml|af-protocol|flags:
TEST|server-rs/Cargo.toml|af-review-gate|flags:--lib+--bins
TEST|experiments/desk-gpui/Cargo.toml|desk-protocol|flags:--unknown
SSOT
  cat > "$FAKE_DIR/list-server" <<'LIST'
af-desk-server::alpha a_test
af-desk-server::bin/desk-doctor doctor_test
af-desk-server one::lib_test
LIST
  cat > "$FAKE_DIR/list-other" <<'LIST'
af-protocol z_test
af-review-gate gate_test
af-review-gate::bin/af-review-gate gate_test
LIST
  {
    artifact test alpha alpha-1
    artifact bin desk-doctor desk_doctor-2
    artifact lib af_desk_server af_desk_server-3
    printf '     Running unittests src/lib.rs (t/debug/deps/af_desk_server-3)\n'
    printf 'one::lib_test: test\n\n1 test, 0 benchmarks\n'
    printf '     Running tests/alpha.rs (t/debug/deps/alpha-1)\n'
    printf 'a_test: test\n'
    printf '     Running unittests src/bin/desk_doctor.rs (t/debug/deps/desk_doctor-2)\n'
    printf 'doctor_test: test\n'
  } > "$FAKE_DIR/cargo-af-desk-server"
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
config_has "max-threads = 1"
config_has "test-group = 'nested-cargo'"
config_has "filter = 'package(=af-desk-tools) & (binary(=settings_effect_gate) | binary(=release_audit_gate))'"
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
  has "$CALLS" "nextest run server run --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --features af-desk-server/test-support -E (package(=af-desk-server) & ((kind(test) & binary(=alpha)) | (kind(bin) & binary(=desk-doctor)))) | (package(=af-desk-server) & (kind(lib)) & (test(~one::) | test(~two))) --profile default --retries 0 --no-tests fail"
  has "$CALLS" "nextest run other run --locked --manifest-path server-rs/Cargo.toml -p af-protocol -p af-review-gate -E (package(=af-protocol)) | (package(=af-review-gate) & (kind(lib) | kind(bin))) --profile default --retries 0 --no-tests fail"
  lacks "$CALLS" "desk-protocol"
  has "$CALLS" "build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server"
  lacks "$CALLS" "build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server --features"
  order="$(awk '/^nextest run server/ { print "server" } /^build / { print "build" } /^nextest run other/ { print "other" }' "$CALLS" | tr '\n' ' ')"
  [ "$order" = "server build other " ] || fail "call order: $order"
  has "$CALLS" "env server AFDESK= AF_DESK="
  has "$CALLS" "bin-exists other"
  copied="$(sed -n 's/^env other AFDESK=\([^ ]*\) .*/\1/p' "$CALLS")"
  has "$CALLS" "env other AFDESK=$copied AF_DESK=$copied"
  case "$copied" in
    "$TMP_DIR/scratch/"*) ;;
    *) fail "server binary not copied outside target: $copied" ;;
  esac
  [ ! -e "$copied" ] || fail "temporary server binary left behind"
  [ -z "$(ls -A "$TMP_DIR/scratch")" ] || fail "temporary folder left behind"
  [ "$(cat "$TMP_DIR/target/nextest/default/junit-server.xml")" = server ] || fail "server junit lost"
  [ "$(cat "$TMP_DIR/target/nextest/default/junit-other.xml")" = other ] || fail "other junit lost"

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

  for group in server other; do
    CASE="$group group fails"
    reset_fixtures
    run_blocked FAKE_FAIL_GROUP="$group" "${run[@]}" run
    has "$CALLS" "nextest run server"
    has "$CALLS" "nextest run other"
  done

  CASE="server binary build fails"
  reset_fixtures
  run_blocked FAKE_FAIL_BUILD=1 "${run[@]}" run
  has "$CALLS" "nextest run other"

  bad_ssot_line "af-protocol|flags:--doc"
  has "$OUT" "--doc"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--lib+--+--skip"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--lib+--+a)|all("
  bad_ssot_line "af-desk-server|flags:--features+other+--lib"
  bad_ssot_line "af-protocol|flags:--features+test-support"
  bad_ssot_line "af-desk-server|flags:--lib"
  bad_ssot_line "af-protocol|flags:--test"
  bad_ssot_line "af-protocol|--lib"

  for missing in af-desk-server 'af-protocol|af-review-gate'; do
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
af-protocol lib z_test
af-review-gate bin/af-review-gate gate_test
af-review-gate lib gate_test'
  [ "$(cat "$OUT")" = "$expected" ] || fail "list output differs"

  for group in server other; do
    CASE="list selects nothing in $group"
    reset_fixtures
    : > "$FAKE_DIR/list-$group"
    run_blocked "${run[@]}" list
    has "$OUT" "0건"
  done

  CASE="verify succeeds"
  reset_fixtures
  run_ok "${run[@]}" verify
  has "$OUT" "OK"
  has "$OUT" "6건"
  has "$CALLS" "test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --test alpha --bin desk-doctor --message-format=json-render-diagnostics -- --list"
  has "$CALLS" "test --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --features test-support --lib --message-format=json-render-diagnostics -- --list one:: two"

  CASE="verify: only cargo has a test"
  reset_fixtures
  printf 'extra_cargo: test\n' >> "$FAKE_DIR/cargo-af-review-gate"
  run_blocked "${run[@]}" verify
  has "$OUT" "af-review-gate bin/af-review-gate extra_cargo"

  CASE="verify: only nextest has a test"
  reset_fixtures
  echo "af-protocol extra_nextest" >> "$FAKE_DIR/list-other"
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
  : > "$FAKE_DIR/list-other"
  run_blocked "${run[@]}" verify
  has "$OUT" "0건"
  reset_fixtures
  for pkg in af-protocol af-review-gate; do
    grep -v ': test$' "$FAKE_DIR/cargo-$pkg" > "$FAKE_DIR/cargo.next"
    mv "$FAKE_DIR/cargo.next" "$FAKE_DIR/cargo-$pkg"
  done
  run_blocked "${run[@]}" verify
  has "$OUT" "0건인 묶음"

  CASE="live SSOT is fully understood"
  reset_fixtures
  bash "$REPO_ROOT/tools/check-adr-ci.sh" --print-ssot > "$FAKE_DIR/ssot"
  run_ok "${run[@]}" run
  has "$CALLS" "nextest run server"
  has "$CALLS" "nextest run other"

  echo "ok: $SHELL_BIN"
done

echo "PASS: tools/test-server-tests.sh"
