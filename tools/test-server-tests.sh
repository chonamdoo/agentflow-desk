#!/usr/bin/env bash
set -euo pipefail

for name in "${!GIT_@}"; do
  unset "$name"
done

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/.." && pwd)"
RUNNER="${SERVER_TESTS_UNDER_TEST:-$SCRIPT_DIR/server-tests.sh}"
CONFIG="${SERVER_TESTS_CONFIG_UNDER_TEST:-$REPO_ROOT/server-rs/.config/nextest.toml}"

RAW_TMP_BASE="${TMPDIR:-/tmp}"
TMP_DIR="$(CDPATH= cd -- "$(mktemp -d "${RAW_TMP_BASE%/}/af-test-server-tests.XXXXXX")" && pwd -P)"
leftover() {
  local pid
  [ -f "$TMP_DIR/fake/hung" ] || return 0
  while read -r pid; do
    kill -KILL "$pid" 2>/dev/null || true
  done < "$TMP_DIR/fake/hung"
}
trap 'leftover; rm -rf "$TMP_DIR"' EXIT

FAKE_REPO="$TMP_DIR/repo"
FAKE_DIR="$TMP_DIR/fake"
FAKE_BIN="$TMP_DIR/bin"
OUT="$TMP_DIR/out"
EXTRA_TEST="af-protocol lib feature_discovery::tests::ts_gen_declarations_emit_expected_types"
SERVER_CRATE_REL="server-rs/crates/af-desk-server"
FAKE_CRATE="$FAKE_REPO/$SERVER_CRATE_REL"
CALLS="$FAKE_DIR/calls"
RAN="$FAKE_DIR/ran"
NESTED_BINARIES=(
  "af-desk-tools release_audit_gate"
  "af-desk-tools settings_effect_gate"
  "af-desk-tools prebuilt_test_binaries"
)
HELPER_BINS=(
  "af-skills-mcp desk-skills AFDESK_DESK_SKILLS_BIN af-skills-sync/tests/common/mod.rs"
  "af-journey-runner af-journey-runner AFDESK_JOURNEY_RUNNER_BIN af-desk-server/tests/qa_codemode_mcp_e2e.rs"
  "af-qa-node qa-node AFDESK_QA_NODE_BIN af-desk-server/tests/s8_bundle_5/qa_node_report_evidence_real_node_e2e.rs"
  "af-desk-tools af-skill-eval-loop AF_SKILL_EVAL_LOOP_BIN af-desk-server/tests/oncall_repro_e2e.rs"
)
for entry in "${HELPER_BINS[@]}"; do
  read -r pkg binary variable helper <<< "$entry"
  for needle in "\"$variable\"" "\"$pkg\"" "\"$binary\""; do
    grep -qF -- "$needle" "$REPO_ROOT/server-rs/crates/$helper" \
      || { echo "FAIL: test helper $helper does not mention $needle" >&2; exit 1; }
  done
done
mkdir -p "$FAKE_REPO/tools" "$FAKE_BIN" "$TMP_DIR/target" "$TMP_DIR/scratch"
REAL_GIT="$(command -v git)"
SHIM_GIT="$TMP_DIR/shim/git"
DIRECT_GIT="$TMP_DIR/direct/git"
mkdir -p "$TMP_DIR/shim" "$TMP_DIR/direct"
for wrapper in "$SHIM_GIT" "$DIRECT_GIT"; do
  printf '#!/bin/sh\nexec "%s" "$@"\n' "$REAL_GIT" > "$wrapper"
  chmod +x "$wrapper"
done
cat > "$DIRECT_GIT" <<SH
#!/bin/sh
if [ "\${1:-}" = --exec-path ] && [ -n "\${FAKE_DIR:-}" ]; then
  echo "\$0" >> "\$FAKE_DIR/exec-path"
  case "\${FAKE_EXEC_PATH:-}:\$0" in
    by-location:*) dirname "\$0"; exit 0 ;;
    link-fails:*/git-bin/git) "$REAL_GIT" --exec-path; exit 1 ;;
    real-fails:*/direct/git) "$REAL_GIT" --exec-path; exit 1 ;;
  esac
fi
exec "$REAL_GIT" "\$@"
SH
for line in GIT_SHIM=/usr/bin/git XCRUN_BIN=/usr/bin/xcrun VOLUMES_DIR=/Volumes MEMORY_DISK_DIR=/var/tmp; do
  [ "$(grep -cx "$line" "$RUNNER")" = 1 ] || { echo "FAIL: runner does not set $line" >&2; exit 1; }
done
sed -e "s|^GIT_SHIM=/usr/bin/git\$|GIT_SHIM=$SHIM_GIT|" \
  -e "s|^XCRUN_BIN=/usr/bin/xcrun\$|XCRUN_BIN=$FAKE_BIN/xcrun|" \
  -e "s|^VOLUMES_DIR=/Volumes\$|VOLUMES_DIR=$TMP_DIR/volumes|" \
  -e "s|^MEMORY_DISK_DIR=/var/tmp\$|MEMORY_DISK_DIR=$TMP_DIR/mem-link|" \
  "$RUNNER" > "$FAKE_REPO/tools/server-tests.sh"
git init -q "$FAKE_REPO"
git -C "$FAKE_REPO" config core.excludesFile /dev/null
git -C "$FAKE_REPO" config core.hooksPath /dev/null
git -C "$FAKE_REPO" config core.trustctime false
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

step() {
  local entry peer waited=0
  while [ -n "${FAKE_WAIT_FILE:-}" ] && [ ! -f "$FAKE_WAIT_FILE" ]; do
    [ "$waited" -lt 200 ] || exit 1
    sleep 0.05
    waited=$((waited + 1))
  done
  echo "begin $1" >> "$FAKE_DIR/timeline"
  : > "$FAKE_DIR/began.$1"
  case " ${FAKE_HANG:-} " in
    *" $1 "*)
      [ -z "${FAKE_IGNORE_TERM:-}" ] || trap '' TERM
      sleep 300 &
      echo "$$" >> "$FAKE_DIR/hung"
      echo "$!" >> "$FAKE_DIR/hung"
      wait
      ;;
  esac
  for entry in ${FAKE_MEET:-}; do
    [ "${entry%%:*}" = "$1" ] || continue
    peer="${entry#*:}"
    waited=0
    while [ ! -f "$FAKE_DIR/began.$peer" ]; do
      if [ "$waited" -ge 100 ]; then
        echo "no overlap: $1 did not see $peer" >> "$FAKE_DIR/calls"
        exit 9
      fi
      sleep 0.1
      waited=$((waited + 1))
    done
  done
  case " ${FAKE_SLOW:-} " in *" $1 "*) sleep 1 ;; esac
}

finished() {
  echo "end $1" >> "$FAKE_DIR/timeline"
}

select_tests() {
  local expr="" packages=" " targets="" previous="" arg condition
  for arg in "$@"; do
    case "$previous" in
      -p) packages="$packages$arg " ;;
      -E) expr="$arg" ;;
      --test) targets="$targets $arg " ;;
    esac
    case "$arg" in --lib | --bins) targets="$targets $arg " ;; esac
    previous="$arg"
  done
  condition="$(printf '%s' "$expr" | sed -E \
    -e 's/test\(\/([^\/]*)\/\)/(name ~ \/\1\/)/g' \
    -e 's/package\(=([^()]*)\)/(pkg=="\1")/g' \
    -e 's/kind\(([a-z]+)\)/(kind=="\1")/g' \
    -e 's/binary\(=([^()]*)\)/(bin=="\1")/g' \
    -e 's/test\(~([^()]*)\)/index(name,"\1")/g' \
    -e 's/ & / \&\& /g' -e 's/ \| / || /g' -e 's/not \(/!(/g')"
  awk -v packages="$packages" -v targets="$targets" "{ pkg = \$1; kind = \$2; bin = \$3; name = \$4 }
    { built = targets == \"\" \
        || (kind == \"lib\" && index(targets, \" --lib \")) \
        || (kind == \"bin\" && index(targets, \" --bins \")) \
        || (kind == \"test\" && index(targets, \" \" bin \" \")) }
    built && index(packages, \" \" pkg \" \") && ($condition) {
      id = pkg
      if (kind == \"test\") id = pkg \"::\" bin
      if (kind == \"bin\") id = pkg \"::bin/\" bin
      print id, name
    }" "$FAKE_DIR/universe"
}

case "$command" in
  warm-stub)
    group="$1"
    part="$2"
    shift 2
    echo "warm-exec $group-$part $*" >> "$FAKE_DIR/calls"
    if [ "$part" = a ]; then
      step "warm-$group"
      [ "${FAKE_FAIL_WARM:-}" != "$group" ] || exit 101
      finished "warm-$group"
    else
      [ "${FAKE_FAIL_WARM:-}" != "$group" ] && [ "${FAKE_FAIL_WARM_B:-}" != "$group" ] || exit 101
    fi
    ;;
  metadata)
    echo "metadata $args" >> "$FAKE_DIR/calls"
    step metadata
    [ -z "${FAKE_FAIL_METADATA:-}" ] || exit 101
    printf '{"target_directory":"%s","packages":%s}\n' "${CARGO_TARGET_DIR:-$PWD/server-rs/target}" \
      "$(cat "$FAKE_DIR/packages" 2>/dev/null || echo '[]')"
    finished metadata
    ;;
  nextest)
    action="$1"
    case "$action" in
      --version)
        [ -z "${FAKE_NO_NEXTEST:-}" ] || { echo "error: no such command: nextest" >&2; exit 101; }
        echo "cargo-nextest 0.0.0"
        ;;
      list)
        case "$args" in
          *"--list-type binaries-only --message-format json"*)
            group=other
            case "$args" in *"--features af-desk-server/test-support"*) group=server ;; esac
            echo "nextest build $group $args" >> "$FAKE_DIR/calls"
            echo "buildenv nextest-$group builddir=${CARGO_BUILD_BUILD_DIR:-}" >> "$FAKE_DIR/calls"
            echo "sccache nextest-$group wrapper=${RUSTC_WRAPPER+set}:${RUSTC_WRAPPER:-} devinc=${CARGO_PROFILE_DEV_INCREMENTAL:-} testinc=${CARGO_PROFILE_TEST_INCREMENTAL:-} devcgu=${CARGO_PROFILE_DEV_CODEGEN_UNITS:-} testcgu=${CARGO_PROFILE_TEST_CODEGEN_UNITS:-} inc=${SCCACHE_ALLOW_INCREMENTAL:-} ioerr=${SCCACHE_IGNORE_SERVER_IO_ERROR:-} cargoi=${CARGO_INCREMENTAL:-} cargobi=${CARGO_BUILD_INCREMENTAL:-}" >> "$FAKE_DIR/calls"
            step "build-$group"
            [ "${FAKE_FAIL_BUILD_GROUP:-}" != "$group" ] || exit 101
            if [ "${FAKE_EMPTY_LIST:-}" != "$group" ]; then
              warm_a="$FAKE_DIR/warm-$group-a"
              warm_b="$FAKE_DIR/warm $group-b"
              printf '#!/bin/sh\nexec "%s" warm-stub "%s" a "$@"\n' "$0" "$group" > "$warm_a"
              printf '#!/bin/sh\nexec "%s" warm-stub "%s" b "$@"\n' "$0" "$group" > "$warm_b"
              chmod +x "$warm_a" "$warm_b"
              if [ "${FAKE_EMPTY_WARM:-}" = "$group" ]; then
                jq -cn --arg t "${CARGO_TARGET_DIR:-$PWD/server-rs/target}" --arg a "$args" \
                  '{target:$t,args:$a,"rust-binaries":{}}'
              else
                jq -cn --arg t "${CARGO_TARGET_DIR:-$PWD/server-rs/target}" --arg a "$args" \
                  --arg wa "$warm_a" --arg wb "$warm_b" --arg g "$group" \
                  '{target:$t,args:$a,"rust-binaries":{($g+"::a"):{"binary-path":$wa},($g+"::b"):{"binary-path":$wb}}}'
              fi
            fi
            finished "build-$group"
            ;;
          *)
            echo "nextest list $args" >> "$FAKE_DIR/calls"
            if [ "${FAKE_INVOKE_GROUP:-}" = list ] && [ -n "${FAKE_INVOKE_CLI:-}" ]; then
              NEXTEST_TEST_NAME="${FAKE_INVOKE_TEST:-}" "$FAKE_INVOKE_CLI" >/dev/null 2>&1 || true
            fi
            select_tests "$@"
            [ -z "${FAKE_LEAK:-}" ] || echo "$FAKE_LEAK"
            ;;
        esac
        ;;
      run)
        case " $args " in
          *" -p "* | *" --features "* | *" --test "* | *" --lib "* | *" --locked "* | *" --manifest-path "*)
            echo "error: build reuse cannot be combined with build options" >&2
            exit 2
            ;;
        esac
        expr="" group="" metadata="" binaries="" config_file="" previous=""
        for arg in "$@"; do
          case "$previous" in
            -E) expr="$arg" ;;
            --profile) group="$arg" ;;
            --cargo-metadata) metadata="$arg" ;;
            --binaries-metadata) binaries="$arg" ;;
            --config-file) config_file="$arg" ;;
          esac
          previous="$arg"
        done
        [ -s "$metadata" ] && [ -s "$binaries" ] || exit 96
        junit_store="$PWD/server-rs/target/nextest"
        if [ -n "$config_file" ]; then
          [ -f "$config_file" ] && [ -r "$config_file" ] || exit 96
          junit_store="$(python3 -c '
import json, pathlib, re, sys
text = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
try:
    import tomllib
except ModuleNotFoundError:
    tomllib = None
if tomllib is not None:
    store_dir = tomllib.loads(text).get("store", {}).get("dir")
else:
    m = re.search(r"(?ms)^\[store\]\s*$.*?^\s*dir\s*=\s*(\"(?:\\.|[^\"])*\")", text)
    store_dir = json.loads(m.group(1)) if m else None
if not isinstance(store_dir, str) or not store_dir:
    sys.exit("missing store.dir")
print(store_dir)
' "$config_file")" || exit 96
        fi
        echo "nextest run $group $args" >> "$FAKE_DIR/calls"
        echo "configfile $group $config_file" >> "$FAKE_DIR/calls"
        echo "storedir $group $junit_store" >> "$FAKE_DIR/calls"
        echo "pathfirst $group ${PATH%%:*}" >> "$FAKE_DIR/calls"
        echo "livedisc $group ${AFDESK_DISABLE_LIVE_MODEL_DISCOVERY:-}" >> "$FAKE_DIR/calls"
        env | awk '/^(AFDESK_TEST_DISCOVERY_BIN_|AFDESK_TEST_PROVIDER_BIN=|AFDESK_ISOLATED_BIN_DIR=)/ { print }' | LC_ALL=C sort | sed "s/^/bypassenv $group /" >> "$FAKE_DIR/calls"
        if [ "${FAKE_INVOKE_GROUP:-}" = "$group" ] && [ -n "${FAKE_INVOKE_CLI:-}" ]; then
          if [ -n "${FAKE_INVOKE_CWD:-}" ]; then
            (cd "$FAKE_INVOKE_CWD" && NEXTEST_TEST_NAME="${FAKE_INVOKE_TEST:-}" "$FAKE_INVOKE_CLI" >/dev/null 2>&1 || true)
          elif [ -n "${FAKE_INVOKE_EXACT:-}" ]; then
            bash -c 'NEXTEST_TEST_NAME="" "$1" >/dev/null 2>&1 || true' _ "$FAKE_INVOKE_CLI" --exact "$FAKE_INVOKE_EXACT"
          else
            NEXTEST_TEST_NAME="${FAKE_INVOKE_TEST:-}" "$FAKE_INVOKE_CLI" >/dev/null 2>&1 || true
          fi
        fi
        echo "$group $(command -v git) -> $(readlink "$(command -v git)" || true)" >> "$FAKE_DIR/git"
        case ":$PATH:" in */git-bin:*) echo "path-has-git-bin" >> "$FAKE_DIR/git" ;; esac
        ! compgen -G "$FAKE_ROOT/scratch/af-server-tests.*/git-bin" > /dev/null || echo "git-bin-exists" >> "$FAKE_DIR/git"
        echo "$group mode=$(ls -ld "${TMPDIR:-/}" | cut -c1-10)" >> "$FAKE_DIR/mode"
        echo "$group TMPDIR=${TMPDIR:-} DB=${AFDESK_TEST_DB_TEMPLATE_DIR:-}" >> "$FAKE_DIR/env"
        lists="" files=()
        [ -z "${AFDESK_TEST_BINARIES:-}" ] || IFS=':' read -r -a files <<< "$AFDESK_TEST_BINARIES"
        for file in ${files[@]+"${files[@]}"}; do
          state=missing
          [ ! -s "$file" ] || state=ready
          lists="${lists:+$lists:}${file##*/}=$state"
        done
        echo "testbinaries $group $lists" >> "$FAKE_DIR/calls"
        echo "tree $group ${AFDESK_TEST_BINARIES_TREE:-}" >> "$FAKE_DIR/calls"
        echo "fake output-begin $group"
        [ "$group" != nested ] || [ -z "${FAKE_JUNIT_XML:-}" ] || echo "test result: ok. 99 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out"
        step "run-$group"
        echo "fake output-end $group"
        target="$(jq -r '.target' "$binaries")"
        build_args="$(jq -r '.args' "$binaries")"
        select_tests $build_args -E "$expr" | sed "s/^/$group /" >> "$FAKE_DIR/ran"
        echo "env $group AFDESK=${AFDESK_SERVER_BIN:-} AF_DESK=${AF_DESK_SERVER_BIN:-}" >> "$FAKE_DIR/calls"
        echo "targetdir $group ${CARGO_TARGET_DIR:-$PWD/server-rs/target}" >> "$FAKE_DIR/calls"
        echo "buildenv run-$group builddir=${CARGO_BUILD_BUILD_DIR:-}" >> "$FAKE_DIR/calls"
        echo "sccache run-$group wrapper=${RUSTC_WRAPPER+set}:${RUSTC_WRAPPER:-}" >> "$FAKE_DIR/calls"
        echo "template $group ${AFDESK_TEST_DB_TEMPLATE_DIR:-} $(ls -ld "${AFDESK_TEST_DB_TEMPLATE_DIR:-}" 2>/dev/null | cut -c1-10)" >> "$FAKE_DIR/calls"
        [ -z "${AFDESK_SERVER_BIN:-}" ] || [ ! -f "$AFDESK_SERVER_BIN" ] || echo "bin-exists $group" >> "$FAKE_DIR/calls"
        for variable in AFDESK_DESK_SKILLS_BIN AFDESK_JOURNEY_RUNNER_BIN AFDESK_QA_NODE_BIN AF_SKILL_EVAL_LOOP_BIN; do
          value="${!variable:-}"
          holds=""
          [ ! -x "$value" ] || holds="$(cat "$value")"
          echo "helper $group $variable=$value holds=$holds" >> "$FAKE_DIR/calls"
        done
        if [ "${FAKE_STORE_DENIED_GROUP:-}" = "$group" ]; then
          echo "error: failed to create store dir at \`$junit_store/$group\`" >&2
          echo "Caused by: Permission denied (os error 13)" >&2
          finished "run-$group"
          exit 96
        fi
        mkdir -p "$junit_store/$group"
        if [ "${FAKE_SKIP_JUNIT_GROUP:-}" = "$group" ]; then
          rm -f "$junit_store/$group/junit.xml"
        elif [ -n "${FAKE_JUNIT_DIR:-}" ] && [ -f "$FAKE_JUNIT_DIR/$group/junit.xml" ]; then
          cp "$FAKE_JUNIT_DIR/$group/junit.xml" "$junit_store/$group/junit.xml"
        elif [ -n "${FAKE_JUNIT_XML:-}" ]; then
          case "$group" in
            server) printf '<testsuites name="nextest-run" tests="6" failures="0" errors="0">\n  <testsuite name="s" tests="6" disabled="1" errors="0" failures="0"/>\n</testsuites>\n' > "$junit_store/$group/junit.xml" ;;
            other) printf '<testsuites name="nextest-run" tests="8" failures="0" errors="0">\n  <testsuite name="o" tests="8" disabled="0" errors="0" failures="0"/>\n</testsuites>\n' > "$junit_store/$group/junit.xml" ;;
            nested) printf '<testsuites name="nextest-run" tests="4" failures="1" errors="0">\n  <testsuite name="n" tests="4" disabled="0" errors="0" failures="1"/>\n</testsuites>\n' > "$junit_store/$group/junit.xml" ;;
          esac
        elif [ -n "${FAKE_JUNIT_CASES:-}" ]; then
          case "$group" in
            server)
              {
                printf '<testsuites name="nextest-run" tests="6" failures="0" errors="0"><testsuite name="s" tests="6" errors="0" failures="0">'
                for sec in 1.5 14.2 3.3 8.8 11.1 2.2; do
                  printf '<testcase classname="af-desk-server::all" name="srv_%s" time="%s"/>' "$sec" "$sec"
                done
                printf '</testsuite></testsuites>\n'
              } > "$junit_store/$group/junit.xml"
              ;;
            other)
              {
                printf '<testsuites name="nextest-run" tests="6" failures="0" errors="0"><testsuite name="o" tests="6" errors="0" failures="0">'
                for sec in 0.5 9.9 4.4 12.7 6.6 5.5; do
                  printf '<testcase classname="af-protocol" name="oth_%s" time="%s"/>' "$sec" "$sec"
                done
                printf '</testsuite></testsuites>\n'
              } > "$junit_store/$group/junit.xml"
              ;;
            nested)
              printf '<testsuites name="nextest-run" tests="1" failures="0" errors="0"><testsuite name="n" tests="1" errors="0" failures="0"><testcase classname="af-desk-tools::prebuilt_test_binaries" name="nst_7.7" time="7.7"/></testsuite></testsuites>\n' > "$junit_store/$group/junit.xml"
              ;;
          esac
        elif [ -n "${FAKE_JUNIT_ROUNDING:-}" ]; then
          if [ "$group" = server ]; then
            printf '<testsuites name="nextest-run" tests="2" failures="0" errors="0"><testsuite name="s" tests="2" errors="0" failures="0"><testcase classname="af-desk-server::all" name="earlier_raw" time="1.0001"/><testcase classname="af-desk-server::all" name="later_raw" time="1.0004"/></testsuite></testsuites>\n' > "$junit_store/$group/junit.xml"
          else
            printf '<testsuites name="%s" tests="0" failures="0" errors="0"/>\n' "$group" > "$junit_store/$group/junit.xml"
          fi
        else
          printf '<testsuites name="%s" tests="0" failures="0" errors="0"/>\n' "$group" > "$junit_store/$group/junit.xml"
        fi
        if [ "${FAKE_UNREADABLE_JUNIT_GROUP:-}" = "$group" ] && [ -f "$junit_store/$group/junit.xml" ]; then
          chmod 000 "$junit_store/$group/junit.xml"
        fi
        finished "run-$group"
        [ "${FAKE_FAIL_GROUP:-}" != "$group" ] || exit 100
        ;;
    esac
    ;;
  build)
    echo "build $args" >> "$FAKE_DIR/calls"
    name="$(printf '%s\n' "$args" | sed -n 's/.* --bin \([^ ]*\).*/\1/p')"
    output="$(printf '%s\n' "$args" | sed -n 's/.* --target-dir \([^ ]*\).*/\1/p')"
    label="$name"
    [ "$name" != af-desk-server ] || label=plain
    step "$label"
    echo "buildenv $label builddir=${CARGO_BUILD_BUILD_DIR:-}" >> "$FAKE_DIR/calls"
    [ "${FAKE_FAIL_BUILD:-}" != "$name" ] || exit 101
    [ "${FAKE_NO_ARTIFACT:-}" != "$name" ] || exit 0
    output="${output:-${CARGO_TARGET_DIR:-$PWD/server-rs/target}}"
    mkdir -p "$output"
    echo "$name" > "$output/$name"
    [ "$label" != plain ] || cat > "$output/$name" <<'BIN'
