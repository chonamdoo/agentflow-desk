#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
FACTS_SH="${SCRIPT_DIR}/facts.sh"
QUIET_SH="${SCRIPT_DIR}/run-when-quiet.sh"
RUNNER="${BASH:-bash}"

MY_TMP="$(mktemp -d "${TMPDIR:-/tmp}/af-test-devloop-XXXXXX")"
trap 'rm -rf -- "$MY_TMP"' EXIT

pass_count=0

fail() {
  printf 'FAIL: %s\n' "$1" >&2
  exit 1
}

pass() {
  pass_count=$((pass_count + 1))
  printf 'ok - %s\n' "$1"
}

get_kv() {
  printf '%s\n' "$1" | awk -F= -v k="$2" '$1 == k { sub(/^[^=]*=/, ""); print; exit }'
}

assert_eq() {
  actual="$1"
  expected="$2"
  label="$3"
  if [ "$actual" != "$expected" ]; then
    fail "${label}: expected '${expected}', got '${actual}'"
  fi
}

make_stub() {
  dir="$1"
  name="$2"
  body="$3"
  mkdir -p -- "$dir"
  printf '#!/usr/bin/env bash\n%s\n' "$body" > "${dir}/${name}"
  chmod +x "${dir}/${name}"
}

init_repo() {
  repo="$1"
  mkdir -p -- "$repo"
  git -C "$repo" init -b main >/dev/null 2>&1
  git -C "$repo" config user.name Tester
  git -C "$repo" config user.email tester@example.com
}

repo_normal="${MY_TMP}/repo-normal"
init_repo "$repo_normal"
printf 'hello\n' > "${repo_normal}/README.md"
git -C "$repo_normal" add README.md
git -C "$repo_normal" commit -m init >/dev/null 2>&1
git -C "$repo_normal" update-ref refs/remotes/origin/main HEAD

out="$(cd "$repo_normal" && CARGO_TARGET_DIR="${MY_TMP}/no-such-target" "$RUNNER" "$FACTS_SH")"
for key in head branch origin_main behind_ahead dirty_count worktree_count host_load cpus rustc cargo_nextest sccache server_target_size; do
  val="$(get_kv "$out" "$key")"
  [ -n "$val" ] || fail "facts normal missing key: ${key}"
done
assert_eq "$(get_kv "$out" branch)" "main" "facts normal branch"
assert_eq "$(get_kv "$out" behind_ahead)" "0/0" "facts normal behind_ahead"
assert_eq "$(get_kv "$out" dirty_count)" "0" "facts normal dirty_count"
assert_eq "$(get_kv "$out" worktree_count)" "1" "facts normal worktree_count"
assert_eq "$(get_kv "$out" server_target_size)" "missing" "facts normal target missing"
pass "facts normal repo outputs all 12 keys"

repo_detached="${MY_TMP}/repo-detached"
init_repo "$repo_detached"
printf 'x\n' > "${repo_detached}/a.txt"
git -C "$repo_detached" add a.txt
git -C "$repo_detached" commit -m init >/dev/null 2>&1
git -C "$repo_detached" checkout --detach HEAD >/dev/null 2>&1
out_det="$(cd "$repo_detached" && "$RUNNER" "$FACTS_SH")"
assert_eq "$(get_kv "$out_det" branch)" "detached" "facts detached branch"
assert_eq "$(get_kv "$out_det" origin_main)" "missing" "facts missing origin_main"
assert_eq "$(get_kv "$out_det" behind_ahead)" "unknown" "facts detached behind_ahead"
pass "facts detached HEAD and missing origin/main"

repo_unborn="${MY_TMP}/repo-unborn"
init_repo "$repo_unborn"
out_unborn="$(cd "$repo_unborn" && "$RUNNER" "$FACTS_SH")"
assert_eq "$(get_kv "$out_unborn" head)" "unknown" "facts unborn head"
assert_eq "$(get_kv "$out_unborn" origin_main)" "missing" "facts unborn origin_main"
assert_eq "$(get_kv "$out_unborn" behind_ahead)" "unknown" "facts unborn behind_ahead"
pass "facts unborn repo"

stub_sccache="${MY_TMP}/bin-sccache"
sccache_marker="${MY_TMP}/sccache-was-called"
make_stub "$stub_sccache" "pgrep" 'exit 1'
make_stub "$stub_sccache" "sccache" "touch '${sccache_marker}'; exit 99"
out_sc="$(cd "$repo_normal" && PATH="${stub_sccache}:${PATH}" "$RUNNER" "$FACTS_SH")"
assert_eq "$(get_kv "$out_sc" sccache)" "stopped" "facts stopped sccache status"
if [ -e "$sccache_marker" ]; then
  fail "sccache was invoked even though pgrep failed"
fi
pass "facts stopped sccache is never invoked"

