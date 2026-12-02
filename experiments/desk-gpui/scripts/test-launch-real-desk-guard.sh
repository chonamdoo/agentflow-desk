#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SOURCE_LAUNCHER="$SCRIPT_DIR/launch-real-desk.sh"

TMP_ROOT="$(mktemp -d "${TMPDIR:-/tmp}/test-launch-real-desk-guard.XXXXXX")"
trap 'rm -rf "$TMP_ROOT"' EXIT

FAKE_HOME="$TMP_ROOT/home"
FAKE_TMP="$TMP_ROOT/tmp"
mkdir -p "$FAKE_HOME/.agentflow-desk" "$FAKE_TMP"

setup_fixture() {
  local fixture_dir="$1"
  local git_kind="$2"
  mkdir -p \
    "$fixture_dir/experiments/desk-gpui/scripts" \
    "$fixture_dir/experiments/desk-gpui/target/release" \
    "$fixture_dir/server-rs/target/release"
  cp "$SOURCE_LAUNCHER" "$fixture_dir/experiments/desk-gpui/scripts/launch-real-desk.sh"
  chmod +x "$fixture_dir/experiments/desk-gpui/scripts/launch-real-desk.sh"

  if [ "$git_kind" = "worktree" ]; then
    printf 'gitdir: %s/fake-main/.git/worktrees/wt-fixture\n' "$TMP_ROOT" > "$fixture_dir/.git"
  else
    mkdir -p "$fixture_dir/.git"
  fi

  cat > "$fixture_dir/experiments/desk-gpui/target/release/desk-gpui" <<'EOF'
#!/usr/bin/env sh
printf 'EXECUTED AFDESK_HOME=%s AFDESK_WORKTREE_ISOLATED=%s ARGS=%s\n' \
  "${AFDESK_HOME:-}" "${AFDESK_WORKTREE_ISOLATED:-}" "$*"
EOF
  chmod +x "$fixture_dir/experiments/desk-gpui/target/release/desk-gpui"

  cat > "$fixture_dir/server-rs/target/release/af-desk-server" <<'EOF'
#!/usr/bin/env sh
exit 0
EOF
  chmod +x "$fixture_dir/server-rs/target/release/af-desk-server"
}

assert_eq() {
  local actual="$1"
  local expected="$2"
  local label="$3"
  if [ "$actual" != "$expected" ]; then
    printf 'FAIL [%s]: expected %q, got %q\n' "$label" "$expected" "$actual" >&2
    exit 1
  fi
}

assert_contains() {
  local haystack="$1"
  local needle="$2"
  local label="$3"
  case "$haystack" in
    *"$needle"*) ;;
    *)
      printf 'FAIL [%s]: expected output to contain %q\nactual:\n%s\n' "$label" "$needle" "$haystack" >&2
      exit 1
      ;;
  esac
}

assert_not_contains() {
  local haystack="$1"
  local needle="$2"
  local label="$3"
  case "$haystack" in
    *"$needle"*)
      printf 'FAIL [%s]: expected output NOT to contain %q\nactual:\n%s\n' "$label" "$needle" "$haystack" >&2
      exit 1
      ;;
  esac
}

run_case() {
  local cwd="$1"
  local script="$2"
  shift 2
  LAST_STDOUT_FILE="$TMP_ROOT/last.out"
  LAST_STDERR_FILE="$TMP_ROOT/last.err"
  set +e
  (
    cd "$cwd"
    unset AFDESK_HOME
    HOME="$FAKE_HOME" TMPDIR="$FAKE_TMP" AFDESK_WORKTREE_ISOLATED="${CASE_AFDESK_WORKTREE_ISOLATED:-}" \
      sh "$script" "$@"
  ) >"$LAST_STDOUT_FILE" 2>"$LAST_STDERR_FILE"
  LAST_STATUS=$?
  set -e
  LAST_STDOUT="$(cat "$LAST_STDOUT_FILE")"
  LAST_STDERR="$(cat "$LAST_STDERR_FILE")"
}

WT_DIR="$TMP_ROOT/wt-fixture"
NORMAL_DIR="$TMP_ROOT/normal-fixture"
setup_fixture "$WT_DIR" "worktree"
setup_fixture "$NORMAL_DIR" "normal"

WT_LAUNCHER="$WT_DIR/experiments/desk-gpui/scripts/launch-real-desk.sh"
NORMAL_LAUNCHER="$NORMAL_DIR/experiments/desk-gpui/scripts/launch-real-desk.sh"

CASE_AFDESK_WORKTREE_ISOLATED=""

run_case "$WT_DIR" "$WT_LAUNCHER" --dry-run
assert_eq "$LAST_STATUS" "2" "linked worktree without --worktree exits 2"
assert_contains "$LAST_STDERR" "refused:" "linked worktree refusal prefix"
assert_contains "$LAST_STDERR" "--worktree" "linked worktree refusal suggests --worktree"

run_case "$WT_DIR" "$WT_LAUNCHER"
assert_eq "$LAST_STATUS" "2" "linked worktree real launch without --worktree exits 2 before exec"
assert_contains "$LAST_STDERR" "refused:" "linked worktree real launch refusal prefix"
assert_not_contains "$LAST_STDOUT" "EXECUTED" "linked worktree refused before running binary"