#!/bin/sh
echo "begin exec-plain" >> "$FAKE_DIR/timeline"
echo "ran $0 $*" >> "$FAKE_DIR/calls"
echo "end exec-plain" >> "$FAKE_DIR/timeline"
BIN
    chmod +x "$output/$name"
    printf '{"reason":"compiler-artifact","target":{"kind":["bin"],"name":"%s"},"executable":"%s"}\n' "$name" "$output/$name"
    finished "$label"
    ;;
  test)
    echo "test $args" >> "$FAKE_DIR/calls"
    pkg="$(printf '%s\n' "$args" | sed -n 's/.* -p \([^ ]*\).*/\1/p')"
    case " $args " in
      *" -- --list "*)
        case "$args" in
          *"--features synthetic-provider"* | *"--features extra"*)
            echo "listdir $pkg $CARGO_TARGET_DIR" >> "$FAKE_DIR/calls"
            echo "featurebuilddir list-$pkg ${CARGO_BUILD_BUILD_DIR:-}" >> "$FAKE_DIR/calls"
            step "list-feature-$pkg"
            cat "$FAKE_DIR/feature-$pkg"
            finished "list-feature-$pkg"
            ;;
          *) cat "$FAKE_DIR/cargo-$pkg" ;;
        esac
        [ "${FAKE_FAIL_LIST:-}" != "$pkg" ] || exit 101
        ;;
      *)
        echo "featureenv $pkg target=$CARGO_TARGET_DIR binaries=${AFDESK_TEST_BINARIES:-} server=${AFDESK_SERVER_BIN:-}" >> "$FAKE_DIR/calls"
        echo "featurebuilddir run-$pkg ${CARGO_BUILD_BUILD_DIR:-}" >> "$FAKE_DIR/calls"
        step "feature-$pkg"
        passed=1 failed=0 status=0
        for spec in ${FAKE_FEATURE_PASSED:-}; do
          [ "${spec%%:*}" != "$pkg" ] || passed="${spec#*:}"
        done
        [ "${FAKE_EMPTY_FEATURE:-}" != "$pkg" ] || passed=0
        [ "${FAKE_FAIL_FEATURE:-}" != "$pkg" ] || { failed=1 status=101; }
        echo "fake feature output $pkg"
        echo "test result: ok. $passed passed; $failed failed; 1 ignored; 0 measured; 0 filtered out"
        finished "feature-$pkg"
        exit "$status"
        ;;
    esac
    ;;
esac
SH
chmod +x "$FAKE_BIN/cargo"

cat > "$FAKE_BIN/getconf" <<'SH'
#!/usr/bin/env bash
[ "$*" = "_NPROCESSORS_ONLN" ] || exit 2
[ -z "${FAKE_CPUS_FAIL:-}" ] || exit 1
echo "${FAKE_CPUS-18}"
SH
chmod +x "$FAKE_BIN/getconf"

cat > "$FAKE_BIN/uname" <<'SH'
#!/usr/bin/env bash
[ "$*" = "-s" ] || exit 2
echo "${FAKE_UNAME:-Linux}"
SH
chmod +x "$FAKE_BIN/uname"

cat > "$FAKE_BIN/sysctl" <<'SH'
#!/usr/bin/env bash
[ "$*" = "-n hw.memsize" ] || exit 2
echo "${FAKE_MEMSIZE:-68719476736}"
SH
chmod +x "$FAKE_BIN/sysctl"

cat > "$FAKE_BIN/ps" <<'SH'
#!/bin/sh
[ -z "${FAKE_NO_PS:-}" ] || exit 1
exec /bin/ps "$@"
SH
chmod +x "$FAKE_BIN/ps"
cat > "$FAKE_BIN/mount" <<'SH'
#!/usr/bin/env bash
[ "$#" -eq 0 ] || exit 2
cat "$FAKE_DIR/mounts" 2>/dev/null || true
SH
chmod +x "$FAKE_BIN/mount"

cat > "$FAKE_BIN/hdiutil" <<'SH'
#!/usr/bin/env bash
echo "hdiutil $*" >> "$FAKE_DIR/disks"
case "$1 $2" in
  "attach -nomount")
    [ -z "${FAKE_ATTACH_FAIL:-}" ] || exit 1
    echo "${FAKE_ATTACH_OUTPUT:-/dev/disk9   }"
    exit "${FAKE_ATTACH_STATUS:-0}"
    ;;
  "detach /dev/disk"*)
    if [ -n "${FAKE_DETACH_WAIT_FILE:-}" ]; then
      : > "$FAKE_DIR/detaching"
      waited=0
      while [ ! -f "$FAKE_DETACH_WAIT_FILE" ]; do
        [ "$waited" -lt 200 ] || exit 1
        sleep 0.05
        waited=$((waited + 1))
      done
    fi
    [ -z "${FAKE_DETACH_FAIL:-}" ] || exit 1
    echo "detach-disk" >> "$FAKE_DIR/timeline"
    [ -f "$FAKE_DIR/mounts" ] || exit 0
    while read -r device _ point _; do
      [ "$2" = "$device" ] || [ "$2" = /dev/disk9 ] || continue
      case "$point" in "$FAKE_ROOT"/*) rm -rf "$point"/* "$point"/.[!.]* ;; esac
    done < "$FAKE_DIR/mounts"
    awk -v device="$2" 'device != "/dev/disk9" && $1 != device' "$FAKE_DIR/mounts" > "$FAKE_DIR/mounts.next"
    mv "$FAKE_DIR/mounts.next" "$FAKE_DIR/mounts"
    ;;
  *) exit 2 ;;
esac
SH
chmod +x "$FAKE_BIN/hdiutil"

cat > "$FAKE_BIN/diskutil" <<'SH'
#!/usr/bin/env bash
echo "diskutil $*" >> "$FAKE_DIR/disks"
case "$1" in
  eraseDisk)
    [ "$2 $4" = "APFS /dev/disk9" ] || exit 2
    [ -z "${FAKE_ERASE_FAIL:-}" ] || exit 1
    [ -n "${FAKE_NO_VOLUME:-}" ] || echo "/dev/disk11s1 on $FAKE_ROOT/volumes/$3 (apfs, local)" >> "$FAKE_DIR/mounts"
    ;;
  unmount)
    [ "$2" = /dev/disk11s1 ] || exit 2
    [ -z "${FAKE_UNMOUNT_FAIL:-}" ] || exit 1
    : > "$FAKE_DIR/mounts"
    ;;
  mount)
    [ "$2 $3 $5" = "nobrowse -mountPoint /dev/disk11s1" ] || exit 2
    [ -z "${FAKE_MOUNT_FAIL:-}" ] || exit 1
    chmod 755 "$4"
    echo "/dev/disk11s1 on $(cd "$4" && pwd -P) (apfs, local, nobrowse)" >> "$FAKE_DIR/mounts"
    ;;
  *) exit 2 ;;
esac
SH
chmod +x "$FAKE_BIN/diskutil"

cat > "$FAKE_BIN/xcrun" <<'SH'
#!/usr/bin/env bash
[ "$*" = "-f git" ] || exit 2
echo "xcrun" >> "$FAKE_DIR/xcrun"
[ -z "${FAKE_XCRUN_FAIL:-}" ] || exit 1
echo "$FAKE_XCRUN_GIT"
SH
chmod +x "$FAKE_BIN/xcrun"

cat > "$FAKE_BIN/find" <<'SH'
#!/usr/bin/env bash
args=() previous="" aged=0
for arg in "$@"; do
  if [ "$arg" = -cmin ]; then
    args+=(-mmin)
  else
    [ "$previous" != -cmin ] || [ "$arg" != +60 ] || aged=1
    args+=("$arg")
  fi
  previous="$arg"
done
[ "$aged" -eq 1 ] || { echo "fake find: -cmin +60 is missing: $*" >&2; exit 97; }
echo "find-cmin $1" >> "$FAKE_DIR/calls"
exec /usr/bin/find "${args[@]}"
SH
chmod +x "$FAKE_BIN/find"

artifact() {
  printf '{"reason":"compiler-artifact","target":{"kind":["%s"],"name":"%s"},"executable":"/t/debug/deps/%s"}\n' "$1" "$2" "$3"
}

merged_list() {
  local name
  {
    printf '#[path = "../common/codemode.rs"]\nmod support;\n\n'
    for name in "$@"; do
      printf '#[path = "../%s.rs"]\nmod %s;\n' "$name" "$name"
    done
  } > "$FAKE_CRATE/tests/suite/all.rs"
}

server_layout() {
  local name
  rm -rf "$FAKE_CRATE"
  mkdir -p "$FAKE_CRATE/tests/suite" "$FAKE_CRATE/tests/common"
  printf '[[test]]\nname = "gated"\nrequired-features = ["extra-feature"]\n\n[[test]]\nname = "all"\npath = "tests/suite/all.rs"\ntest = false\n' \
    > "$FAKE_CRATE/Cargo.toml"
  for name in alpha extra gated qa_codemode_mcp_e2e qa_node_report_evidence_real_node_e2e stray; do
    : > "$FAKE_CRATE/tests/$name.rs"
  done
  : > "$FAKE_CRATE/tests/common/codemode.rs"
  merged_list alpha extra qa_codemode_mcp_e2e
}

provider_registry_fixtures() {
  local prov_dir="$FAKE_REPO/server-rs/crates/af-desk-server/src/providers"
  local pol_dir="$FAKE_REPO/server-rs/crates/af-policy/src"
  rm -rf "$prov_dir" "$pol_dir"
  mkdir -p "$prov_dir" "$pol_dir"
  cat > "$prov_dir/mod.rs" <<'RS'
use self::alpha::AlphaAdapter;
use self::beta::BetaAdapter;

supported_providers! {
    Alpha => AlphaAdapter,
    #[cfg(feature = "extra-provider")]
    Beta => BetaAdapter,
}
RS
  cat > "$prov_dir/alpha.rs" <<'RS'
impl ProviderAdapter for AlphaAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "alpha",
        binary_name: "alpha-cli",
    };
}
RS
  cat > "$prov_dir/beta.rs" <<'RS'
impl ProviderAdapter for BetaAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "beta-local",
        binary_name: "beta-cli",
    };
}
RS
  cat > "$pol_dir/providers.rs" <<'RS'
provider_registry! {
    Alpha => ProviderRegistration {
        id: "alpha",
    },
    #[cfg(feature = "extra-provider")]
    Beta => ProviderRegistration {
        id: "beta-local",
    },
}
RS
}

reset_fixtures() {
  chmod -R u+w "$TMP_DIR/target/nextest" 2>/dev/null || true
  rm -rf "$FAKE_REPO/server-rs/.config" "$FAKE_REPO/server-rs/target"
  server_layout
  provider_registry_fixtures
  mkdir -p "$FAKE_REPO/server-rs/.config"
  cp "$REPO_ROOT/server-rs/.config/nextest.toml" "$FAKE_REPO/server-rs/.config/nextest.toml"
  rm -rf "$FAKE_DIR" "$TMP_DIR/scratch" "$TMP_DIR/volumes" "$TMP_DIR/mem" "$TMP_DIR/mem-link" "$TMP_DIR/elsewhere"
  rm -rf "$TMP_DIR/target/nextest"
  mkdir -p "$TMP_DIR/scratch" "$TMP_DIR/volumes" "$TMP_DIR/mem" "$TMP_DIR/elsewhere"
  ln -s "$TMP_DIR/mem" "$TMP_DIR/mem-link"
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
af-desk-server test all alpha::a_test
af-desk-server bin desk-doctor doctor_test
af-desk-server lib - one::lib_test
af-desk-server test all qa_codemode_mcp_e2e::codemode_test
af-desk-server test all extra::extra_test
af-desk-server test qa_node_report_evidence_real_node_e2e node_test
af-desk-server test stray stray_test
af-protocol lib - z_test
af-protocol lib - feature_discovery::tests::ts_gen_declarations_emit_expected_types
af-review-gate lib - gate_test
af-review-gate bin af-review-gate gate_test
af-desk-tools test feature_map_cli map_test
af-desk-tools test release_audit_gate audit_test
af-desk-tools test settings_effect_gate effect_test
af-desk-tools test prebuilt_test_binaries prebuilt_test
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
    artifact test prebuilt_test_binaries prebuilt_test_binaries-15
    printf '     Running tests/feature_map_cli.rs (t/debug/deps/feature_map_cli-9)\n'
    printf 'map_test: test\n'
    printf '     Running tests/release_audit_gate.rs (t/debug/deps/release_audit_gate-10)\n'
    printf 'audit_test: test\n'
    printf '     Running tests/settings_effect_gate.rs (t/debug/deps/settings_effect_gate-11)\n'
    printf 'effect_test: test\n'
    printf '     Running tests/prebuilt_test_binaries.rs (t/debug/deps/prebuilt_test_binaries-15)\n'
    printf 'prebuilt_test: test\n'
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
    artifact test gated gated-20
    printf '     Running tests/gated.rs (t/debug/deps/gated-20)\n'
    printf 'gated_test: test\n'
  } > "$FAKE_DIR/feature-af-desk-server"
  {
    artifact lib af_protocol af_protocol-21
    printf '     Running unittests src/lib.rs (t/debug/deps/af_protocol-21)\n'
    printf 'one::extra_test: test\n'
  } > "$FAKE_DIR/feature-af-protocol"
  {
    artifact lib af_review_gate af_review_gate-5
    artifact bin af-review-gate af_review_gate-6
    printf '     Running unittests src/lib.rs (t/debug/deps/af_review_gate-5)\n'
    printf 'gate_test: test\n'
    printf '     Running unittests src/main.rs (t/debug/deps/af_review_gate-6)\n'
    printf 'gate_test: test\n'
  } > "$FAKE_DIR/cargo-af-review-gate"
}

add_ssot_line() {
  printf 'TEST|server-rs/Cargo.toml|%s\n' "$1" >> "$FAKE_DIR/ssot"
}

db_fixtures() {
  local crate="$FAKE_REPO/server-rs/crates/af-desk-db" name
  reset_fixtures
  mkdir -p "$crate/tests/suite"
  for name in ledger lonely rooms; do
    : > "$crate/tests/$name.rs"
  done
  printf '#[path = "../%s.rs"]\nmod %s;\n' ledger ledger rooms rooms > "$crate/tests/suite/all.rs"
  add_ssot_line "af-desk-db|flags:--lib+--test+ledger+--test+lonely+--test+rooms"
  cat >> "$FAKE_DIR/universe" <<'UNIVERSE'
af-desk-db lib - db_lib_test
af-desk-db test all ledger::ledger_test
af-desk-db test all rooms::rooms_test
af-desk-db test ledger ledger_test
af-desk-db test lonely lonely_test
af-desk-db test rooms rooms_test
UNIVERSE
  {
    artifact lib af_desk_db af_desk_db-30
    artifact test ledger ledger-31
    artifact test lonely lonely-32
    artifact test rooms rooms-33
    printf '     Running unittests src/lib.rs (t/debug/deps/af_desk_db-30)\ndb_lib_test: test\n'
    printf '     Running tests/ledger.rs (t/debug/deps/ledger-31)\nledger_test: test\n'
    printf '     Running tests/lonely.rs (t/debug/deps/lonely-32)\nlonely_test: test\n'
    printf '     Running tests/rooms.rs (t/debug/deps/rooms-33)\nrooms_test: test\n'
  } > "$FAKE_DIR/cargo-af-desk-db"
  packages_from_universe
  jq -c '. + [{name: "af-elsewhere", targets: [{kind: ["test"], name: "elsewhere"}]}]
    | map(if .name == "af-skills-sync"
      then .targets += [{kind: ["test"], name: "needs_extra", "required-features": ["extra"]}]
      else . end)' "$FAKE_DIR/packages" > "$FAKE_DIR/packages.next"
  mv "$FAKE_DIR/packages.next" "$FAKE_DIR/packages"
}

packages_from_universe() {
  awk '$2 == "test" { print $1, $3 }' "$FAKE_DIR/universe" | LC_ALL=C sort -u | jq -R -s -c '
    split("\n") | map(select(length > 0) | split(" ")) | group_by(.[0])
    | map({name: .[0][0], targets: map({kind: ["test"], name: .[1]})})' > "$FAKE_DIR/packages"
}

feature_fixtures() {
  reset_fixtures
  add_ssot_line "af-desk-server|flags:--features+test-support+--features+synthetic-provider+--test+gated"
  add_ssot_line "af-protocol|flags:--features+extra+--lib+--+one::"
}

SETUP=reset_fixtures
FEATURE_HEAD="test --no-fail-fast --locked --manifest-path server-rs/Cargo.toml -p"
SERVER_FEATURE_CALL="$FEATURE_HEAD af-desk-server --features test-support --features synthetic-provider --test gated"
PROTOCOL_FEATURE_CALL="$FEATURE_HEAD af-protocol --features extra --lib -- one::"

called() {
  grep -qxF -- "$1" "$CALLS" || fail "missing call: $1"
}

no_cargo_test() {
  if grep -q '^test ' "$CALLS"; then
    fail "cargo test must not run"
  fi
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

RUNNER_ENV=(env -u AFDESK_SERVER_BIN -u AF_DESK_SERVER_BIN
  -u AFDESK_DESK_SKILLS_BIN -u AFDESK_JOURNEY_RUNNER_BIN -u AFDESK_QA_NODE_BIN -u AF_SKILL_EVAL_LOOP_BIN
  -u AF_SERVER_TESTS_NESTED_JOBS
  -u SERVER_TEST_THREADS_SERVER -u SERVER_TEST_THREADS_OTHER -u SERVER_TEST_THREADS_NESTED
  -u SERVER_TESTS_STOP_SECONDS -u SERVER_TESTS_TARGET_SECONDS -u AFDESK_TEST_BINARIES -u AFDESK_TEST_BINARIES_TREE
  -u SERVER_TESTS_MEMORY_DISK_GB -u CARGO_BUILD_BUILD_DIR
  -u AF_TEST_TIME_GUARD_OFF -u AF_SCCACHE_OFF -u AFDESK_B_OFF -u AF_B_OFF -u RUSTC_WRAPPER -u CARGO_BUILD_RUSTC_WRAPPER -u SCCACHE_ALLOW_INCREMENTAL -u SCCACHE_IGNORE_SERVER_IO_ERROR
  -u CARGO_INCREMENTAL -u CARGO_BUILD_INCREMENTAL
  -u CARGO_PROFILE_DEV_INCREMENTAL -u CARGO_PROFILE_TEST_INCREMENTAL -u CARGO_PROFILE_DEV_CODEGEN_UNITS -u CARGO_PROFILE_TEST_CODEGEN_UNITS
  FAKE_ROOT="$TMP_DIR" FAKE_XCRUN_GIT="$DIRECT_GIT"
  PATH="$FAKE_BIN:$PATH" FAKE_DIR="$FAKE_DIR" CARGO_TARGET_DIR="$TMP_DIR/target" TMPDIR="$TMP_DIR/scratch")

runner() {
  local rc=0
  "${RUNNER_ENV[@]}" "$@" > "$OUT" 2>&1 || rc=$?
  return "$rc"
}

threads_are() {
  local pair
  for pair in "server=$1" "other=$2" "nested=$3"; do
    grep -qE -- "^nextest run ${pair%%=*} .* --test-threads ${pair#*=}\$" "$CALLS" \
      || fail "thread count for ${pair%%=*}: want ${pair#*=}"
  done
}

test_binaries_are() {
  grep -qxF -- "testbinaries $1 $2" "$CALLS" || fail "test binary lists of $1: want '$2'"
}

BOTH_LISTS="server.binaries.json=ready:other.binaries.json=ready"

fake_git() {
  git -C "$FAKE_REPO" "$@"
}

stage_fake_repo() {
  fake_git add -A
  fake_git write-tree
}

tree_of() {
  sed -n "s/^tree $1 //p" "$CALLS"
}

stopped_before_builds() {
  has "$OUT" "git tree 해시를 계산하지 못했습니다"
  lacks "$CALLS" "metadata"
  lacks "$CALLS" "build "
  lacks "$CALLS" "nextest run"
  [ -z "$(ls -A "$TMP_DIR/scratch")" ] || fail "temporary folder left behind"
}

before() {
  local first second
  first="$(grep -n -m1 -x "end $1" "$FAKE_DIR/timeline" | cut -d: -f1)"
  second="$(grep -n -m1 -x "begin $2" "$FAKE_DIR/timeline" | cut -d: -f1)"
  [ -n "$first" ] && [ -n "$second" ] && [ "$first" -lt "$second" ] || fail "$2 did not wait for $1"
}

ran_groups() {
  sed -n 's/^nextest run \([^ ]*\) .*/\1/p' "$CALLS" | LC_ALL=C sort | tr '\n' ' '
}