fake_target="${MY_TMP}/fake-target"
mkdir -p -- "$fake_target"
stub_du_timeout="${MY_TMP}/bin-du-timeout"
make_stub "$stub_du_timeout" "timeout" 'exit 124'
out_to="$(cd "$repo_normal" && CARGO_TARGET_DIR="$fake_target" PATH="${stub_du_timeout}:${PATH}" "$RUNNER" "$FACTS_SH")"
assert_eq "$(get_kv "$out_to" server_target_size)" "timeout" "facts du exit 124 -> timeout"

stub_du_err="${MY_TMP}/bin-du-err"
make_stub "$stub_du_err" "timeout" 'exit 2'
out_err="$(cd "$repo_normal" && CARGO_TARGET_DIR="$fake_target" PATH="${stub_du_err}:${PATH}" "$RUNNER" "$FACTS_SH")"
assert_eq "$(get_kv "$out_err" server_target_size)" "error" "facts du exit 2 -> error"

stub_du_ok="${MY_TMP}/bin-du-ok"
make_stub "$stub_du_ok" "timeout" "printf '4.2G\t/fake\n'"
out_ok="$(cd "$repo_normal" && CARGO_TARGET_DIR="$fake_target" PATH="${stub_du_ok}:${PATH}" "$RUNNER" "$FACTS_SH")"
assert_eq "$(get_kv "$out_ok" server_target_size)" "4.2G" "facts du exit 0 -> size"
pass "facts du timeout vs error vs success distinction"

stub_b1="${MY_TMP}/bin-b1"
make_stub "$stub_b1" "ps" '
printf "  201 /usr/local/bin/rustc\n"
i=1
while [ "$i" -le 5000 ]; do
  if [ $((i % 2)) -eq 0 ]; then
    printf "%d /bin/sleep\n" "$((1000 + i))"
  else
    printf "%d /bin/zsh\n" "$((1000 + i))"
  fi
  i=$((i + 1))
done
'
rc=0
PATH="${stub_b1}:${PATH}" "$RUNNER" "$QUIET_SH" --check-only || rc=$?
assert_eq "$rc" "1" "run-when-quiet B1 rustc before 5000 lines must be busy"
pass "run-when-quiet B1 SIGPIPE regression returns busy (1)"

stub_ps_fail="${MY_TMP}/bin-ps-fail"
make_stub "$stub_ps_fail" "ps" 'exit 1'
rc=0
PATH="${stub_ps_fail}:${PATH}" "$RUNNER" "$QUIET_SH" --check-only || rc=$?
assert_eq "$rc" "1" "run-when-quiet ps failure must fail closed as busy"
pass "run-when-quiet fail-closed when ps fails"

stub_quiet="${MY_TMP}/bin-quiet"
make_stub "$stub_quiet" "ps" '
printf "  100 /sbin/launchd\n"
printf "  200 /bin/zsh\n"
'
rc=0
PATH="${stub_quiet}:${PATH}" "$RUNNER" "$QUIET_SH" --check-only || rc=$?
assert_eq "$rc" "0" "run-when-quiet quiet check-only"
pass "run-when-quiet check-only returns 0 when quiet"

stub_trans="${MY_TMP}/bin-trans"
trans_count="${MY_TMP}/trans-count"
printf '0\n' > "$trans_count"
make_stub "$stub_trans" "ps" "
c=\$(cat '${trans_count}')
c=\$((c + 1))
printf '%s\n' \"\$c\" > '${trans_count}'
if [ \"\$c\" -eq 1 ]; then
  printf '  999 /usr/local/bin/rustc\n'
else
  printf '  100 /sbin/launchd\n'
fi
"
rc=0
trans_out="$(PATH="${stub_trans}:${PATH}" "$RUNNER" "$QUIET_SH" --quiet-secs 0 --poll-secs 1 --max-wait-secs 10 -- sh -c 'printf DONE; exit 42')" || rc=$?
assert_eq "$rc" "42" "run-when-quiet forwards exit code 42"
assert_eq "$trans_out" "DONE" "run-when-quiet runs command after quiet transition"
final_c="$(cat "$trans_count")"
[ "$final_c" -ge 2 ] || fail "expected at least 2 ps calls, got ${final_c}"
pass "run-when-quiet busy-to-quiet transition forwards exit code 42"

stub_busy="${MY_TMP}/bin-busy"
make_stub "$stub_busy" "ps" 'printf "  999 /usr/local/bin/cargo\n"'
rc=0
busy_out="$(PATH="${stub_busy}:${PATH}" "$RUNNER" "$QUIET_SH" --quiet-secs 0 --poll-secs 1 --max-wait-secs 1 -- sh -c 'printf NEVER' 2>/dev/null)" || rc=$?
if [ "$rc" -eq 0 ]; then
  fail "run-when-quiet timeout should exit non-zero"
fi
assert_eq "$busy_out" "" "run-when-quiet timeout must not run command"
pass "run-when-quiet max-wait-secs timeout exits non-zero"

printf 'PASS: %d tests\n' "$pass_count"