run_case "$WT_DIR" "$WT_LAUNCHER" --worktree --dry-run
assert_eq "$LAST_STATUS" "0" "linked worktree with --worktree exits 0"
assert_contains "$LAST_STDOUT" "linked_worktree=1" "detects linked worktree"
assert_contains "$LAST_STDOUT" "isolated=1" "marks launch isolated"
assert_contains "$LAST_STDOUT" "data_dir=$FAKE_TMP/agentflow-desk-worktrees/" "derives isolated data dir under TMPDIR"
assert_not_contains "$LAST_STDOUT" "$FAKE_HOME/.agentflow-desk" "never points to primary Desk home"
assert_contains "$LAST_STDOUT" "port=0" "defaults isolated worktree to ephemeral port 0"

run_case "$WT_DIR" "$WT_LAUNCHER" --worktree custom-slot --dry-run
assert_eq "$LAST_STATUS" "0" "linked worktree with named --worktree exits 0"
assert_contains "$LAST_STDOUT" "data_dir=$FAKE_TMP/agentflow-desk-worktrees/custom-slot" "uses named worktree slug"

run_case "$WT_DIR" "$WT_LAUNCHER" --worktree
assert_eq "$LAST_STATUS" "0" "linked worktree exec with --worktree succeeds"
assert_contains "$LAST_STDOUT" "EXECUTED AFDESK_HOME=$FAKE_TMP/agentflow-desk-worktrees/" "exports isolated AFDESK_HOME"
assert_contains "$LAST_STDOUT" "AFDESK_WORKTREE_ISOLATED=1" "exports AFDESK_WORKTREE_ISOLATED=1"
assert_contains "$LAST_STDOUT" "--worktree --home $FAKE_TMP/agentflow-desk-worktrees/" "forwards --worktree and --home"
assert_contains "$LAST_STDOUT" "--port 0" "forwards --port 0"

EXPLICIT_DATA_DIR="$TMP_ROOT/explicit-data"
run_case "$WT_DIR" "$WT_LAUNCHER" --data-dir "$EXPLICIT_DATA_DIR" --port 4517 --dry-run
assert_eq "$LAST_STATUS" "0" "linked worktree with explicit isolated --data-dir and --port exits 0"
assert_contains "$LAST_STDOUT" "isolated=1" "marks explicit isolated launch"
assert_contains "$LAST_STDOUT" "data_dir=$EXPLICIT_DATA_DIR" "preserves explicit isolated data dir"
assert_contains "$LAST_STDOUT" "port=4517" "preserves explicit isolated port"

run_case "$WT_DIR" "$WT_LAUNCHER" --data-dir "$EXPLICIT_DATA_DIR" --dry-run
assert_eq "$LAST_STATUS" "2" "linked worktree with --data-dir only (no --port) exits 2"
assert_contains "$LAST_STDERR" "refused:" "missing --port refusal prefix"

run_case "$WT_DIR" "$WT_LAUNCHER" --data-dir "$EXPLICIT_DATA_DIR" --port 4317 --dry-run
assert_eq "$LAST_STATUS" "2" "linked worktree with primary port 4317 exits 2"
assert_contains "$LAST_STDERR" "refused:" "primary port refusal prefix"

run_case "$WT_DIR" "$WT_LAUNCHER" --data-dir "$FAKE_HOME/.agentflow-desk" --port 4517 --dry-run
assert_eq "$LAST_STATUS" "2" "linked worktree targeting primary Desk home exits 2"
assert_contains "$LAST_STDERR" "refused:" "primary home refusal prefix"

run_case "$WT_DIR" "$WT_LAUNCHER" --worktree --port 4317 --dry-run
assert_eq "$LAST_STATUS" "2" "linked worktree --worktree with primary port 4317 exits 2"
assert_contains "$LAST_STDERR" "refused:" "worktree primary port refusal prefix"

CASE_AFDESK_WORKTREE_ISOLATED="1"
run_case "$WT_DIR" "$WT_LAUNCHER" --dry-run
assert_eq "$LAST_STATUS" "0" "AFDESK_WORKTREE_ISOLATED=1 derives isolated launch and exits 0"
assert_contains "$LAST_STDOUT" "isolated=1" "env isolation activates isolated mode"
assert_contains "$LAST_STDOUT" "data_dir=$FAKE_TMP/agentflow-desk-worktrees/" "env isolation derives isolated data dir"
assert_contains "$LAST_STDOUT" "port=0" "env isolation sets port 0"
CASE_AFDESK_WORKTREE_ISOLATED=""

run_case "$WT_DIR" "$WT_LAUNCHER" --remote afdesk@10.6.4.21 --dry-run
assert_eq "$LAST_STATUS" "0" "linked worktree with --remote exits 0"

run_case "$NORMAL_DIR" "$NORMAL_LAUNCHER" --dry-run
assert_eq "$LAST_STATUS" "0" "normal .git directory fixture without --worktree exits 0"
assert_contains "$LAST_STDOUT" "linked_worktree=0" "detects normal checkout"
assert_contains "$LAST_STDOUT" "isolated=0" "does not force isolation on normal checkout"
assert_contains "$LAST_STDOUT" "data_dir=default port=default" "keeps default normal launch settings"

run_case "$NORMAL_DIR" "$NORMAL_LAUNCHER" --no-autostart
assert_eq "$LAST_STATUS" "0" "normal .git directory exec forwards args unchanged"
assert_contains "$LAST_STDOUT" "EXECUTED AFDESK_HOME= AFDESK_WORKTREE_ISOLATED= ARGS=--no-autostart" "normal checkout leaves env and args untouched"

printf 'PASS: all launch-real-desk.sh worktree guard checks passed\n'