interrupted() {
  local signal="$1" expected="$2" hang="$3" count=0 name pid job rc=0 waited=0
  shift 3
  "$SETUP"
  for name in $hang; do
    count=$((count + 2))
  done
  set -m
  "${RUNNER_ENV[@]}" FAKE_HANG="$hang" "$@" perl -e '$SIG{INT} = "DEFAULT"; $SIG{HUP} = "DEFAULT"; exec @ARGV' "${run[@]}" > "$OUT" 2>&1 &
  job=$!
  set +m
  while [ "$(cat "$FAKE_DIR/hung" 2>/dev/null | wc -l | tr -d ' ')" -lt "$count" ]; do
    if [ "$waited" -ge 100 ]; then
      kill -KILL -- "-$job" 2>/dev/null || true
      fail "steps did not all start: $hang"
    fi
    sleep 0.1
    waited=$((waited + 1))
  done
  kill "-$signal" -- "-$job"
  waited=0
  while kill -0 "$job" 2>/dev/null; do
    if [ "$waited" -ge 100 ]; then
      kill -KILL -- "-$job" 2>/dev/null || true
      fail "still running after $signal"
    fi
    sleep 0.1
    waited=$((waited + 1))
  done
  wait "$job" || rc=$?
  [ "$rc" = "$expected" ] || fail "exit code after $signal: $rc"
  while read -r pid; do
    waited=0
    while kill -0 "$pid" 2>/dev/null; do
      [ "$waited" -lt 20 ] || fail "child $pid survived $signal"
      sleep 0.1
      waited=$((waited + 1))
    done
  done < "$FAKE_DIR/hung"
  [ -z "$(ls -A "$TMP_DIR/scratch")" ] || fail "temporary folder left behind after $signal"
}

output_closed() {
  local errors="$1" rc=0 job line
  local -a trace=()
  shift
  reset_fixtures
  rm -f "$TMP_DIR/pipe"
  mkfifo "$TMP_DIR/pipe"
  [ "$errors" = same ] || trace=(-x)
  set -m
  if [ "$errors" = same ]; then
    "${RUNNER_ENV[@]}" FAKE_UNAME=Darwin FAKE_WAIT_FILE="$FAKE_DIR/closed" "$@" \
      perl -e '$SIG{PIPE} = "DEFAULT"; exec @ARGV' "$SHELL_BIN" "${run[1]}" run > "$TMP_DIR/pipe" 2>&1 &
  else
    "${RUNNER_ENV[@]}" FAKE_UNAME=Darwin FAKE_WAIT_FILE="$FAKE_DIR/closed" "$@" \
      perl -e '$SIG{PIPE} = "DEFAULT"; exec @ARGV' "$SHELL_BIN" "${trace[@]}" "${run[1]}" run > "$TMP_DIR/pipe" 2> "$OUT" &
  fi
  job=$!
  set +m
  while IFS= read -r line; do
    case "$line" in *"prepare 시작"*) break ;; esac
  done < "$TMP_DIR/pipe"
  : > "$FAKE_DIR/closed"
  wait "$job" || rc=$?
  [ "$rc" = 141 ] || fail "exit code after the output closed: $rc"
  has "$FAKE_DIR/disks" "hdiutil detach /dev/disk11s1 -force"
}

nothing_left() {
  no_memory_disk_left
  [ -z "$(ls -A "$TMP_DIR/scratch")" ] || fail "temporary folder left behind after the output closed"
}

errors_closed() {
  local rc=0 job waited=0
  reset_fixtures
  rm -f "$TMP_DIR/pipe"
  mkfifo "$TMP_DIR/pipe"
  "${RUNNER_ENV[@]}" FAKE_UNAME=Darwin FAKE_DETACH_WAIT_FILE="$FAKE_DIR/closed" "$@" \
    perl -e '$SIG{PIPE} = "DEFAULT"; exec @ARGV' "${run[@]}" run > "$OUT" 2> "$TMP_DIR/pipe" &
  job=$!
  exec 8< "$TMP_DIR/pipe"
  while [ ! -f "$FAKE_DIR/detaching" ]; do
    if [ "$waited" -ge 200 ]; then
      kill -KILL "$job" 2>/dev/null || true
      fail "the run did not reach the detach"
    fi
    sleep 0.05
    waited=$((waited + 1))
  done
  exec 8<&-
  : > "$FAKE_DIR/closed"
  wait "$job" || rc=$?
  [ "$rc" = 0 ] || fail "exit code with a closed error output: $rc"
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
  add_ssot_line "$1"
  run_blocked "${run[@]}" run
  lacks "$CALLS" "nextest run"
  lacks "$CALLS" "build "
  no_cargo_test
}

config_has() {
  grep -qxF -- "$1" "$CONFIG" || { echo "FAIL: nextest.toml misses: $1" >&2; exit 1; }
}

config_has "fail-fast = false"
config_has "retries = 0"
config_has "path = \"junit.xml\""
config_has "[profile.server]"
config_has "[profile.other]"
config_has "[profile.nested]"
config_has "[test-groups.heavy_subprocess]"
config_has "max-threads = 4"
if grep -qE 'retries[[:space:]]*=[[:space:]]*[1-9]' "$CONFIG"; then
  echo "FAIL: nextest.toml must enforce retries = 0 across all profiles" >&2
  exit 1
fi
if grep -q "terminate-after" "$CONFIG"; then
  echo "FAIL: nextest.toml must not terminate slow tests" >&2
  exit 1
fi
for needle in 'binary_id(=af-desk-server::s8_bundle_5)' 'binary_id(=af-desk-server::all)' 'test(/^s8_bundle_5::/)' 'test(/^g1_wiring_gate::/)' 'test(/^property_suite::wiring::/)'; do
  grep -qF -- "$needle" "$CONFIG" || { echo "FAIL: nextest.toml misses priority selector: $needle" >&2; exit 1; }
done

shells=(bash)
if ! [ "$(command -v bash)" -ef /bin/bash ]; then
  shells+=(/bin/bash)
fi

OBJECT_TARGETS=("$TMP_DIR/target" "$TMP_DIR/target/plain" "$TMP_DIR/target/nested")

clear_objects() {
  local target
  for target in "${OBJECT_TARGETS[@]}"; do
    chmod -R u+w "$target/debug" 2>/dev/null || true
    rm -rf "$target/debug"
  done
  rm -rf "$TMP_DIR/elsewhere" "$TMP_DIR/target/release"
  for target in "$TMP_DIR/target/plain" "$TMP_DIR/target/nested"; do
    [ ! -L "$target" ] || rm "$target"
  done
}

object_fixtures() {
  local target deps
  clear_objects
  for target in "${OBJECT_TARGETS[@]}"; do
    deps="$target/debug/deps"
    mkdir -p "$deps/sub.rcgu.o"
    touch "$deps/old.rcgu.o" "$deps/old.o" "$deps/libold.rlib" "$deps/sub.rcgu.o/deep.rcgu.o" "$target/debug/top.rcgu.o"
    touch -t 202001010000 "$deps/old.rcgu.o" "$deps/old.o" "$deps/libold.rlib" \
      "$deps/sub.rcgu.o/deep.rcgu.o" "$target/debug/top.rcgu.o"
    touch "$deps/fresh.rcgu.o"
    ln -s "$deps/old.o" "$deps/link.rcgu.o"
    touch -h -t 202001010000 "$deps/link.rcgu.o"
  done
  mkdir -p "$TMP_DIR/target/release/deps"
  touch -t 202001010000 "$TMP_DIR/target/release/deps/old.rcgu.o"
}

test_env_is() {
  local group
  for group in server other nested; do
    grep -qE -- "^$group TMPDIR=$1 DB=$2\$" "$FAKE_DIR/env" || fail "test environment of $group: $(cat "$FAKE_DIR/env")"
  done
}

disks_are() {
  local want got
  want="$(printf '%s\n' "$@")"
  got="$(cat "$FAKE_DIR/disks" 2>/dev/null || true)"
  [ "$got" = "$want" ] || fail "disk commands: want '$want', got '$got'"
}

git_is() {
  local group
  for group in server other nested; do
    grep -qE -- "^$group $1\$" "$FAKE_DIR/git" || fail "git of $group: $(cat "$FAKE_DIR/git")"
  done
}

disk_commands() {
  printf '%s\n' "hdiutil attach -nomount ram://12582912" \
    "diskutil eraseDisk APFS afm-N /dev/disk9" \
    "diskutil unmount /dev/disk11s1" \
    "diskutil mount nobrowse -mountPoint $TMP_DIR/mem-link/afm-N/P /dev/disk11s1" \
    "hdiutil detach /dev/disk11s1 -force"
}

no_memory_disk_left() {
  [ -z "$(find_left)" ] || fail "mount folder left behind: $(find_left)"
  [ ! -s "$FAKE_DIR/mounts" ] || fail "disk left mounted: $(cat "$FAKE_DIR/mounts")"
}

find_left() {
  local point
  for point in "$TMP_DIR"/mem/afm-*; do
    [ ! -e "$point" ] || echo "$point"
  done
}

objects_kept() {
  local target file
  for target in "${OBJECT_TARGETS[@]}"; do
    for file in deps/fresh.rcgu.o deps/old.o deps/libold.rlib deps/sub.rcgu.o/deep.rcgu.o top.rcgu.o; do
      [ -f "$target/debug/$file" ] || fail "pruning deleted $target/debug/$file"
    done
    [ -L "$target/debug/deps/link.rcgu.o" ] || fail "pruning deleted a symlink in $target"
  done
  [ -f "$TMP_DIR/target/release/deps/old.rcgu.o" ] || fail "pruning left debug/deps"
}

for SHELL_BIN in "${shells[@]}"; do
  run=("$SHELL_BIN" "$FAKE_REPO/tools/server-tests.sh")

  CASE="run succeeds"
  reset_fixtures
  run_ok "${run[@]}"
  server_select="-p af-desk-server --features af-desk-server/test-support --lib --bins --test all --test qa_node_report_evidence_real_node_e2e --test stray"
  server_expr="(package(=af-desk-server) & ((kind(bin) & binary(=desk-doctor)) | (kind(test) & binary(=qa_node_report_evidence_real_node_e2e)) | (kind(test) & binary(=all) & test(/^(alpha|qa_codemode_mcp_e2e)::/)))) | (package(=af-desk-server) & (kind(lib)) & (test(~one::) | test(~two)))"
  other_select="-p af-protocol -p af-review-gate -p af-desk-tools -p af-skills-sync"
  other_expr="((package(=af-protocol)) | (package(=af-review-gate) & (kind(lib) | kind(bin))) | (package(=af-desk-tools)) | (package(=af-skills-sync) & ((kind(test) & binary(=list_pages)) | (kind(test) & binary(=sync_identity)) | (kind(test) & binary(=sync_matrix)))))"
  nested_expr="(package(=af-desk-tools) & kind(test) & (binary(=release_audit_gate) | binary(=settings_effect_gate) | binary(=prebuilt_test_binaries)))"
  base="list --locked --manifest-path server-rs/Cargo.toml"
  list_args="--list-type binaries-only --message-format json"
  tail_args="--retries 0 --no-tests fail"
  has "$CALLS" "metadata --format-version 1 --locked --manifest-path server-rs/Cargo.toml"
  has "$CALLS" "nextest build server $base $server_select $list_args"
  has "$CALLS" "nextest build other $base $other_select $list_args"
  [ "$(grep -c '^nextest build ' "$CALLS")" = 2 ] || fail "test executables must be built once per selection"
  has "$CALLS" "/server.binaries.json -E $server_expr --profile server $tail_args"
  has "$CALLS" "/other.binaries.json -E $other_expr & not $nested_expr --profile other $tail_args"
  has "$CALLS" "/other.binaries.json -E $other_expr & $nested_expr --profile nested $tail_args"
  for warm_id in server-a server-b other-a other-b; do
    called "warm-exec $warm_id --list --format terse"
  done
  [ "$(grep -c '^warm-exec ' "$CALLS")" = 4 ] \
    || fail "each binary in binaries.json must be warmed exactly once"
  lacks "$CALLS" "--ignored"
  threads_are 16 8 2
  has "$OUT" "==> 시험 스레드: server=16 other=8 nested=2 (CPU 18)"
  test_binaries_are nested "$BOTH_LISTS"
  test_binaries_are server ""
  test_binaries_are other ""
  lacks "$OUT" "CPU 수를 알 수 없어"
  [ "$(ran_in server)" = 'af-desk-server one::lib_test
af-desk-server::all alpha::a_test
af-desk-server::all qa_codemode_mcp_e2e::codemode_test
af-desk-server::bin/desk-doctor doctor_test
af-desk-server::qa_node_report_evidence_real_node_e2e node_test' ] || fail "server group: $(ran_in server)"
  [ "$(ran_in other)" = 'af-desk-tools::feature_map_cli map_test
af-protocol feature_discovery::tests::ts_gen_declarations_emit_expected_types
af-protocol z_test
af-review-gate gate_test
af-review-gate::bin/af-review-gate gate_test
af-skills-sync::list_pages pages_test
af-skills-sync::sync_identity identity_test
af-skills-sync::sync_matrix matrix_test' ] || fail "other group: $(ran_in other)"
  [ "$(ran_in nested)" = 'af-desk-tools::prebuilt_test_binaries prebuilt_test
af-desk-tools::release_audit_gate audit_test
af-desk-tools::settings_effect_gate effect_test' ] || fail "nested group: $(ran_in nested)"
  [ "$(wc -l < "$RAN" | tr -d ' ')" = 16 ] || fail "tests lost or run twice"
  [ "$(cut -d' ' -f2- "$RAN" | LC_ALL=C sort -u | wc -l | tr -d ' ')" = 16 ] || fail "tests lost or run twice"
  lacks "$CALLS" "desk-protocol"
  no_cargo_test
  has "$CALLS" "build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server"
  lacks "$CALLS" "build --locked --manifest-path server-rs/Cargo.toml -p af-desk-server --bin af-desk-server --features"
  for name in desk-skills af-journey-runner qa-node af-skill-eval-loop metadata; do
    before "$name" build-server
  done
  before build-server run-server
  before build-server build-other
  before build-other run-other
  before build-other run-nested
  before warm-server run-server
  for group in other nested; do
    before plain "run-$group"
    before exec-plain "run-$group"
    before warm-server "run-$group"
    before warm-other "run-$group"
  done
  has "$CALLS" "--message-format=json-render-diagnostics --target-dir $TMP_DIR/target/plain"
  [ "$(grep -c -- '--target-dir' "$CALLS")" = 1 ] || fail "only the plain server build has its own --target-dir"
  grep -qxF -- "targetdir server $TMP_DIR/target" "$CALLS" || fail "server group target dir"
  grep -qxF -- "targetdir other $TMP_DIR/target" "$CALLS" || fail "other group target dir"
  grep -qxF -- "targetdir nested $TMP_DIR/target/nested" "$CALLS" || fail "nested group target dir"
  for group in server other nested; do
    [ "$(grep -x -A1 -- "fake output-begin $group" "$OUT" | tail -1)" = "fake output-end $group" ] \
      || fail "$group output is not printed as one block"
    has "$OUT" "$group 끝: 종료값 0"
  done
  for entry in "${HELPER_BINS[@]}"; do
    read -r pkg binary variable helper <<< "$entry"
    grep -qxF -- "build --locked --manifest-path server-rs/Cargo.toml -p $pkg --bin $binary --message-format=json-render-diagnostics" "$CALLS" \
      || fail "helper binary $binary is not built on its own"
    for group in server other nested; do
      value="$(sed -n "s/^helper $group $variable=\([^ ]*\) holds=$binary\$/\1/p" "$CALLS")"
      case "$value" in
        "$TMP_DIR/scratch/"*"/$binary") ;;
        *) fail "$group does not get a copied $binary through $variable" ;;
      esac
      [ ! -e "$value" ] || fail "temporary $binary left behind"
    done
  done
  has "$CALLS" "env server AFDESK= AF_DESK="
  has "$CALLS" "bin-exists other"
  copied="$(sed -n 's/^env other AFDESK=\([^ ]*\) .*/\1/p' "$CALLS")"
  has "$CALLS" "env other AFDESK=$copied AF_DESK=$copied"
  called "ran $copied --help"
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
  for group in server other nested; do
    has "$CALLS" "template $group $template drwx------"
  done
  [ -z "$(ls -A "$TMP_DIR/scratch")" ] || fail "temporary folder left behind"
  for group in server other nested; do
    [ "$(cat "$TMP_DIR/target/nextest/default/junit-$group.xml")" = "<testsuites name=\"$group\" tests=\"0\" failures=\"0\" errors=\"0\"/>" ] || fail "$group junit lost"
  done
  has "$OUT" "==> 단계별 시간 요약 (초 / 통과 / 실패 / 무시):"
  tsv="$TMP_DIR/target/nextest/default/timings.tsv"
  json="$TMP_DIR/target/nextest/default/timings.json"
  [ -f "$tsv" ] && [ -f "$json" ] || fail "timing report files missing"
  expected_phases="init prepare plain server_build server_warm other_build other_warm feature_build server other nested report total"
  [ "$(awk 'NR > 1 { print $1 }' "$tsv" | tr '\n' ' ' | sed 's/ $//')" = "$expected_phases" ] || fail "timing TSV phases mismatch"
  jq -e --arg phases "$expected_phases" '
    .schemaVersion == 1
    and .exitCode == 0
    and .threads == {server: 16, other: 8, nested: 2}
    and ((.phases | map(.phase) | join(" ")) == $phases)
    and (.phases | all((.seconds | type == "number") and (.passed | type == "number") and (.failed | type == "number") and (.ignored | type == "number")))
  ' "$json" > /dev/null || fail "timing JSON invalid: $(cat "$json")"

  CASE="timing report accounts for junit and feature test counts and removes stale reports"
  feature_fixtures
  mkdir -p "$TMP_DIR/target/nextest/default"
  echo stale > "$TMP_DIR/target/nextest/default/timings.tsv"
  echo stale > "$TMP_DIR/target/nextest/default/timings.json"
  run_ok FAKE_JUNIT_XML=1 "${run[@]}" run
  jq -e '
    def p(n): (.phases[] | select(.phase == n));
    p("server").passed == 5 and p("server").failed == 0 and p("server").ignored == 1
    and p("other").passed == 8 and p("other").failed == 0 and p("other").ignored == 0
    and p("nested").passed == 5 and p("nested").failed == 1 and p("nested").ignored == 2
    and p("total").passed == 18 and p("total").failed == 1 and p("total").ignored == 3
  ' "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "timing counts mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"
  has "$OUT" "total"
  has "$TMP_DIR/target/nextest/default/timings.tsv" "total	ok	"

  CASE="old object files are deleted before the first build"
  reset_fixtures
  object_fixtures
  run_ok "${run[@]}" run
  for target in "${OBJECT_TARGETS[@]}"; do
    [ ! -e "$target/debug/deps/old.rcgu.o" ] || fail "old object kept in $target"
  done
  objects_kept
  has "$OUT" "오래된 *.rcgu.o 삭제: 3개"
  for target in "${OBJECT_TARGETS[@]}"; do
    called "find-cmin $target/debug/deps"
  done
  pruned_line="$(grep -n -m1 -F '오래된 *.rcgu.o 삭제' "$OUT" | cut -d: -f1)"
  first_job_line="$(grep -n -m1 -E '^==> \[\+[0-9]+s\] [a-z_]+ 시작$' "$OUT" | cut -d: -f1)"
  [ "$pruned_line" -lt "$first_job_line" ] || fail "a step started before pruning"

  for command in list verify; do
    CASE="$command deletes no object files"
    reset_fixtures
    object_fixtures
    run_ok "${run[@]}" "$command"
    for target in "${OBJECT_TARGETS[@]}"; do
      [ -f "$target/debug/deps/old.rcgu.o" ] || fail "$command deleted an object in $target"
    done
  done

  CASE="missing object folders are fine"
  reset_fixtures
  clear_objects
  run_ok "${run[@]}" run
  has "$OUT" "오래된 *.rcgu.o 삭제: 0개"
  lacks "$OUT" "경고: 오래된"

  CASE="a symlinked object folder is not followed"
  reset_fixtures
  clear_objects
  mkdir -p "$TMP_DIR/elsewhere" "$TMP_DIR/target/debug"
  touch -t 202001010000 "$TMP_DIR/elsewhere/old.rcgu.o"
  ln -s "$TMP_DIR/elsewhere" "$TMP_DIR/target/debug/deps"
  run_ok "${run[@]}" run
  [ -f "$TMP_DIR/elsewhere/old.rcgu.o" ] || fail "followed a symlinked folder"
  has "$OUT" "오래된 *.rcgu.o 삭제: 0개"

  for link in debug plain nested; do
    CASE="a symlinked $link folder is not followed"
    reset_fixtures
    clear_objects
    case "$link" in
      debug) linked="$TMP_DIR/target/debug" inside=deps ;;
      *) linked="$TMP_DIR/target/$link" inside=debug/deps ;;
    esac
    rm -rf "$linked"
    mkdir -p "$TMP_DIR/elsewhere/$inside"
    touch -t 202001010000 "$TMP_DIR/elsewhere/$inside/old.rcgu.o"
    ln -s "$TMP_DIR/elsewhere" "$linked"
    run_ok "${run[@]}" run
    [ -f "$TMP_DIR/elsewhere/$inside/old.rcgu.o" ] || fail "followed a symlinked $link folder"
    has "$OUT" "오래된 *.rcgu.o 삭제: 0개"
  done

  if [ "$(id -u)" -ne 0 ]; then
    CASE="a failed delete only warns"
    reset_fixtures
    object_fixtures
    chmod a-w "$TMP_DIR/target/debug/deps"
    run_ok "${run[@]}" run
    has "$OUT" "경고: 오래된 *.rcgu.o 를 다 지우지 못했습니다: $TMP_DIR/target/debug/deps"
    has "$OUT" "오래된 *.rcgu.o 삭제: 2개"
    [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"
  fi
  clear_objects

  CASE="given AFDESK_SERVER_BIN is used"
  reset_fixtures
  run_ok AFDESK_SERVER_BIN=/given/a "${run[@]}" run
  lacks "$CALLS" "--bin af-desk-server"
  lacks "$FAKE_DIR/timeline" "exec-plain"
  has "$CALLS" "env other AFDESK=/given/a AF_DESK=/given/a"

  CASE="given AF_DESK_SERVER_BIN is used"
  reset_fixtures
  run_ok AF_DESK_SERVER_BIN=/given/b "${run[@]}" run
  lacks "$CALLS" "--bin af-desk-server"
  has "$CALLS" "env other AFDESK=/given/b AF_DESK=/given/b"

  CASE="matching AFDESK_SERVER_BIN and AF_DESK_SERVER_BIN are accepted"
  reset_fixtures
  run_ok AFDESK_SERVER_BIN=/given/a AF_DESK_SERVER_BIN=/given/a "${run[@]}" run
  lacks "$CALLS" "--bin af-desk-server"
  has "$CALLS" "env other AFDESK=/given/a AF_DESK=/given/a"

  CASE="symlink-equivalent AFDESK_SERVER_BIN and AF_DESK_SERVER_BIN are accepted"
  reset_fixtures
  real_srv="$TMP_DIR/real-af-desk-server"
  link_srv="$TMP_DIR/link-af-desk-server"
  printf '#!/bin/sh\nexit 0\n' > "$real_srv"
  chmod +x "$real_srv"
  ln -sf "$real_srv" "$link_srv"
  run_ok AFDESK_SERVER_BIN="$real_srv" AF_DESK_SERVER_BIN="$link_srv" "${run[@]}" run
  lacks "$CALLS" "--bin af-desk-server"
  has "$CALLS" "env other AFDESK=$real_srv AF_DESK=$real_srv"
  rm -f "$real_srv" "$link_srv"

  CASE="mismatched AFDESK_SERVER_BIN and AF_DESK_SERVER_BIN fail loudly"
  reset_fixtures
  run_blocked AFDESK_SERVER_BIN=/given/a AF_DESK_SERVER_BIN=/given/b "${run[@]}" run
  has "$OUT" "AFDESK_SERVER_BIN (/given/a) and AF_DESK_SERVER_BIN (/given/b) mismatch"
  lacks "$CALLS" "nextest run"

  CASE="stale or feature-mismatched sidecar metadata falls back to plain build"
  reset_fixtures
  meta_srv="$TMP_DIR/meta-af-desk-server"
  link_meta_srv="$TMP_DIR/link-meta-af-desk-server"
  printf '#!/bin/sh\nexit 0\n' > "$meta_srv"
  chmod +x "$meta_srv"
  ln -sf "$meta_srv" "$link_meta_srv"
  rustc_now="$(rustc --version 2>/dev/null | sed -n '1p' || printf '')"
  jq -cn --arg rustc "$rustc_now" \
    '{schemaVersion:1,worktreeTree:"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",cargoLockSha256:"",rustcVersion:$rustc,profile:"debug",features:["test-support"]}' \
    > "$meta_srv.meta.json"
  run_ok AFDESK_SERVER_BIN="$meta_srv" "${run[@]}" run
  has "$OUT" "메타데이터가 맞지 않아 다시 빌드합니다"
  has "$CALLS" "--bin af-desk-server"
  copied="$(sed -n 's/^env other AFDESK=\([^ ]*\) .*/\1/p' "$CALLS")"
  [ "$copied" != "$meta_srv" ] || fail "must not reuse feature-mismatched server binary"
  tree_now="$(sed -n 's/^==> \[+[0-9]*s\] 작업 폴더 tree: //p' "$OUT" | head -n 1)"
  [ -n "$tree_now" ] || fail "missing worktree tree hash in output"
  reset_fixtures
  jq -cn --arg tree "$tree_now" --arg rustc "$rustc_now" \
    '{schemaVersion:1,worktreeTree:$tree,cargoLockSha256:"",rustcVersion:$rustc,profile:"debug",features:["test-support"]}' \
    > "$meta_srv.meta.json"
  run_ok AFDESK_SERVER_BIN="$link_meta_srv" "${run[@]}" run
  has "$OUT" "메타데이터가 맞지 않아 다시 빌드합니다"
  has "$CALLS" "--bin af-desk-server"
  copied="$(sed -n 's/^env other AFDESK=\([^ ]*\) .*/\1/p' "$CALLS")"
  [ "$copied" != "$link_meta_srv" ] || fail "symlink must not bypass real target sidecar metadata"
  reset_fixtures
  jq -cn --arg tree "$tree_now" --arg rustc "$rustc_now" \
    '{schemaVersion:1,worktreeTree:$tree,cargoLockSha256:"",rustcVersion:$rustc,profile:"debug",features:[123]}' \
    > "$meta_srv.meta.json"
  run_ok AFDESK_SERVER_BIN="$meta_srv" "${run[@]}" run
  has "$OUT" "메타데이터가 맞지 않아 다시 빌드합니다"
  has "$CALLS" "--bin af-desk-server"
  reset_fixtures
  feature_fixtures
  jq -cn --arg tree "$tree_now" --arg rustc "$rustc_now" \
    '{schemaVersion:1,worktreeTree:$tree,cargoLockSha256:"",rustcVersion:$rustc,profile:"debug",features:[]}' \
    > "$meta_srv.meta.json"
  run_ok AFDESK_SERVER_BIN="$meta_srv" "${run[@]}" run
  lacks "$CALLS" "--bin af-desk-server"
  has "$CALLS" "env server AFDESK= AF_DESK="
  has "$CALLS" "env other AFDESK=$meta_srv AF_DESK=$meta_srv"
  called "featureenv af-desk-server target=$TMP_DIR/target/nested binaries= server="
  rm -f "$meta_srv" "$meta_srv.meta.json" "$link_meta_srv"

  for entry in "${HELPER_BINS[@]}"; do
    read -r pkg binary variable helper <<< "$entry"
    CASE="given $variable is used"
    reset_fixtures
    run_ok "$variable=/given/$binary" "${run[@]}" run
    lacks "$CALLS" "--bin $binary "
    has "$CALLS" "helper server $variable=/given/$binary "
    [ "$(grep -c '^build ' "$CALLS")" = 4 ] || fail "other binaries must still be built"

    for broken in FAKE_FAIL_BUILD FAKE_NO_ARTIFACT; do
      CASE="$binary build gives nothing ($broken)"
      reset_fixtures
      run_blocked "$broken=$binary" "${run[@]}" run
      has "$OUT" "$pkg $binary"
      lacks "$CALLS" "nextest run"
    done
  done

  CASE="steps overlap"
  reset_fixtures
  run_ok FAKE_MEET="plain:build-server build-server:plain warm-server:build-other build-other:warm-server run-server:run-other run-server:run-nested run-other:run-server run-other:run-nested run-nested:run-other" "${run[@]}" run
  lacks "$CALLS" "no overlap"
  [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"

  for slow in plain build-server build-other warm-server warm-other; do
    CASE="slow $slow is waited for"
    reset_fixtures
    run_ok FAKE_SLOW="$slow" "${run[@]}" run
    before warm-server run-server
    for group in other nested; do
      before plain "run-$group"
      before exec-plain "run-$group"
      before warm-server "run-$group"
      before warm-other "run-$group"
    done
    before build-server warm-server
    before build-server build-other
    before build-other warm-other
    test_binaries_are nested "$BOTH_LISTS"
  done

  CASE="server starts while the plain build and the other warm-up are still running"
  reset_fixtures
  run_ok FAKE_MEET="plain:run-server warm-other:run-server" "${run[@]}" run
  lacks "$CALLS" "no overlap"
  before warm-server run-server
  for group in other nested; do
    before plain "run-$group"
    before warm-other "run-$group"
  done

  CASE="stale junit is not reported"
  reset_fixtures
  mkdir -p "$TMP_DIR/target/nextest/default" "$TMP_DIR/target/nextest/server"
  echo stale > "$TMP_DIR/target/nextest/default/junit-server.xml"
  echo stale > "$TMP_DIR/target/nextest/server/junit.xml"
  run_blocked FAKE_FAIL_BUILD_GROUP=server "${run[@]}" run
  [ ! -e "$TMP_DIR/target/nextest/default/junit-server.xml" ] || fail "a skipped group keeps an old junit"
  [ "$(cat "$TMP_DIR/target/nextest/default/junit-other.xml")" = '<testsuites name="other" tests="0" failures="0" errors="0"/>' ] || fail "junit of this run is missing"

  for group in server other nested; do
    CASE="$group group fails"
    reset_fixtures
    run_blocked FAKE_FAIL_GROUP="$group" FAKE_SLOW="run-server run-other run-nested" "${run[@]}" run
    has "$OUT" "nextest 묶음 $group 종료값 100"
    has "$OUT" "FAIL: 단계 $group: fail"
    [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"
    for later in server other nested; do
      has "$FAKE_DIR/timeline" "end run-$later"
    done
  done

  for broken in FAKE_FAIL_BUILD_GROUP FAKE_EMPTY_LIST; do
    CASE="server test build gives nothing ($broken)"
    reset_fixtures
    run_blocked "$broken=server" "${run[@]}" run
    has "$OUT" "FAIL: 단계 server_build: fail"
    has "$OUT" "FAIL: 단계 server: skipped"
    lacks "$CALLS" "warm-exec server-"
    [ "$(ran_groups)" = "nested other " ] || fail "groups: $(ran_groups)"
    test_binaries_are nested "other.binaries.json=ready"

    CASE="other test build gives nothing ($broken)"
    reset_fixtures
    run_blocked "$broken=other" "${run[@]}" run
    has "$OUT" "FAIL: 단계 other_build: fail"
    has "$OUT" "FAIL: 단계 other: skipped"
    has "$OUT" "FAIL: 단계 nested: skipped"
    lacks "$CALLS" "warm-exec other-"
    [ "$(ran_groups)" = "server " ] || fail "groups: $(ran_groups)"
  done

  for group in server other; do
    CASE="$group test executables cannot be run before the tests"
    reset_fixtures
    run_blocked FAKE_FAIL_WARM="$group" "${run[@]}" run
    has "$OUT" "FAIL: nextest 묶음 $group 의 시험 실행 파일을 미리 실행하지 못했습니다."
    has "$OUT" "FAIL: 단계 ${group}_warm: fail"
    [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"

    CASE="$group warm fails when only the second binary fails"
    reset_fixtures
    run_blocked FAKE_FAIL_WARM_B="$group" "${run[@]}" run
    has "$OUT" "FAIL: nextest 묶음 $group 의 시험 실행 파일을 미리 실행하지 못했습니다."
    has "$OUT" "FAIL: 단계 ${group}_warm: fail"
    [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"
  done

  CASE="cargo metadata fails"
  reset_fixtures
  run_blocked FAKE_FAIL_METADATA=1 "${run[@]}" run
  has "$OUT" "FAIL: 단계 prepare: fail"
  lacks "$CALLS" "nextest run"

  for broken in FAKE_FAIL_BUILD FAKE_NO_ARTIFACT; do
    CASE="server binary build gives nothing ($broken)"
    reset_fixtures
    run_blocked "$broken=af-desk-server" "${run[@]}" run
    has "$OUT" "기능 없는 af-desk-server 실행 파일"
    has "$OUT" "FAIL: 단계 plain: fail"
    lacks "$FAKE_DIR/timeline" "exec-plain"
    [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"
    for group in server other nested; do
      has "$CALLS" "env $group AFDESK= AF_DESK="
    done
    grep -qxF -- "targetdir other $TMP_DIR/target/nested" "$CALLS" \
      || fail "other group may rebuild the server binary in the shared target"
  done

  CASE="relative CARGO_TARGET_DIR"
  reset_fixtures
  rm -rf "$FAKE_REPO/reltarget"
  mkdir -p "$FAKE_REPO/reltarget"
  run_ok CARGO_TARGET_DIR=reltarget "${run[@]}" run
  real_repo="$(CDPATH= cd -- "$FAKE_REPO" && pwd)"
  grep -qxF -- "targetdir nested $real_repo/reltarget/nested" "$CALLS" || fail "nested target dir is not absolute"
  has "$CALLS" "--target-dir $real_repo/reltarget/plain"
  rm -rf "$FAKE_REPO/reltarget"

  for case_spec in '4 2 1 1' '1 1 1 1' '2 1 1 1' '12 8 4 2' '16 14 7 2'; do
    read -r cpus server_threads other_threads nested_threads <<< "$case_spec"
    CASE="default thread counts on $cpus CPUs"
    reset_fixtures
    run_ok FAKE_CPUS="$cpus" "${run[@]}" run
    threads_are "$server_threads" "$other_threads" "$nested_threads"
    has "$OUT" "server=$server_threads other=$other_threads nested=$nested_threads (CPU $cpus)"
  done

  CASE="AF_SERVER_TESTS_NESTED_JOBS sets nested concurrency and SERVER_TEST_THREADS_NESTED overrides it"
  reset_fixtures
  run_ok AF_SERVER_TESTS_NESTED_JOBS=3 "${run[@]}" run
  threads_are 16 8 3
  has "$OUT" "server=16 other=8 nested=3 (CPU 18)"
  reset_fixtures
  run_ok AF_SERVER_TESTS_NESTED_JOBS=3 SERVER_TEST_THREADS_NESTED=4 "${run[@]}" run
  threads_are 16 8 4
  for value in 0 -1 1.5 08 many ''; do
    CASE="AF_SERVER_TESTS_NESTED_JOBS rejects '$value'"
    reset_fixtures
    run_blocked "AF_SERVER_TESTS_NESTED_JOBS=$value" "${run[@]}" run
    has "$OUT" "AF_SERVER_TESTS_NESTED_JOBS 는 1 이상의 정수여야 합니다: '$value'"
  done

  for broken in FAKE_CPUS_FAIL=1 FAKE_CPUS=many FAKE_CPUS=0 FAKE_CPUS=; do
    CASE="CPU count is unknown ($broken)"
    reset_fixtures
    run_ok "$broken" "${run[@]}" run
    has "$OUT" "CPU 수를 알 수 없어 4 로 계산합니다: getconf _NPROCESSORS_ONLN"
    has "$OUT" "server=2 other=1 nested=1 (CPU 4)"
    threads_are 2 1 1
  done

  CASE="thread counts can be set per group"
  reset_fixtures
  run_ok SERVER_TEST_THREADS_SERVER=7 SERVER_TEST_THREADS_OTHER=5 SERVER_TEST_THREADS_NESTED=2 "${run[@]}" run
  threads_are 7 5 2
  has "$OUT" "server=7 other=5 nested=2 (CPU 18)"

  CASE="one thread count can be set alone"
  reset_fixtures
  run_ok SERVER_TEST_THREADS_OTHER=9 "${run[@]}" run
  threads_are 16 9 2

  for group in SERVER OTHER NESTED; do
    for value in 0 -1 1.5 08 many num-cpus ''; do
      CASE="thread count is rejected: SERVER_TEST_THREADS_$group='$value'"
      reset_fixtures
      run_blocked "SERVER_TEST_THREADS_$group=$value" "${run[@]}" run
      has "$OUT" "SERVER_TEST_THREADS_$group 는 1 이상의 정수여야 합니다: '$value'"
      lacks "$CALLS" "metadata"
      lacks "$CALLS" "build "
      lacks "$CALLS" "nextest run"
    done
  done

  CASE="only nested gets the work tree hash"
  reset_fixtures
  expected="$(stage_fake_repo)"
  run_ok AFDESK_TEST_BINARIES=outer AFDESK_TEST_BINARIES_TREE=outer "${run[@]}" run
  [[ "$(tree_of nested)" =~ ^[0-9a-f]{40}$ ]] || fail "nested tree is not a hash: $(tree_of nested)"
  [ "$(tree_of nested)" = "$expected" ] || fail "tree of a staged folder: $(tree_of nested) != $expected"
  grep -qxF -- "tree server " "$CALLS" || fail "server group got a tree hash"
  grep -qxF -- "tree other " "$CALLS" || fail "other group got a tree hash"
  test_binaries_are server ""
  test_binaries_are other ""

  CASE="an untracked file changes the hash"
  reset_fixtures
  expected="$(stage_fake_repo)"
  echo "untracked $SHELL_BIN" > "$FAKE_REPO/untracked.txt"
  run_ok "${run[@]}" run
  [[ "$(tree_of nested)" =~ ^[0-9a-f]{40}$ ]] || fail "nested tree is not a hash: $(tree_of nested)"
  [ "$(tree_of nested)" != "$expected" ] || fail "untracked file did not change the tree hash"

  CASE="the real index, work folder and object store are not touched"
  reset_fixtures
  echo >> "$FAKE_CRATE/Cargo.toml"
  status_before="$(fake_git --no-optional-locks status --porcelain)"
  cp "$FAKE_REPO/.git/index" "$TMP_DIR/index.before"
  run_ok "${run[@]}" run
  cmp -s "$FAKE_REPO/.git/index" "$TMP_DIR/index.before" || fail "the real index changed"
  [ "$(fake_git --no-optional-locks status --porcelain)" = "$status_before" ] || fail "the work folder changed"
  if fake_git cat-file -e "$(fake_git hash-object untracked.txt)" 2>/dev/null; then
    fail "an object was written into the real repository"
  fi
  rm "$FAKE_REPO/untracked.txt"

  CASE="a same-size change in the same instant as git add is seen"
  reset_fixtures
  printf 'aaaa\n' > "$FAKE_REPO/racy.txt"
  touch -t 202001010000 "$FAKE_REPO/racy.txt"
  expected="$(stage_fake_repo)"
  printf 'bbbb\n' > "$FAKE_REPO/racy.txt"
  touch -t 202001010000 "$FAKE_REPO/racy.txt" "$FAKE_REPO/.git/index"
  run_ok "${run[@]}" run
  [ "$(tree_of nested)" != "$expected" ] || fail "the change is missing from the tree hash"
  rm "$FAKE_REPO/racy.txt"

  CASE="a file system monitor that misses a change is not trusted"
  reset_fixtures
  printf '#!/bin/sh\nprintf "token\\0"\n' > "$TMP_DIR/lying-monitor"
  chmod +x "$TMP_DIR/lying-monitor"
  printf 'aaaa\n' > "$FAKE_REPO/watched.txt"
  expected="$(stage_fake_repo)"
  fake_git config core.fsmonitor "$TMP_DIR/lying-monitor"
  fake_git config core.fsmonitorHookVersion 2
  fake_git update-index --fsmonitor
  fake_git status --porcelain > /dev/null
  printf 'bbbbbb\n' > "$FAKE_REPO/watched.txt"
  run_ok "${run[@]}" run
  [ "$(tree_of nested)" != "$expected" ] || fail "the change the monitor hid is missing from the tree hash"
  fake_git config --unset core.fsmonitor
  fake_git config --unset core.fsmonitorHookVersion
  fake_git update-index --no-fsmonitor
  rm "$FAKE_REPO/watched.txt"

  CASE="outside GIT_ variables are ignored"
  reset_fixtures
  expected="$(stage_fake_repo)"
  run_ok GIT_DIR=/nonexistent GIT_WORK_TREE=/ GIT_INDEX_FILE="$TMP_DIR/outside-index" \
    GIT_OBJECT_DIRECTORY=/nonexistent GIT_ALTERNATE_OBJECT_DIRECTORIES=/nonexistent "${run[@]}" run
  [ "$(tree_of nested)" = "$expected" ] || fail "outside GIT_ variables changed the hash: $(tree_of nested)"
  [ ! -e "$TMP_DIR/outside-index" ] || fail "the outside index was written"

  CASE="linked worktree"
  reset_fixtures
  fake_git add -A
  fake_git -c user.name=test -c user.email=test@example.invalid -c commit.gpgsign=false \
    commit -q --no-verify --allow-empty -m fixtures
  fake_git worktree add -q --detach "$TMP_DIR/linked"
  expected="$(git -C "$TMP_DIR/linked" write-tree)"
  echo "untracked" > "$TMP_DIR/linked/untracked.txt"
  cp "$(git -C "$TMP_DIR/linked" rev-parse --git-path index)" "$TMP_DIR/index.before"
  run_ok "$SHELL_BIN" "$TMP_DIR/linked/tools/server-tests.sh" run
  [[ "$(tree_of nested)" =~ ^[0-9a-f]{40}$ ]] || fail "nested tree is not a hash: $(tree_of nested)"
  [ "$(tree_of nested)" != "$expected" ] || fail "untracked file did not change the tree hash"
  cmp -s "$(git -C "$TMP_DIR/linked" rev-parse --git-path index)" "$TMP_DIR/index.before" \
    || fail "the real index changed"
  rm -rf "$TMP_DIR/linked"
  fake_git worktree prune

  CASE="tree hash fails outside a repository"
  reset_fixtures
  mv "$FAKE_REPO/.git" "$TMP_DIR/git.away"
  run_blocked "${run[@]}" run
  stopped_before_builds
  run_ok "${run[@]}" list
  run_ok "${run[@]}" verify
  mv "$TMP_DIR/git.away" "$FAKE_REPO/.git"

  CASE="tree hash fails when git add fails"
  reset_fixtures
  git init -q "$FAKE_REPO/unborn"
  : > "$FAKE_REPO/unborn/file"
  run_blocked "${run[@]}" run
  stopped_before_builds
  rm -rf "$FAKE_REPO/unborn"

  scratch_tmp="$TMP_DIR/scratch"
  disk_db="$scratch_tmp/af-server-tests\.[^/]+/db-template"
  mem="$TMP_DIR/mem/afm-$UID"
  memory_tmp="$TMP_DIR/mem-link/afm-$UID/[0-9]+"

  CASE="Linux keeps the temporary folder and calls no disk command"
  reset_fixtures
  run_ok "${run[@]}" run
  disks_are ""
  test_env_is "$scratch_tmp" "$disk_db"
  has "$OUT" "시험 임시 폴더: 보통 디스크"

  CASE="macOS runs the tests on a memory disk and detaches it"
  reset_fixtures
  run_ok FAKE_UNAME=Darwin "${run[@]}" run
  test_env_is "$memory_tmp" "$memory_tmp/db-template"
  lacks "$OUT" "보통 디스크"
  [ "$(sed -e 's/afm-[0-9]*/afm-N/g' -e 's|afm-N/[0-9]*|afm-N/P|' "$FAKE_DIR/disks")" = "$(disk_commands)" ] \
    || fail "disk commands: $(cat "$FAKE_DIR/disks")"
  [ "$(LC_ALL=C sort -u "$FAKE_DIR/mode" | tr '\n' ' ')" = "nested mode=drwx------ other mode=drwx------ server mode=drwx------ " ] \
    || fail "mount folder mode: $(cat "$FAKE_DIR/mode")"
  no_memory_disk_left

  for command in list verify; do
    CASE="$command makes no memory disk"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin "${run[@]}" "$command"
    disks_are ""
  done

  for size in SERVER_TESTS_MEMORY_DISK_GB=5=10485760 FAKE_MEMSIZE=21474836480=10485760; do
    CASE="memory disk size: ${size%=*}"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin "${size%=*}" "${run[@]}" run
    has "$FAKE_DIR/disks" "ram://${size##*=}"
  done

  for small in FAKE_MEMSIZE=17179869184 SERVER_TESTS_MEMORY_DISK_GB=4; do
    CASE="a disk under 5GB is not made: $small"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin "$small" "${run[@]}" run
    disks_are ""
    has "$OUT" "메모리 디스크를 만들지 못해"
    has "$OUT" "시험 임시 폴더: 보통 디스크"
    test_env_is "$scratch_tmp" "$disk_db"
    no_memory_disk_left
  done

  for device in "/dev/disk9s1" "/Volumes/data" "hdiutil: attach failed"; do
    CASE="unexpected hdiutil output is not erased or detached: $device"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin FAKE_ATTACH_OUTPUT="$device" "${run[@]}" run
    disks_are "hdiutil attach -nomount ram://12582912"
    has "$OUT" "메모리 디스크를 만들지 못해"
    test_env_is "$scratch_tmp" "$disk_db"
    no_memory_disk_left
  done

  for device in "/dev/disk9" "hdiutil: attach failed"; do
    CASE="output of a failed hdiutil attach is not kept: $device"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin FAKE_ATTACH_STATUS=1 FAKE_ATTACH_OUTPUT="$device" "${run[@]}" run
    disks_are "hdiutil attach -nomount ram://12582912"
    has "$OUT" "메모리 디스크를 만들지 못해"
    lacks "$OUT" "메모리 디스크를 떼지 못했습니다"
    test_env_is "$scratch_tmp" "$disk_db"
    no_memory_disk_left
  done

  CASE="limit 0 turns the memory disk off"
  reset_fixtures
  run_ok FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB=0 "${run[@]}" run
  disks_are ""
  test_env_is "$scratch_tmp" "$disk_db"

  CASE="limit 0 still detaches the disk a dead run left"
  reset_fixtures
  true &
  dead=$!
  wait "$dead"
  mkdir -m 700 "$mem"
  mkdir "$mem/$dead"
  echo "/dev/disk26s1 on $mem/$dead (apfs)" > "$FAKE_DIR/mounts"
  run_ok FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB=0 "${run[@]}" run
  disks_are "hdiutil detach /dev/disk26s1 -force"
  test_env_is "$scratch_tmp" "$disk_db"
  no_memory_disk_left

  for value in -1 1.5 all; do
    CASE="memory disk limit is rejected: '$value'"
    reset_fixtures
    run_blocked FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB="$value" "${run[@]}" run
    has "$OUT" "SERVER_TESTS_MEMORY_DISK_GB"
    disks_are ""
    lacks "$CALLS" "build "
  done

  CASE="attach failure warns and continues"
  reset_fixtures
  run_ok FAKE_UNAME=Darwin FAKE_ATTACH_FAIL=1 "${run[@]}" run
  has "$OUT" "메모리 디스크를 만들지 못해"
  disks_are "hdiutil attach -nomount ram://12582912"
  has "$OUT" "시험 임시 폴더: 보통 디스크"
  test_env_is "$scratch_tmp" "$disk_db"
  no_memory_disk_left

  for step in FAKE_ERASE_FAIL FAKE_NO_VOLUME FAKE_UNMOUNT_FAIL FAKE_MOUNT_FAIL; do
    CASE="$step detaches, warns and continues"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin "$step=1" "${run[@]}" run
    has "$OUT" "메모리 디스크를 만들지 못해"
    has "$FAKE_DIR/disks" "hdiutil detach /dev/disk9 -force"
    [ "$step" != FAKE_NO_VOLUME ] || lacks "$FAKE_DIR/disks" "diskutil unmount"
    [ "$(grep -n -m1 -x detach-disk "$FAKE_DIR/timeline" | cut -d: -f1)" -lt "$(grep -n -m1 -x 'begin build-server' "$FAKE_DIR/timeline" | cut -d: -f1)" ] \
      || fail "the unused disk was kept during the run"
    test_env_is "$scratch_tmp" "$disk_db"
    [ -z "$(find_left)" ] || fail "mount folder left behind: $(find_left)"
  done

  CASE="detach failure says how to detach"
  reset_fixtures
  run_ok FAKE_UNAME=Darwin FAKE_DETACH_FAIL=1 "${run[@]}" run
  has "$OUT" "hdiutil detach /dev/disk11s1 -force"

  CASE="only disks of dead runs are detached"
  reset_fixtures
  true &
  dead=$!
  wait "$dead"
  true &
  unmounted=$!
  wait "$unmounted"
  true &
  halfway=$!
  wait "$halfway"
  true &
  kept=$!
  wait "$kept"
  mkdir -m 700 "$mem"
  mkdir "$mem/$dead" "$mem/$unmounted" "$mem/$halfway" \
    "$mem/$kept" "$mem/$$" "$mem/mine"
  : > "$mem/$kept/file"
  printf '%s\n' "/dev/disk21s1 on $mem/$dead (apfs)" \
    "/dev/disk22s1 on $TMP_DIR/volumes/afm-$halfway (apfs)" \
    "/dev/disk23s1 on $mem/$$ (apfs)" \
    "/dev/disk24s1 on $mem/mine (apfs)" > "$FAKE_DIR/mounts"
  run_ok FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB=4 "${run[@]}" run
  disks_are_sorted="$(cat "$FAKE_DIR/disks" 2>/dev/null | LC_ALL=C sort | tr '\n' ' ')"
  [ "$disks_are_sorted" = "hdiutil detach /dev/disk21s1 -force hdiutil detach /dev/disk22s1 -force " ] \
    || fail "detached: $disks_are_sorted"
  [ ! -e "$mem/$dead" ] && [ ! -e "$mem/$unmounted" ] && [ ! -e "$mem/$halfway" ] \
    || fail "folder of a dead run is left"
  [ -f "$mem/$kept/file" ] && [ -d "$mem/$$" ] && [ -d "$mem/mine" ] \
    || fail "another folder was removed"

  CASE="a volume whose name only starts the same is not detached"
  reset_fixtures
  true &
  dead=$!
  wait "$dead"
  mkdir -m 700 "$mem"
  mkdir "$mem/$dead"
  printf '%s\n' "/dev/disk27s1 on $TMP_DIR/volumes/afm-$dead 1 (apfs)" \
    "/dev/disk28s1 on $TMP_DIR/volumes/afm-$dead backup (apfs)" \
    "/dev/disk29s1 on $TMP_DIR/volumes/afm-$dead (old) (apfs)" > "$FAKE_DIR/mounts"
  run_ok FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB=4 "${run[@]}" run
  disks_are ""
  [ "$(grep -c . "$FAKE_DIR/mounts")" = 3 ] || fail "mounts changed"

  CASE="a folder whose name only ends in a dead process id is left alone"
  reset_fixtures
  true &
  dead=$!
  wait "$dead"
  mkdir -m 700 "$mem"
  mkdir "$mem/foo-$dead"
  echo "/dev/disk30s1 on $mem/foo-$dead (apfs)" > "$FAKE_DIR/mounts"
  run_ok FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB=4 "${run[@]}" run
  disks_are ""
  [ -d "$mem/foo-$dead" ] || fail "another folder was removed"

  CASE="a linked folder is left alone"
  reset_fixtures
  true &
  dead=$!
  wait "$dead"
  mkdir -m 700 "$mem"
  ln -s "$TMP_DIR/elsewhere" "$mem/$dead"
  echo "/dev/disk32s1 on $TMP_DIR/elsewhere (apfs)" > "$FAKE_DIR/mounts"
  run_ok FAKE_UNAME=Darwin SERVER_TESTS_MEMORY_DISK_GB=4 "${run[@]}" run
  disks_are ""
  [ -L "$mem/$dead" ] && [ -d "$TMP_DIR/elsewhere" ] || fail "a linked folder was removed"

  CASE="a live run keeps its disk when ps cannot be used"
  reset_fixtures
  sleep 60 &
  live=$!
  mkdir -m 700 "$mem"
  mkdir "$mem/$live" "$mem/1"
  printf '%s\n' "/dev/disk33s1 on $mem/$live (apfs)" "/dev/disk34s1 on $mem/1 (apfs)" > "$FAKE_DIR/mounts"
  run_ok FAKE_UNAME=Darwin FAKE_NO_PS=1 SERVER_TESTS_MEMORY_DISK_GB=4 "${run[@]}" run
  kill "$live"
  wait "$live" 2>/dev/null || true
  disks_are ""
  [ -d "$mem/$live" ] && [ -d "$mem/1" ] || fail "the folder of a live process was removed"

  CASE="the memory disk folder leaves room for a helper socket"
  folder="$(sed -n 's/^MEMORY_DISK_DIR=//p' "$RUNNER")"
  socket="$folder/afm-4294967295/99999/af-cu-$(printf '%032d' 0)/provider.sock"
  [ "${#socket}" -le 103 ] || fail "socket path is ${#socket} bytes: $socket"
  [ "$folder" = /var/tmp ] || fail "memory disks are mounted under '$folder'"

  for unsafe in mode link; do
    CASE="an unsafe parent folder is neither used nor cleaned: $unsafe"
    reset_fixtures
    true &
    dead=$!
    wait "$dead"
    if [ "$unsafe" = mode ]; then
      mkdir -m 755 "$mem"
    else
      mkdir -m 700 "$TMP_DIR/elsewhere/root"
      ln -s "$TMP_DIR/elsewhere/root" "$mem"
    fi
    mkdir "$mem/$dead"
    echo "/dev/disk35s1 on $(cd "$mem/$dead" && pwd -P) (apfs)" > "$FAKE_DIR/mounts"
    run_ok FAKE_UNAME=Darwin "${run[@]}" run
    disks_are ""
    has "$OUT" "시험 임시 폴더: 보통 디스크"
    test_env_is "$scratch_tmp" "$disk_db"
    [ -d "$mem/$dead" ] && [ "$(ls -A "$mem")" = "$dead" ] || fail "the unsafe folder was changed"
  done

  for taken in folder mount; do
    CASE="no disk is made when the volume name is taken: $taken"
    reset_fixtures
    run_ok FAKE_UNAME=Darwin TAKEN="$taken" bash -c '
      if [ "$TAKEN" = folder ]; then
        mkdir "$FAKE_ROOT/volumes/afm-$$"
      else
        echo "/dev/disk31s1 on $FAKE_ROOT/volumes/afm-$$ (apfs)" > "$FAKE_DIR/mounts"
      fi
      exec "$@"' _ "${run[@]}" run
    disks_are ""
    has "$OUT" "메모리 디스크를 만들지 못해"
    test_env_is "$scratch_tmp" "$disk_db"
    [ -z "$(find_left)" ] || fail "mount folder left behind: $(find_left)"
  done

  CASE="a disk left under the same process id is detached first"
  reset_fixtures
  run_ok FAKE_UNAME=Darwin bash -c 'mkdir -m 700 "$FAKE_ROOT/mem/afm-$UID" && mkdir "$FAKE_ROOT/mem/afm-$UID/$$" && echo "/dev/disk25s1 on $FAKE_ROOT/mem/afm-$UID/$$ (apfs)" > "$FAKE_DIR/mounts" && exec "$@"' _ "${run[@]}" run
  has "$FAKE_DIR/disks" "hdiutil detach /dev/disk25s1 -force"
  test_env_is "$memory_tmp" "$memory_tmp/db-template"

  CASE="a folder that stays taken is not reused"
  reset_fixtures
  run_ok FAKE_UNAME=Darwin bash -c 'mkdir -m 700 "$FAKE_ROOT/mem/afm-$UID" && mkdir "$FAKE_ROOT/mem/afm-$UID/$$" && : > "$FAKE_ROOT/mem/afm-$UID/$$/file" && exec "$@"' _ "${run[@]}" run
  disks_are ""
  test_env_is "$scratch_tmp" "$disk_db"
  compgen -G "$mem/*/file" > /dev/null || fail "a folder with content was removed"

  for stop in INT=130 TERM=143 HUP=129; do
    CASE="${stop%%=*} detaches the memory disk"
    interrupted "${stop%%=*}" "${stop#*=}" "run-server run-other" FAKE_UNAME=Darwin
    has "$FAKE_DIR/disks" "hdiutil detach /dev/disk11s1 -force"
    no_memory_disk_left
  done

  CASE="a closed output detaches the memory disk"
  output_closed separate
  grep -qE '^\++ kill -TERM -- -[1-9][0-9]*$' "$OUT" || fail "no job group was stopped"
  if grep -E '^\++ kill -TERM ' "$OUT" | grep -qvE '^\++ kill -TERM -- -[1-9][0-9]*$'; then
    fail "cleanup signalled something that is not a job group"
  fi
  nothing_left

  CASE="closed output and errors detach the memory disk"
  output_closed same
  nothing_left

  CASE="a failed detach warning with closed errors still removes the work folder"
  output_closed same FAKE_DETACH_FAIL=1
  [ -z "$(cd "$TMP_DIR/scratch" && ls -d af-server-tests.* 2>/dev/null)" ] || fail "work folder left behind"

  CASE="a detach warning to a closed error output after a full run still removes the work folder"
  errors_closed FAKE_DETACH_FAIL=1
  has "$OUT" "모두 끝: 종료값 0"
  [ -z "$(cd "$TMP_DIR/scratch" && ls -d af-server-tests.* 2>/dev/null)" ] || fail "work folder left behind"

  CASE="the server binary is run once before the server tests"
  reset_fixtures
  mkdir -p "$TMP_DIR/target/debug"
  printf '#!/bin/sh\nsleep 1\necho "server-first-run $*" >> "$FAKE_DIR/timeline"\n' > "$TMP_DIR/target/debug/af-desk-server"
  chmod +x "$TMP_DIR/target/debug/af-desk-server"
  run_ok "${run[@]}" run
  has "$FAKE_DIR/timeline" "server-first-run --help"
  [ "$(grep -n -m1 '^server-first-run ' "$FAKE_DIR/timeline" | cut -d: -f1)" -lt "$(grep -n -m1 -x 'begin run-server' "$FAKE_DIR/timeline" | cut -d: -f1)" ] \
    || fail "server tests started before the first run of the server binary"
  rm "$TMP_DIR/target/debug/af-desk-server"

  CASE="the git stand-in is skipped"
  reset_fixtures
  run_ok PATH="$TMP_DIR/shim:$FAKE_BIN:$PATH" "${run[@]}" run
  git_is "$TMP_DIR/scratch/af-server-tests\.[^/]+/git-bin/git -> $DIRECT_GIT"
  grep -qE '/git-bin/git$' "$FAKE_DIR/exec-path" && grep -qxF -- "$DIRECT_GIT" "$FAKE_DIR/exec-path" \
    || fail "exec path of the link and of git were not both asked: $(cat "$FAKE_DIR/exec-path")"

  for differs in by-location link-fails real-fails; do
    CASE="the link is not used when its exec path cannot be matched: $differs"
    reset_fixtures
    run_ok PATH="$TMP_DIR/shim:$FAKE_BIN:$PATH" FAKE_EXEC_PATH="$differs" "${run[@]}" run
    git_is "$SHIM_GIT -> "
    lacks "$FAKE_DIR/git" "path-has-git-bin"
    lacks "$FAKE_DIR/git" "git-bin-exists"
  done

  CASE="another git on PATH is kept"
  reset_fixtures
  run_ok "${run[@]}" run
  [ ! -f "$FAKE_DIR/xcrun" ] || fail "xcrun was called"
  lacks "$FAKE_DIR/git" "git-bin"

  for unusable in FAKE_XCRUN_FAIL=1 "FAKE_XCRUN_GIT=$SHIM_GIT" FAKE_XCRUN_GIT=/nonexistent/git; do
    CASE="the git stand-in stays when xcrun names no other git: $unusable"
    reset_fixtures
    run_ok PATH="$TMP_DIR/shim:$FAKE_BIN:$PATH" "$unusable" "${run[@]}" run
    git_is "$SHIM_GIT -> "
    lacks "$FAKE_DIR/git" "path-has-git-bin"
  done

  CASE="interrupt during the first builds"
  interrupted INT 130 "plain build-server"
  [ -z "$(ran_groups)" ] || fail "tests ran after interrupt: $(ran_groups)"

  CASE="interrupt while running: warm-server build-other"
  interrupted INT 130 "warm-server build-other"
  [ -z "$(ran_groups)" ] || fail "tests ran after interrupt: $(ran_groups)"

  CASE="interrupt while running: warm-other run-server"
  interrupted INT 130 "warm-other run-server"
  [ "$(ran_groups)" = "server " ] || fail "only server may run before other_warm ends: $(ran_groups)"

  for stop in TERM=143 HUP=129; do
    CASE="${stop%%=*} while all groups run"
    interrupted "${stop%%=*}" "${stop#*=}" "run-server run-other run-nested"
  done

  CASE="children that ignore TERM are killed"
  interrupted TERM 143 "run-server run-other" FAKE_IGNORE_TERM=1 SERVER_TESTS_STOP_SECONDS=1

  bad_ssot_line "af-protocol|flags:--doc"
  has "$OUT" "--doc"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--lib+--+--skip"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--lib+--+a)|all("
  bad_ssot_line "af-desk-server|flags:--features+other+--lib"
  has "$OUT" "--features test-support 가 없습니다"
  bad_ssot_line "af-desk-server|flags:--features+synthetic-provider+--test+gated"
  has "$OUT" "--features test-support 가 없습니다"
  bad_ssot_line "af-desk-server|flags:--features+test-support+--features+synthetic-provider"
  has "$OUT" "--test 가 없습니다"
  bad_ssot_line "af-protocol|flags:--features"
  bad_ssot_line "af-protocol|flags:--features+a)|all("
  bad_ssot_line "af-protocol|flags:--features+extra+--doc"
  has "$OUT" "--doc"
  bad_ssot_line "af-protocol|flags:--features+extra+--lib+--+--skip"
  bad_ssot_line "af-desk-server|flags:--lib"
  bad_ssot_line "af-desk-server|flags:--features+test-support"
  has "$OUT" "--test 가 없습니다"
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
af-desk-tools prebuilt_test_binaries prebuilt_test
af-desk-tools release_audit_gate audit_test
af-desk-tools settings_effect_gate effect_test
af-protocol lib feature_discovery::tests::ts_gen_declarations_emit_expected_types
af-protocol lib z_test
af-review-gate bin/af-review-gate gate_test
af-review-gate lib gate_test
af-skills-sync list_pages pages_test
af-skills-sync sync_identity identity_test
af-skills-sync sync_matrix matrix_test'
  [ "$(cat "$OUT")" = "$expected" ] || fail "list output differs"
  lacks "$CALLS" "build "

  for case_spec in \
    'server=^af-desk-server ' \
    'other=^af-(protocol|review-gate|skills-sync) |test feature_map_cli ' \
    'nested=test (release_audit_gate|settings_effect_gate|prebuilt_test_binaries) '; do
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
  has "$OUT" "cargo 15건, 추가 1건"
  has "$OUT" "추가 시험 (nextest 만): $EXTRA_TEST"
  lacks "$CALLS" "build "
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
  lacks "$OUT" "$EXTRA_TEST"

  CASE="verify: the allowed name in another package is still a difference"
  reset_fixtures
  echo "af-review-gate lib - ${EXTRA_TEST##* }" >> "$FAKE_DIR/universe"
  run_blocked "${run[@]}" verify
  has "$OUT" "af-review-gate lib ${EXTRA_TEST##* }"

  CASE="verify: a listed extra test is gone"
  reset_fixtures
  drop_tests "${EXTRA_TEST##* }"
  run_blocked "${run[@]}" verify
  has "$OUT" "NEXTEST_EXTRA_TESTS"
  has "$OUT" "$EXTRA_TEST"

  CASE="verify: cargo also runs a listed extra test"
  reset_fixtures
  {
    artifact lib af_protocol af_protocol-4
    printf '     Running unittests src/lib.rs (t/debug/deps/af_protocol-4)\n'
    printf '%s: test\nz_test: test\n' "${EXTRA_TEST##* }"
  } > "$FAKE_DIR/cargo-af-protocol"
  run_blocked "${run[@]}" verify
  has "$OUT" "NEXTEST_EXTRA_TESTS"
  has "$OUT" "$EXTRA_TEST"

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

  CASE="a filter matches names inside a merged file, not the file name"
  reset_fixtures
  printf 'TEST|server-rs/Cargo.toml|af-desk-server|flags:--features+test-support+--test+extra+--+extra\n' >> "$FAKE_DIR/ssot"
  echo "af-desk-server test all extra::other" >> "$FAKE_DIR/universe"
  run_ok "${run[@]}" run
  has "$CALLS" "(kind(test) & binary(=all) & test(/^(extra)::.*(extra)/))"
  has "$RAN" "extra::extra_test"
  lacks "$RAN" "extra::other"

  CASE="verify: a merged test is lost"
  reset_fixtures
  drop_tests 'alpha::a_test'
  run_blocked "${run[@]}" verify
  has "$OUT" "af-desk-server alpha a_test"

  for place in alpha.rs common/codemode.rs; do
    CASE="merged source re-runs itself with --exact: $place"
    reset_fixtures
    echo 'let args = ["--exact", "name"];' > "$FAKE_CRATE/tests/$place"
    run_blocked "${run[@]}" run
    has "$OUT" "$place"
    lacks "$CALLS" "nextest run"
  done

  CASE="unmerged source may re-run itself with --exact"
  reset_fixtures
  echo 'let args = ["--exact", "name"];' > "$FAKE_CRATE/tests/stray.rs"
  run_ok "${run[@]}" run

  CASE="merged list points to a missing file"
  reset_fixtures
  rm "$FAKE_CRATE/tests/alpha.rs"
  run_blocked "${run[@]}" run
  has "$OUT" "alpha.rs"
  lacks "$CALLS" "nextest run"

  CASE="merged list is gone"
  reset_fixtures
  rm "$FAKE_CRATE/tests/suite/all.rs"
  run_blocked "${run[@]}" run
  has "$OUT" "합친 시험 목록이 없습니다"
  lacks "$CALLS" "nextest run"

  for broken in 'mod stray;' '#[path = "../stray.rs"]' $'#[path = "../stray.rs"]\nmod other;' 'pub mod stray {}'; do
    CASE="merged list has another shape: $broken"
    reset_fixtures
    printf '%s\n' "$broken" >> "$FAKE_CRATE/tests/suite/all.rs"
    run_blocked "${run[@]}" run
    has "$OUT" "줄 형식"
    lacks "$CALLS" "nextest run"
  done

  CASE="extra feature lines run one by one after nested, with the SSOT arguments"
  feature_fixtures
  run_ok CARGO_BUILD_BUILD_DIR="/caller/build" "${run[@]}" run
  called "$SERVER_FEATURE_CALL"
  called "$PROTOCOL_FEATURE_CALL"
  [ "$(grep -c '^test --no-fail-fast ' "$CALLS")" = 2 ] || fail "each feature line must run once"
  warm_head="test --locked --manifest-path server-rs/Cargo.toml -p"
  called "$warm_head af-desk-server --features test-support --features synthetic-provider --test gated -- --list"
  called "$warm_head af-protocol --features extra --lib -- --list"
  [ "$(grep -c '^test ' "$CALLS")" = 4 ] || fail "each feature line is run once before the tests and once as a test"
  for pkg in af-desk-server af-protocol; do
    called "listdir $pkg $TMP_DIR/target/nested"
    called "featurebuilddir list-$pkg $TMP_DIR/target"
    before "list-feature-$pkg" run-nested
  done
  for isolated in plain nextest-server nextest-other run-server run-other run-nested; do
    called "buildenv $isolated builddir="
  done
  has "$CALLS" "nextest build server $base $server_select $list_args"
  has "$CALLS" "nextest build other $base $other_select $list_args"
  has "$CALLS" "/server.binaries.json -E $server_expr --profile server $tail_args"
  has "$CALLS" "/other.binaries.json -E $other_expr & not $nested_expr --profile other $tail_args"
  [ "$(wc -l < "$RAN" | tr -d ' ')" = 16 ] || fail "nextest tests changed"
  before run-nested feature-af-desk-server
  before feature-af-desk-server feature-af-protocol
  for pkg in af-desk-server af-protocol; do
    called "featureenv $pkg target=$TMP_DIR/target/nested binaries= server="
    called "featurebuilddir run-$pkg $TMP_DIR/target"
    has "$OUT" "fake feature output $pkg"
  done
  has "$OUT" "nested 끝: 종료값 0"

  for group in server other; do
    CASE="$group binaries.json has no runnable binaries to warm"
    reset_fixtures
    run_blocked FAKE_EMPTY_WARM="$group" "${run[@]}" run
    has "$OUT" "FAIL: nextest 묶음 $group 의 시험 실행 파일을 미리 실행하지 못했습니다."
    has "$OUT" "FAIL: 단계 ${group}_warm: fail"
  done

  CASE="sccache wrapper is enabled by default when installed and disabled by opt-out flags"
  sc_bin="$TMP_DIR/sc-bin"
  rm -rf "$sc_bin"
  mkdir -p "$sc_bin"
  printf '#!/bin/sh\nexit 0\n' > "$sc_bin/sccache"
  chmod +x "$sc_bin/sccache"
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" CARGO_INCREMENTAL=1 CARGO_BUILD_INCREMENTAL=1 "${run[@]}" run
  called "sccache nextest-server wrapper=set:sccache devinc=false testinc=false devcgu=256 testcgu=256 inc= ioerr=1 cargoi= cargobi="
  for group in server other nested; do
    called "sccache run-$group wrapper=:"
  done
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" CARGO_PROFILE_DEV_INCREMENTAL=true CARGO_PROFILE_TEST_CODEGEN_UNITS=16 SCCACHE_IGNORE_SERVER_IO_ERROR=0 "${run[@]}" run
  called "sccache nextest-server wrapper=set:sccache devinc=true testinc=false devcgu=256 testcgu=16 inc= ioerr=0 cargoi= cargobi="
  for off in AF_SCCACHE_OFF=1 AFDESK_B_OFF=1 AF_B_OFF=1; do
    reset_fixtures
    run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" "$off" "${run[@]}" run
    called "sccache nextest-server wrapper=set: devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  done
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" AF_SCCACHE_OFF=1 RUSTC_WRAPPER=/custom/w "${run[@]}" run
  called "sccache nextest-server wrapper=set:/custom/w devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" RUSTC_WRAPPER=custom "${run[@]}" run
  called "sccache nextest-server wrapper=set:custom devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  for group in server other nested; do
    called "sccache run-$group wrapper=set:custom"
  done
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" RUSTC_WRAPPER= "${run[@]}" run
  called "sccache nextest-server wrapper=set: devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" CARGO_BUILD_RUSTC_WRAPPER=custom "${run[@]}" run
  called "sccache nextest-server wrapper=: devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  reset_fixtures
  run_ok PATH="$sc_bin:$FAKE_BIN:$PATH" CARGO_BUILD_RUSTC_WRAPPER= "${run[@]}" run
  called "sccache nextest-server wrapper=: devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  reset_fixtures
  run_ok PATH="$FAKE_BIN:/usr/bin:/bin" "${run[@]}" run
  called "sccache nextest-server wrapper=: devinc= testinc= devcgu= testcgu= inc= ioerr= cargoi= cargobi="
  rm -rf "$sc_bin"

  CASE="other starts while the feature build is still running and nested waits for it"
  feature_fixtures
  run_ok FAKE_MEET="list-feature-af-desk-server:run-other" FAKE_SLOW="list-feature-af-protocol" "${run[@]}" run
  lacks "$CALLS" "no overlap"
  before list-feature-af-desk-server run-nested
  before list-feature-af-protocol run-nested

  CASE="other waits for the feature build when it shares the nested target"
  feature_fixtures
  run_blocked FAKE_FAIL_BUILD=af-desk-server FAKE_SLOW="list-feature-af-protocol" "${run[@]}" run
  has "$OUT" "FAIL: 단계 plain: fail"
  before list-feature-af-protocol run-other
  before list-feature-af-protocol run-nested

  CASE="a failing feature build fails the run"
  feature_fixtures
  run_blocked FAKE_FAIL_LIST=af-protocol "${run[@]}" run
  has "$OUT" "FAIL: 단계 feature_build: fail"
  [ "$(ran_groups)" = "nested other server " ] || fail "groups: $(ran_groups)"
  called "$SERVER_FEATURE_CALL"
  called "$PROTOCOL_FEATURE_CALL"

  CASE="no feature line means no feature build"
  reset_fixtures
  run_ok "${run[@]}" run
  has "$OUT" "feature_build 끝: 종료값 0"
  no_cargo_test

  CASE="a feature on another package is run separately even when it is test-support"
  reset_fixtures
  add_ssot_line "af-review-gate|flags:--features+test-support+--lib"
  run_ok "${run[@]}" run
  called "$FEATURE_HEAD af-review-gate --features test-support --lib"

  for pkg in af-desk-server af-protocol; do
    CASE="feature line fails: $pkg"
    feature_fixtures
    run_blocked FAKE_FAIL_FEATURE="$pkg" "${run[@]}" run
    has "$OUT" "FAIL: 기능 줄 종료값 101: -p $pkg"
    has "$OUT" "FAIL: 단계 nested: fail"
    called "$SERVER_FEATURE_CALL"
    called "$PROTOCOL_FEATURE_CALL"

    CASE="feature line runs no test: $pkg"
    feature_fixtures
    run_blocked FAKE_EMPTY_FEATURE="$pkg" "${run[@]}" run
    has "$OUT" "FAIL: 기능 줄이 실행한 시험이 0건입니다: -p $pkg"
    has "$OUT" "FAIL: 단계 nested: fail"
    called "$SERVER_FEATURE_CALL"
    called "$PROTOCOL_FEATURE_CALL"
  done

  CASE="feature lines still run when the nested group fails"
  feature_fixtures
  run_blocked FAKE_FAIL_GROUP=nested "${run[@]}" run
  has "$OUT" "nextest 묶음 nested 종료값 100"
  has "$OUT" "nested 끝: 종료값 100"
  called "$SERVER_FEATURE_CALL"
  called "$PROTOCOL_FEATURE_CALL"

  CASE="feature lines that could not run are named"
  feature_fixtures
  run_blocked FAKE_FAIL_BUILD_GROUP=other "${run[@]}" run
  has "$OUT" "FAIL: 기능 줄을 돌리지 못했습니다: -p af-desk-server --features test-support --features synthetic-provider --test gated"
  has "$OUT" "FAIL: 기능 줄을 돌리지 못했습니다: -p af-protocol --features extra --lib"
  no_cargo_test

  for stop in INT=130 TERM=143; do
    CASE="${stop%%=*} while a feature line runs"
    SETUP=feature_fixtures
    interrupted "${stop%%=*}" "${stop#*=}" "feature-af-desk-server"
    SETUP=reset_fixtures
    lacks "$CALLS" "$PROTOCOL_FEATURE_CALL"
  done

  CASE="list includes feature line tests"
  feature_fixtures
  run_ok "${run[@]}" list
  [ "$(grep -c . "$OUT")" = 18 ] || fail "list count differs"
  [ "$(tail -2 "$OUT")" = 'af-desk-server gated gated_test [features: synthetic-provider]
af-protocol lib one::extra_test [features: extra]' ] || fail "feature tests missing from list"
  called "listdir af-desk-server $TMP_DIR/target/nested"
  called "listdir af-protocol $TMP_DIR/target/nested"
  called "featurebuilddir list-af-desk-server $TMP_DIR/target"
  called "featurebuilddir list-af-protocol $TMP_DIR/target"
  lacks "$CALLS" "test --no-fail-fast"

  CASE="verify includes feature line tests"
  feature_fixtures
  run_ok "${run[@]}" verify
  has "$OUT" "기능 시험 (cargo test 로 따로): af-desk-server gated gated_test [features: synthetic-provider]"
  has "$OUT" "기능 시험 (cargo test 로 따로): af-protocol lib one::extra_test [features: extra]"
  has "$OUT" "cargo 15건, 추가 1건"
  list_head="test --locked --manifest-path server-rs/Cargo.toml -p"
  list_tail="--message-format=json-render-diagnostics -- --list"
  called "$list_head af-desk-server --features test-support --features synthetic-provider --test gated $list_tail"
  called "$list_head af-protocol --features extra --lib $list_tail one::"

  for command in list verify; do
    CASE="$command: a feature line selects nothing"
    feature_fixtures
    { artifact test gated gated-20; printf '     Running tests/gated.rs (t/debug/deps/gated-20)\n'; } \
      > "$FAKE_DIR/feature-af-desk-server"
    run_blocked "${run[@]}" "$command"
    has "$OUT" "기능 줄이 고른 시험이 0건입니다: -p af-desk-server"
  done

  CASE="list: cargo cannot list a feature line"
  feature_fixtures
  run_blocked FAKE_FAIL_LIST=af-protocol "${run[@]}" list
  has "$OUT" "cargo test --list 가 실패했습니다 (af-protocol)"

  CASE="database files in the merged list run once from all, the rest as their own binaries"
  db_fixtures
  run_ok "${run[@]}" run
  db_build="nextest build other list --locked --manifest-path server-rs/Cargo.toml -p af-protocol -p af-review-gate -p af-desk-tools -p af-skills-sync -p af-desk-db --lib --bins"
  for name in all feature_map_cli list_pages lonely prebuilt_test_binaries release_audit_gate settings_effect_gate sync_identity sync_matrix; do
    db_build="$db_build --test $name"
  done
  called "$db_build --list-type binaries-only --message-format json"
  has "$CALLS" "(kind(test) & binary(=all) & test(/^(ledger|rooms)::/))"
  [ "$(grep -E '^(nested|other) af-desk-db' "$RAN" | LC_ALL=C sort)" = 'other af-desk-db db_lib_test
other af-desk-db::all ledger::ledger_test
other af-desk-db::all rooms::rooms_test
other af-desk-db::lonely lonely_test' ] || fail "database tests are lost or run twice"
  [ "$(wc -l < "$RAN" | tr -d ' ')" = 20 ] || fail "tests of other packages changed"

  CASE="list names merged database tests by their file"
  db_fixtures
  run_ok "${run[@]}" list
  [ "$(grep '^af-desk-db ' "$OUT")" = 'af-desk-db ledger ledger_test
af-desk-db lib db_lib_test
af-desk-db lonely lonely_test
af-desk-db rooms rooms_test' ] || fail "database list differs"

  CASE="verify compares merged database tests with cargo test"
  db_fixtures
  run_ok "${run[@]}" verify
  has "$OUT" "cargo 19건, 추가 1건"

  CASE="verify splits merged database tests from cargo test all target"
  db_fixtures
  printf 'TEST|server-rs/Cargo.toml|af-desk-db|flags:--lib+--test+all\n' > "$FAKE_DIR/ssot.next"
  grep -v '|af-desk-db|' "$FAKE_DIR/ssot" >> "$FAKE_DIR/ssot.next"
  mv "$FAKE_DIR/ssot.next" "$FAKE_DIR/ssot"
  drop_tests '^af-desk-db test (ledger|lonely|rooms) '
  jq -c 'map(if .name == "af-desk-db" then .targets = [{kind: ["test"], name: "all"}] else . end)' \
    "$FAKE_DIR/packages" > "$FAKE_DIR/packages.next"
  mv "$FAKE_DIR/packages.next" "$FAKE_DIR/packages"
  {
    artifact lib af_desk_db af_desk_db-30
    artifact test all all-31
    printf '     Running unittests src/lib.rs (t/debug/deps/af_desk_db-30)\ndb_lib_test: test\n'
    printf '     Running tests/suite/all.rs (t/debug/deps/all-31)\nledger::ledger_test: test\nrooms::rooms_test: test\n'
  } > "$FAKE_DIR/cargo-af-desk-db"
  run_ok "${run[@]}" verify
  has "$OUT" "cargo 18건, 추가 1건"
  drop_tests 'ledger::ledger_test'
  run_blocked "${run[@]}" verify
  has "$OUT" "af-desk-db ledger ledger_test"

  CASE="a merged database test that is not built is a difference"
  db_fixtures
  drop_tests 'ledger::ledger_test'
  run_blocked "${run[@]}" verify
  has "$OUT" "af-desk-db ledger ledger_test"

  CASE="the package list cannot be read while listing"
  db_fixtures
  run_blocked FAKE_FAIL_METADATA=1 "${run[@]}" list
  has "$OUT" "cargo nextest list 가 실패했습니다 (other)"

  CASE="the database merged list points to a missing file"
  db_fixtures
  rm "$FAKE_REPO/server-rs/crates/af-desk-db/tests/ledger.rs"
  run_blocked "${run[@]}" run
  has "$OUT" "server-rs/crates/af-desk-db/tests/suite/all.rs 가 없는 시험 파일을 가리킵니다"
  lacks "$CALLS" "nextest run"

  CASE="merged database source re-runs itself with --exact"
  db_fixtures
  echo 'let args = ["--exact", "name"];' > "$FAKE_REPO/server-rs/crates/af-desk-db/tests/ledger.rs"
  run_blocked "${run[@]}" run
  has "$OUT" "af-desk-db/tests/ledger.rs"
  lacks "$CALLS" "nextest run"
  rm -rf "$FAKE_REPO/server-rs/crates/af-desk-db"

  CASE="live SSOT and live merged list select every server test once"
  reset_fixtures
  real="$REPO_ROOT/$SERVER_CRATE_REL"
  rm -rf "$FAKE_CRATE"
  mkdir -p "$FAKE_CRATE"
  cp -R "$real/Cargo.toml" "$real/tests" "$FAKE_CRATE/"
  provider_registry_fixtures
  bash "$REPO_ROOT/tools/check-adr-ci.sh" --print-ssot > "$FAKE_DIR/ssot"
  drop_tests '^af-desk-server test '
  names="$(awk -F '|' '$1 == "TEST" && $2 == "server-rs/Cargo.toml" && $3 == "af-desk-server" {
    count = split($4, flag, "+")
    for (i = 1; i < count; i++) if (flag[i] ~ /--features$/ && flag[i + 1] != "test-support") next
    for (i = 1; i < count; i++) if (flag[i] == "--test") print flag[i + 1]
  }' "$FAKE_DIR/ssot" | LC_ALL=C sort -u)"
  total=0
  for name in $names; do
    total=$((total + 1))
    if grep -qxF -- "mod $name;" "$real/tests/suite/all.rs"; then
      echo "af-desk-server test all $name::live_test" >> "$FAKE_DIR/universe"
    else
      echo "af-desk-server test $name live_test" >> "$FAKE_DIR/universe"
    fi
  done
  [ "$total" -gt 0 ] || fail "live SSOT names no server test file"
  db="$REPO_ROOT/server-rs/crates/af-desk-db"
  mkdir -p "$FAKE_REPO/server-rs/crates/af-desk-db"
  cp -R "$db/tests" "$FAKE_REPO/server-rs/crates/af-desk-db/"
  for file in "$db"/tests/*.rs; do
    name="${file##*/}"
    name="${name%.rs}"
    grep -qxF -- "mod $name;" "$db/tests/suite/all.rs" || grep -qF -- '"--exact"' "$file" \
      || fail "database test file is not in tests/suite/all.rs: $name"
  done
  for subdir in "$db"/tests/*/; do
    [ -f "$subdir/main.rs" ] || continue
    subname="${subdir%/}"
    subname="${subname##*/}"
    for file in "$subdir"/*.rs; do
      name="${file##*/}"
      name="${name%.rs}"
      [ "$name" = main ] && continue
      grep -qxF -- "mod $name;" "$subdir/main.rs" || grep -qF -- '"--exact"' "$file" \
        || fail "database test file is not in tests/$subname/main.rs: $name"
    done
  done
  db_names="$(awk -F '|' '$1 == "TEST" && $3 == "af-desk-db" {
    count = split($4, flag, "+")
    for (i = 1; i < count; i++) if (flag[i] == "--test") print flag[i + 1]
  }' "$FAKE_DIR/ssot" | LC_ALL=C sort -u)"
  db_total=0
  for name in $db_names; do
    if [ "$name" = all ]; then
      for mod in $(awk '/^mod [A-Za-z0-9_]+;$/ { sub(/;$/, "", $2); print $2 }' "$db/tests/suite/all.rs" | LC_ALL=C sort -u); do
        db_total=$((db_total + 1))
        echo "af-desk-db test all $mod::live_db_test" >> "$FAKE_DIR/universe"
      done
    else
      db_total=$((db_total + 1))
      echo "af-desk-db test $name live_db_test" >> "$FAKE_DIR/universe"
      ! grep -qxF -- "mod $name;" "$db/tests/suite/all.rs" \
        || echo "af-desk-db test all $name::live_db_test" >> "$FAKE_DIR/universe"
    fi
  done
  [ "$db_total" -gt 0 ] || fail "live SSOT names no database test file"
  packages_from_universe
  run_ok "${run[@]}" run
  [ "$(grep -cE '( |::)live_test$' "$RAN")" = "$total" ] || fail "live server tests lost or run twice"
  [ "$(grep -cE '( |::)live_db_test$' "$RAN")" = "$db_total" ] || fail "live database tests lost or run twice"
  awk -F '|' '$1 == "TEST" && $2 == "server-rs/Cargo.toml" {
    spec = substr($4, 7)
    count = split(spec, flag, "+")
    for (i = 1; i < count; i++)
      if (flag[i] == "--features" && ($3 != "af-desk-server" || flag[i + 1] != "test-support")) {
        gsub(/\+/, " ", spec)
        print $3 " " spec
        next
      }
  }' "$FAKE_DIR/ssot" > "$TMP_DIR/live.features"
  while read -r line; do
    called "$FEATURE_HEAD $line"
  done < "$TMP_DIR/live.features"
  run_ok "${run[@]}" list
  for name in $names; do
    grep -qxF -- "af-desk-server $name live_test" "$OUT" || fail "live SSOT does not select $name"
  done
  for expected_place in \
    nested=af-desk-tools::release_audit_gate \
    nested=af-desk-tools::settings_effect_gate \
    nested=af-desk-tools::prebuilt_test_binaries \
    other=af-skills-sync::sync_identity \
    other=af-skills-sync::sync_matrix; do
    [ "$(awk -v id="${expected_place#*=}" '$2 == id { print $1 }' "$RAN")" = "${expected_place%%=*}" ] \
      || fail "live SSOT does not run ${expected_place#*=} only in ${expected_place%%=*}"
  done
  has "$CALLS" "nextest run server "
  has "$CALLS" "nextest run other "
  rm -rf "$FAKE_REPO/server-rs/crates/af-desk-db"

  CASE="provider CLI shims block registered binaries and report test name"
  reset_fixtures
  real_shadow_dir="$TMP_DIR/real-shadow"
  rm -rf "$real_shadow_dir"
  mkdir -p "$real_shadow_dir"
  cat > "$real_shadow_dir/alpha-cli" <<SH
#!/bin/sh
echo REAL_CALLED > "$FAKE_DIR/real-cli-called"
exit 0
SH
  chmod +x "$real_shadow_dir/alpha-cli"
  run_blocked env PATH="$FAKE_BIN:$real_shadow_dir:$PATH" \
    FAKE_SECRET_TOKEN="secret-never-log-3168" \
    FAKE_INVOKE_GROUP=server FAKE_INVOKE_CLI=alpha-cli \
    FAKE_INVOKE_TEST="alpha::calls_real_cli" \
    "${run[@]}" run
  has "$OUT" "차단된 실제 프로바이더 CLI 호출이 감지되었습니다"
  has "$OUT" "binary=alpha-cli"
  has "$OUT" "test=alpha::calls_real_cli"
  lacks "$OUT" "secret-never-log-3168"
  [ ! -e "$FAKE_DIR/real-cli-called" ] || fail "real CLI behind shim must not execute"

  CASE="provider CLI shim extracts --exact test name when NEXTEST_TEST_NAME is unset"
  reset_fixtures
  run_blocked FAKE_INVOKE_GROUP=server FAKE_INVOKE_CLI=beta-cli \
    FAKE_INVOKE_EXACT="beta::exact_cli_call" \
    "${run[@]}" run
  has "$OUT" "binary=beta-cli"
  has "$OUT" "test=beta::exact_cli_call"

  CASE="provider CLI shim blocks calls during verify"
  reset_fixtures
  run_blocked FAKE_INVOKE_GROUP=list FAKE_INVOKE_CLI=alpha-cli \
    FAKE_INVOKE_TEST="verify::invokes_cli" \
    "${run[@]}" verify
  has "$OUT" "binary=alpha-cli"
  has "$OUT" "test=verify::invokes_cli"

  CASE="provider CLI block puts shims first, does not force discovery vars, and unsets inherited bypass vars"
  reset_fixtures
  run_ok "${run[@]}" run
  pathfirst_line="$(sed -n 's/^pathfirst server //p' "$CALLS" | head -n 1)"
  case "$pathfirst_line" in
    /*/provider-block-bin) ;;
    *) fail "shim dir not absolute and first in PATH: '$pathfirst_line'" ;;
  esac
  lacks "$CALLS" "bypassenv server "
  has "$CALLS" "livedisc server 1"
  reset_fixtures
  run_ok env \
    AFDESK_DISABLE_LIVE_MODEL_DISCOVERY="0" \
    AFDESK_TEST_PROVIDER_BIN="/host/bypass/cli" \
    AFDESK_ISOLATED_BIN_DIR="/host/isolated bin" \
    AFDESK_TEST_DISCOVERY_BIN_ALPHA="/host/discovery/alpha bin" \
    AFDESK_TEST_DISCOVERY_BIN_BETA-LOCAL="/host/discovery/beta local" \
    "${RUNNER_ENV[@]}" "${run[@]}" run
  lacks "$CALLS" "bypassenv server "
  has "$CALLS" "livedisc server 1"
  lacks "$CALLS" "livedisc server 0"

  CASE="adapter file with multiple binary_name entries blocks all non-test binaries"
  reset_fixtures
  prov_dir="$FAKE_REPO/server-rs/crates/af-desk-server/src/providers"
  cat > "$prov_dir/alpha.rs" <<'RS'
impl ProviderAdapter for AlphaAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "alpha",
        binary_name: "alpha-cli",
    };
}
const ALT_DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
    id: "alpha-alt",
    binary_name: "alpha-alt-cli",
};
#[cfg(not(test))]
mod prod_extra {
    const EXTRA: ProviderDescriptor = ProviderDescriptor {
        id: "alpha-prod",
        binary_name: "alpha-prod-cli",
    };
}
#[cfg(test)]
mod tests {
    const DUMMY: ProviderDescriptor = ProviderDescriptor {
        id: "dummy",
        binary_name: "alpha-test-dummy",
    };
}
RS
  run_blocked FAKE_INVOKE_GROUP=server FAKE_INVOKE_CLI=alpha-prod-cli \
    FAKE_INVOKE_TEST="alpha::calls_prod_cli" \
    "${run[@]}" run
  has "$OUT" "alpha-cli"
  has "$OUT" "alpha-alt-cli"
  has "$OUT" "alpha-prod-cli"
  lacks "$OUT" "alpha-test-dummy"
  has "$OUT" "binary=alpha-prod-cli"
  has "$OUT" "test=alpha::calls_prod_cli"

  CASE="adapter defined directly in mod.rs blocks its binary_name"
  reset_fixtures
  prov_dir="$FAKE_REPO/server-rs/crates/af-desk-server/src/providers"
  pol_dir="$FAKE_REPO/server-rs/crates/af-policy/src"
  cat > "$prov_dir/mod.rs" <<'RS'
use self::alpha::AlphaAdapter;
use self::beta::BetaAdapter;

supported_providers! {
    Alpha => AlphaAdapter,
    Beta => BetaAdapter,
    Inline => InlineAdapter,
}

impl ProviderAdapter for InlineAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "inline",
        binary_name: "inline-cli",
    };
}
#[cfg(test)]
mod tests {
    const DUMMY: ProviderDescriptor = ProviderDescriptor {
        id: "inline-dummy",
        binary_name: "inline-test-dummy",
    };
}
RS
  cat > "$pol_dir/providers.rs" <<'RS'
provider_registry! {
    Alpha => ProviderRegistration { id: "alpha", },
    Beta => ProviderRegistration { id: "beta-local", },
    Inline => ProviderRegistration { id: "inline", },
}
RS
  run_blocked FAKE_INVOKE_GROUP=server FAKE_INVOKE_CLI=inline-cli \
    FAKE_INVOKE_TEST="inline::calls_inline_cli" \
    "${run[@]}" run
  has "$OUT" "inline-cli"
  lacks "$OUT" "inline-test-dummy"
  has "$OUT" "binary=inline-cli"
  has "$OUT" "test=inline::calls_inline_cli"

  CASE="relative TMPDIR normalizes WORK_DIR to absolute path and blocks from another cwd"
  reset_fixtures
  rel_tmp="$TMP_DIR/rel tmp base"
  rm -rf "$rel_tmp" "$TMP_DIR/other-cwd"
  mkdir -p "$rel_tmp" "$TMP_DIR/other-cwd"
  run_blocked bash -c 'cd "$1" && shift && TMPDIR="./rel tmp base" exec "$@"' _ "$TMP_DIR" \
    env -u AFDESK_SERVER_BIN -u AF_DESK_SERVER_BIN \
    FAKE_ROOT="$TMP_DIR" FAKE_XCRUN_GIT="$DIRECT_GIT" \
    PATH="$FAKE_BIN:$PATH" FAKE_DIR="$FAKE_DIR" CARGO_TARGET_DIR="$TMP_DIR/target" \
    FAKE_INVOKE_GROUP=server FAKE_INVOKE_CLI=alpha-cli \
    FAKE_INVOKE_CWD="$TMP_DIR/other-cwd" \
    FAKE_INVOKE_TEST="alpha::from_other_cwd" \
    "${run[@]}" run
  rel_pathfirst="$(sed -n 's/^pathfirst server //p' "$CALLS" | head -n 1)"
  case "$rel_pathfirst" in
    /*/rel\ tmp\ base/af-server-tests.*/provider-block-bin) ;;
    *) fail "relative TMPDIR did not normalize to absolute path: '$rel_pathfirst'" ;;
  esac
  rel_tmpdir_seen="$(sed -n 's/^server TMPDIR=\(.*\) DB=.*/\1/p' "$FAKE_DIR/env" | head -n 1)"
  case "$rel_tmpdir_seen" in
    /*/rel\ tmp\ base) ;;
    *) fail "relative TMPDIR was not re-exported as absolute path: '$rel_tmpdir_seen'" ;;
  esac
  has "$OUT" "binary=alpha-cli"
  has "$OUT" "test=alpha::from_other_cwd"

  CASE="newly registered provider CLI is blocked dynamically without editing runner"
  reset_fixtures
  prov_dir="$FAKE_REPO/server-rs/crates/af-desk-server/src/providers"
  pol_dir="$FAKE_REPO/server-rs/crates/af-policy/src"
  cat > "$prov_dir/mod.rs" <<'RS'
use self::alpha::AlphaAdapter;
use self::beta::BetaAdapter;
use self::gamma::GammaAdapter;

supported_providers! {
    Alpha => AlphaAdapter,
    Beta => BetaAdapter,
    Gamma => GammaAdapter,
}
RS
  cat > "$prov_dir/gamma.rs" <<'RS'
impl ProviderAdapter for GammaAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "gamma-local",
        binary_name: "gamma-cli",
    };
}
RS
  cat > "$pol_dir/providers.rs" <<'RS'
provider_registry! {
    Alpha => ProviderRegistration { id: "alpha", },
    Beta => ProviderRegistration { id: "beta-local", },
    Gamma => ProviderRegistration { id: "gamma-local", },
}
RS
  run_blocked FAKE_INVOKE_GROUP=server FAKE_INVOKE_CLI=gamma-cli \
    FAKE_INVOKE_TEST="gamma::auto_discovered" \
    "${run[@]}" run
  has "$OUT" "binary=gamma-cli"
  has "$OUT" "test=gamma::auto_discovered"

  CASE="missing provider policy entry fails closed before running tests"
  reset_fixtures
  cat > "$FAKE_REPO/server-rs/crates/af-policy/src/providers.rs" <<'RS'
provider_registry! {
    Alpha => ProviderRegistration { id: "alpha", },
}
RS
  run_blocked "${run[@]}" run
  has "$OUT" "프로바이더 등록부에서 차단할 CLI 목록을 읽지 못했습니다"
  lacks "$CALLS" "nextest run"

  CASE="live repository provider registry parses cleanly"
  reset_fixtures
  prov_dir="$FAKE_REPO/server-rs/crates/af-desk-server/src/providers"
  pol_dir="$FAKE_REPO/server-rs/crates/af-policy/src"
  rm -rf "$prov_dir" "$pol_dir"
  mkdir -p "$(dirname "$prov_dir")" "$pol_dir"
  cp -R "$REPO_ROOT/server-rs/crates/af-desk-server/src/providers" "$prov_dir"
  cp "$REPO_ROOT/server-rs/crates/af-policy/src/providers.rs" "$pol_dir/providers.rs"
  run_ok "${run[@]}" run
  has "$OUT" "프로바이더 CLI 차단:"
  live_bin_count="$(sed -n 's/.*프로바이더 CLI 차단: \([0-9][0-9]*\)개.*/\1/p' "$OUT" | head -n 1)"
  [ -n "$live_bin_count" ] && [ "$live_bin_count" -ge 3 ] || fail "expected at least 3 live blocked CLIs, got '$live_bin_count'"

  CASE="timing report prints top 10 slowest tests sorted across groups"
  reset_fixtures
  run_ok FAKE_JUNIT_CASES=1 "${run[@]}" run
  has "$OUT" "==> 가장 긴 시험 상위 10개:"
  jq -e '
    (.targetSeconds == 298)
    and ((.slowestTests | length) == 10)
    and (.slowestTests[0].name == "srv_14.2")
    and (.slowestTests[1].name == "oth_12.7")
    and (.slowestTests[2].name == "srv_11.1")
    and (.slowestTests[9].name == "srv_3.3")
  ' "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "slowestTests mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"
  lacks "$OUT" "srv_2.2"
  lacks "$OUT" "경고: 전체 시험 시간"

  CASE="exceeding target seconds warns without failing"
  reset_fixtures
  run_ok FAKE_JUNIT_CASES=1 FAKE_SLOW="build-server run-server" SERVER_TESTS_TARGET_SECONDS=1 "${run[@]}" run
  has "$OUT" "경고: 전체 시험 시간"
  has "$OUT" "목표 1초(CPU 18개 기준, 현재 CPU 18개)를 넘었습니다. 실패로 처리하지 않습니다."

  CASE="target zero and B_OFF disable switches suppress warning and top 10"
  reset_fixtures
  run_ok FAKE_JUNIT_CASES=1 FAKE_SLOW="build-server run-server" SERVER_TESTS_TARGET_SECONDS=0 "${run[@]}" run
  has "$OUT" "==> 가장 긴 시험 상위 10개:"
  lacks "$OUT" "경고: 전체 시험 시간"
  run_ok FAKE_JUNIT_CASES=1 FAKE_SLOW="build-server run-server" SERVER_TESTS_TARGET_SECONDS=1 AF_TEST_TIME_GUARD_OFF=1 "${run[@]}" run
  lacks "$OUT" "==> 가장 긴 시험 상위 10개:"
  lacks "$OUT" "경고: 전체 시험 시간"
  run_ok FAKE_JUNIT_CASES=1 FAKE_SLOW="build-server run-server" SERVER_TESTS_TARGET_SECONDS=1 AFDESK_B_OFF=1 "${run[@]}" run
  lacks "$OUT" "==> 가장 긴 시험 상위 10개:"
  lacks "$OUT" "경고: 전체 시험 시간"

  CASE="invalid SERVER_TESTS_TARGET_SECONDS fails fast before build"
  for value in abc 1000000000; do
    reset_fixtures
    run_blocked "SERVER_TESTS_TARGET_SECONDS=$value" "${run[@]}" run
    has "$OUT" "SERVER_TESTS_TARGET_SECONDS 는 0 이상의 정수여야 합니다: '$value'"
    lacks "$CALLS" "nextest run"
  done

  CASE="slowestTests sorts by unrounded seconds before rounding"
  reset_fixtures
  mkdir -p "$TMP_DIR/target/nextest/server"
  FAKE_JUNIT_ROUNDING=1 run_ok "${run[@]}" run
  jq -e '(.slowestTests[0].name == "later_raw") and (.slowestTests[0].seconds == 1.0) and (.slowestTests[1].name == "earlier_raw") and (.slowestTests[1].seconds == 1.0)' \
    "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "raw rounding sort mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

  CASE="separate CARGO_TARGET_DIR aggregates real run results and ignores stale worktree nextest"
  feature_fixtures
  alt_target="$TMP_DIR/elsewhere/alt-target"
  junit_fx="$TMP_DIR/elsewhere/junit-fx"
  mkdir -p "$alt_target" "$junit_fx/server" "$junit_fx/other" "$junit_fx/nested"
  for group in server other nested; do
    mkdir -p "$FAKE_REPO/server-rs/target/nextest/$group"
    printf '<testsuites name="stale" tests="999" failures="0" errors="0"><testsuite name="stale" tests="999" failures="0" errors="0"><testcase classname="stale" name="stale_%s" time="99.9"/></testsuite></testsuites>\n' "$group" \
      > "$FAKE_REPO/server-rs/target/nextest/$group/junit.xml"
  done
  printf '<testsuites name="nextest-run" tests="2983" failures="98" errors="0"><testsuite name="s" tests="2983" failures="98" errors="0"><testcase classname="af-desk-server::all" name="slow_srv" time="12.3"/></testsuite></testsuites>\n' \
    > "$junit_fx/server/junit.xml"
  printf '<testsuites name="nextest-run" tests="5811" failures="29" errors="0"><testsuite name="o" tests="5811" failures="29" errors="0"><testcase classname="af-protocol" name="slow_oth" time="9.4"/></testsuite></testsuites>\n' \
    > "$junit_fx/other/junit.xml"
  printf '<testsuites name="nextest-run" tests="29" failures="4" errors="0"><testsuite name="n" tests="29" failures="4" errors="0"><testcase classname="af-desk-tools::prebuilt_test_binaries" name="slow_nst" time="7.1"/></testsuite></testsuites>\n' \
    > "$junit_fx/nested/junit.xml"
  run_blocked CARGO_TARGET_DIR="$alt_target" FAKE_JUNIT_DIR="$junit_fx" \
    FAKE_FAIL_GROUP=server FAKE_FEATURE_PASSED="af-desk-server:33 af-protocol:7" \
    "${run[@]}" run
  jq -e '
    def p(n): (.phases[] | select(.phase == n));
    .exitCode == 1
    and p("server").passed == 2885 and p("server").failed == 98 and p("server").ignored == 0
    and p("other").passed == 5782 and p("other").failed == 29 and p("other").ignored == 0
    and p("nested").passed == 65 and p("nested").failed == 4 and p("nested").ignored == 2
    and p("total").passed == 8732 and p("total").failed == 131 and p("total").ignored == 2
    and (.slowestTests | map(.name)) == ["slow_srv", "slow_oth", "slow_nst"]
  ' "$alt_target/nextest/default/timings.json" > /dev/null \
    || fail "separate target counts mismatch: $(cat "$alt_target/nextest/default/timings.json")"
  for group in server other nested; do
    has "$FAKE_REPO/server-rs/target/nextest/$group/junit.xml" "stale_$group"
    has "$alt_target/nextest/default/junit-$group.xml" "slow_"
    stored="$(sed -n "s/^storedir $group //p" "$CALLS")"
    case "$stored" in
      "$TMP_DIR/scratch/af-server-tests."*"/nextest") ;;
      *) fail "unexpected store dir for $group: '$stored'" ;;
    esac
  done

  CASE="default CARGO_TARGET_DIR unset ignores stale worktree nextest"
  feature_fixtures
  for group in server other nested; do
    mkdir -p "$FAKE_REPO/server-rs/target/nextest/$group"
    printf '<testsuites name="stale" tests="500" failures="0" errors="0"><testsuite name="stale" tests="500" failures="0" errors="0"/></testsuites>\n' \
      > "$FAKE_REPO/server-rs/target/nextest/$group/junit.xml"
  done
  run_ok env -u CARGO_TARGET_DIR FAKE_JUNIT_XML=1 "${run[@]}" run
  jq -e '
    def p(n): (.phases[] | select(.phase == n));
    p("server").passed == 5 and p("server").failed == 0 and p("server").ignored == 1
    and p("other").passed == 8 and p("other").failed == 0 and p("other").ignored == 0
    and p("nested").passed == 5 and p("nested").failed == 1 and p("nested").ignored == 2
    and p("total").passed == 18 and p("total").failed == 1 and p("total").ignored == 3
  ' "$FAKE_REPO/server-rs/target/nextest/default/timings.json" > /dev/null \
    || fail "default target counts mismatch: $(cat "$FAKE_REPO/server-rs/target/nextest/default/timings.json")"

  CASE="missing junit when group exits 0 fails without falling back to stale results"
  reset_fixtures
  mkdir -p "$FAKE_REPO/server-rs/target/nextest/server" "$TMP_DIR/target/nextest/server" "$TMP_DIR/target/nextest/default"
  echo '<testsuites name="stale" tests="77" failures="0" errors="0"><testsuite name="s" tests="77" failures="0" errors="0"/></testsuites>' \
    > "$FAKE_REPO/server-rs/target/nextest/server/junit.xml"
  cp "$FAKE_REPO/server-rs/target/nextest/server/junit.xml" "$TMP_DIR/target/nextest/server/junit.xml"
  run_blocked FAKE_SKIP_JUNIT_GROUP=server FAKE_JUNIT_XML=1 "${run[@]}" run
  has "$OUT" "FAIL: nextest 묶음 server 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다"
  [ ! -e "$TMP_DIR/target/nextest/default/junit-server.xml" ] || fail "missing junit must not copy stale file"
  jq -e '(.phases[] | select(.phase == "server") | .passed) == 0 and (.exitCode == 1)' \
    "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "missing junit must report zero for server: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

  CASE="missing junit on failed group preserves exit code and warns"
  reset_fixtures
  run_blocked FAKE_FAIL_GROUP=other FAKE_SKIP_JUNIT_GROUP=other FAKE_JUNIT_XML=1 "${run[@]}" run
  has "$OUT" "nextest 묶음 other 종료값 100"
  has "$OUT" "경고: nextest 묶음 other 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다"
  jq -e '(.phases[] | select(.phase == "other") | .passed) == 0 and (.exitCode == 1)' \
    "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "missing failed junit mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

  CASE="store permission denied keeps exit code 96 and skips stale junit"
  reset_fixtures
  mkdir -p "$FAKE_REPO/server-rs/target/nextest/server"
  echo '<testsuites name="stale" tests="55" failures="0" errors="0"/>' > "$FAKE_REPO/server-rs/target/nextest/server/junit.xml"
  run_blocked FAKE_STORE_DENIED_GROUP=server FAKE_JUNIT_XML=1 "${run[@]}" run
  has "$OUT" "nextest 묶음 server 종료값 96"
  has "$OUT" "FAIL: 단계 server: fail"
  jq -e '(.phases[] | select(.phase == "server") | .passed) == 0 and (.exitCode == 1)' \
    "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "denied store mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

  if [ "$(id -u)" -ne 0 ]; then
    CASE="unreadable junit fails cleanly without crashing slowestTests"
    reset_fixtures
    run_blocked FAKE_UNREADABLE_JUNIT_GROUP=server FAKE_JUNIT_CASES=1 "${run[@]}" run
    has "$OUT" "FAIL: nextest 묶음 server 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다"
    jq -e '(.phases[] | select(.phase == "server") | .passed) == 0 and (.phases[] | select(.phase == "other") | .passed) == 6 and (.exitCode == 1)' \
      "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
      || fail "unreadable junit mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

    CASE="unwritable report destination warns while preserving counts and exit 0"
    reset_fixtures
    mkdir -p "$TMP_DIR/target/nextest/default"
    chmod a-w "$TMP_DIR/target/nextest/default"
    run_ok FAKE_JUNIT_CASES=1 "${run[@]}" run
    chmod u+w "$TMP_DIR/target/nextest/default"
    has "$OUT" "경고: JUnit 결과를 복사하지 못했습니다 (server)"
    has "$OUT" "total          ok"
    has "$OUT" "srv_14.2"
  fi

  CASE="concurrent runs with separate targets keep isolated junit and summary"
  reset_fixtures
  conc_a="$TMP_DIR/elsewhere/conc-a"
  conc_b="$TMP_DIR/elsewhere/conc-b"
  fx_a="$TMP_DIR/elsewhere/fx-a"
  fx_b="$TMP_DIR/elsewhere/fx-b"
  fake_a="$TMP_DIR/elsewhere/fake-a"
  fake_b="$TMP_DIR/elsewhere/fake-b"
  mkdir -p "$conc_a" "$conc_b" "$fx_a/server" "$fx_a/other" "$fx_a/nested" "$fx_b/server" "$fx_b/other" "$fx_b/nested"
  cp -R "$FAKE_DIR" "$fake_a"
  cp -R "$FAKE_DIR" "$fake_b"
  : > "$fake_a/calls"
  : > "$fake_a/ran"
  : > "$fake_b/calls"
  : > "$fake_b/ran"
  for group in server other nested; do
    mkdir -p "$FAKE_REPO/server-rs/target/nextest/$group"
    printf '<testsuites name="stale" tests="999" failures="0" errors="0"/>\n' > "$FAKE_REPO/server-rs/target/nextest/$group/junit.xml"
    printf '<testsuites name="a" tests="10" failures="0" errors="0"><testsuite name="a" tests="10" failures="0" errors="0"><testcase classname="a" name="run_a_%s" time="3.1"/></testsuite></testsuites>\n' "$group" > "$fx_a/$group/junit.xml"
    printf '<testsuites name="b" tests="20" failures="2" errors="0"><testsuite name="b" tests="20" failures="2" errors="0"><testcase classname="b" name="run_b_%s" time="5.2"/></testsuite></testsuites>\n' "$group" > "$fx_b/$group/junit.xml"
  done
  (
    rc_a=0
    "${RUNNER_ENV[@]}" FAKE_DIR="$fake_a" CARGO_TARGET_DIR="$conc_a" FAKE_JUNIT_DIR="$fx_a" \
      FAKE_SLOW="run-server" "${run[@]}" run > "$TMP_DIR/elsewhere/a.out" 2>&1 || rc_a=$?
    echo "$rc_a" > "$TMP_DIR/elsewhere/a.rc"
  ) &
  pid_a=$!
  (
    rc_b=0
    "${RUNNER_ENV[@]}" FAKE_DIR="$fake_b" CARGO_TARGET_DIR="$conc_b" FAKE_JUNIT_DIR="$fx_b" \
      FAKE_FAIL_GROUP=other FAKE_SLOW="run-other" "${run[@]}" run > "$TMP_DIR/elsewhere/b.out" 2>&1 || rc_b=$?
    echo "$rc_b" > "$TMP_DIR/elsewhere/b.rc"
  ) &
  pid_b=$!
  wait "$pid_a" "$pid_b"
  [ "$(cat "$TMP_DIR/elsewhere/a.rc")" = 0 ] || fail "concurrent run A failed: $(cat "$TMP_DIR/elsewhere/a.out")"
  [ "$(cat "$TMP_DIR/elsewhere/b.rc")" = 1 ] || fail "concurrent run B unexpected rc: $(cat "$TMP_DIR/elsewhere/b.rc")"
  jq -e '(.exitCode == 0) and ((.phases[] | select(.phase == "total")) | (.passed == 30 and .failed == 0)) and (.slowestTests | all(.name | startswith("run_a_")))' \
    "$conc_a/nextest/default/timings.json" > /dev/null \
    || fail "concurrent run A summary mismatch: $(cat "$conc_a/nextest/default/timings.json")"
  jq -e '(.exitCode == 1) and ((.phases[] | select(.phase == "total")) | (.passed == 54 and .failed == 6)) and (.slowestTests | all(.name | startswith("run_b_")))' \
    "$conc_b/nextest/default/timings.json" > /dev/null \
    || fail "concurrent run B summary mismatch: $(cat "$conc_b/nextest/default/timings.json")"
  store_a="$(sed -n 's/^storedir server //p' "$fake_a/calls")"
  store_b="$(sed -n 's/^storedir server //p' "$fake_b/calls")"
  [ -n "$store_a" ] && [ -n "$store_b" ] && [ "$store_a" != "$store_b" ] \
    || fail "concurrent runs shared store dir: '$store_a' vs '$store_b'"
  has "$FAKE_REPO/server-rs/target/nextest/server/junit.xml" 'name="stale"'

  CASE="nextest config missing or conflicting fails before builds"
  reset_fixtures
  rm "$FAKE_REPO/server-rs/.config/nextest.toml"
  run_blocked "${run[@]}" run
  has "$OUT" "nextest 설정 파일이 없거나 읽을 수 없습니다"
  lacks "$CALLS" "nextest run"
  reset_fixtures
  printf '\n[store]\ndir = "custom"\n' >> "$FAKE_REPO/server-rs/.config/nextest.toml"
  run_blocked "${run[@]}" run
  has "$OUT" "실행별 nextest 설정 파일을 만들지 못했습니다"
  lacks "$CALLS" "nextest run"
  reset_fixtures
  sed -i.bak 's|path = "junit.xml"|path = "/abs/junit.xml"|' "$FAKE_REPO/server-rs/.config/nextest.toml"
  rm -f "$FAKE_REPO/server-rs/.config/nextest.toml.bak"
  run_blocked "${run[@]}" run
  has "$OUT" "실행별 nextest 설정 파일을 만들지 못했습니다"
  lacks "$CALLS" "nextest run"

  CASE="TMPDIR with spaces produces valid nextest config and aggregates counts"
  reset_fixtures
  space_tmp="$TMP_DIR/elsewhere/tmp with space"
  mkdir -p "$space_tmp"
  run_ok TMPDIR="$space_tmp" FAKE_JUNIT_XML=1 "${run[@]}" run
  jq -e '(.phases[] | select(.phase == "total")) | (.passed == 16 and .failed == 1 and .ignored == 1)' \
    "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "space TMPDIR counts mismatch: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

  CASE="empty, truncated, and invalid-root junit block success and never leak bogus counts"
  reset_fixtures
  bad_fx="$TMP_DIR/elsewhere/bad-junit"
  mkdir -p "$bad_fx/empty/server" "$bad_fx/trunc/server" "$bad_fx/badroot/server"
  : > "$bad_fx/empty/server/junit.xml"
  printf '<testsuites tests="874" failures="0">' > "$bad_fx/trunc/server/junit.xml"
  printf '<notjunit tests="874" failures="0"><testcase classname="x" name="bad_slow" time="99.9"/></notjunit>\n' > "$bad_fx/badroot/server/junit.xml"
  for kind in empty trunc badroot; do
    run_blocked FAKE_JUNIT_DIR="$bad_fx/$kind" "${run[@]}" run
    has "$OUT" "FAIL: nextest 묶음 server 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다"
    [ ! -e "$TMP_DIR/target/nextest/default/junit-server.xml" ] || fail "$kind junit must not be copied"
    jq -e '(.exitCode == 1) and ((.phases[] | select(.phase == "server")) | (.passed == 0 and .failed == 0 and .ignored == 0)) and (.slowestTests == [])' \
      "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
      || fail "$kind junit leaked bogus counts: $(cat "$TMP_DIR/target/nextest/default/timings.json")"
  done
  run_blocked FAKE_JUNIT_DIR="$bad_fx/trunc" FAKE_FAIL_GROUP=server "${run[@]}" run
  has "$OUT" "nextest 묶음 server 종료값 100"
  has "$OUT" "경고: nextest 묶음 server 의 JUnit 결과가 없거나 읽을 수 없거나 유효하지 않습니다"
  jq -e '(.exitCode == 1) and ((.phases[] | select(.phase == "server")) | (.passed == 0 and .failed == 0 and .ignored == 0))' \
    "$TMP_DIR/target/nextest/default/timings.json" > /dev/null \
    || fail "failed truncated junit leaked bogus counts: $(cat "$TMP_DIR/target/nextest/default/timings.json")"

  CASE="timings.tsv or timings.json as directory warns and omits success path line"
  reset_fixtures
  mkdir -p "$TMP_DIR/target/nextest/default/timings.tsv"
  run_ok FAKE_JUNIT_XML=1 "${run[@]}" run
  has "$OUT" "경고: 시간 요약 TSV를 쓰지 못했습니다:"
  lacks "$OUT" "==> 시간 요약 파일:"
  has "$OUT" "total          ok"
  reset_fixtures
  mkdir -p "$TMP_DIR/target/nextest/default/timings.json"
  run_ok FAKE_JUNIT_XML=1 "${run[@]}" run
  has "$OUT" "경고: 시간 요약 JSON을 쓰지 못했습니다:"
  lacks "$OUT" "==> 시간 요약 파일:"
  has "$OUT" "total          ok"
  [ -f "$TMP_DIR/target/nextest/default/timings.tsv" ] || fail "TSV must exist when only JSON fails"

  CASE="Python 3.9 fallback rejects dotted store.dir and trailing-comment junit.path"
  reset_fixtures
  {
    printf 'store.dir = "custom" # dotted\n'
    cat "$FAKE_REPO/server-rs/.config/nextest.toml"
  } > "$FAKE_REPO/server-rs/.config/nextest.toml.next"
  mv "$FAKE_REPO/server-rs/.config/nextest.toml.next" "$FAKE_REPO/server-rs/.config/nextest.toml"
  run_blocked PATH="$FAKE_BIN:/usr/bin:/bin" "${run[@]}" run
  has "$OUT" "실행별 nextest 설정 파일을 만들지 못했습니다"
  lacks "$CALLS" "nextest run"
  reset_fixtures
  sed -i.bak 's|^\[profile\.default\.junit\]$|  [profile.default.junit] # comment|; s|^path = "junit\.xml"$|  path = "/abs/junit.xml" # comment|' "$FAKE_REPO/server-rs/.config/nextest.toml"
  rm -f "$FAKE_REPO/server-rs/.config/nextest.toml.bak"
  run_blocked PATH="$FAKE_BIN:/usr/bin:/bin" "${run[@]}" run
  has "$OUT" "실행별 nextest 설정 파일을 만들지 못했습니다"
  lacks "$CALLS" "nextest run"

  echo "ok: $SHELL_BIN"
done

echo "PASS: tools/test-server-tests.sh"
