#!/bin/sh
# Local CI: the jobs of .github/workflows/ci.yml, run on this machine with the
# same commands, while remote GitHub work is paused before 2026-12-02
# (user decision 2026-11-04). Nothing here publishes.
#
#   sh tools/local-ci.sh [job ...]
#
# Jobs (default: required jobs this system can run):
#   Linux:  lint-static rust cargo-deny build-linux-x64 build-linux-arm64
#           landlock pytest install-smoke v1-roundtrip install-smoke-npm
#   macOS:  lint-static rust cargo-deny build-darwin-arm64
#   Optional: darwin-check (cross-compilation checks the port's types;
#             runtime/sandbox acceptance runs on the user's Mac last).
#
# The pytest job builds the af-cli test-seams binary (AF_SEAM_BIN) in a scratch
# target directory, alongside compatibility writers from fixed Git commits.
# AF_BIN is copied from the shared default output.
#
# Each job is pass, fail, partial (every step that ran passed, one could not
# run here) or not run — with the reason: a tool this machine lacks is never
# counted as a pass. The report goes to stdout and to
# target/local-ci/<short sha>/report.md; the exit code is 1 when any job failed.
# Environment: LOCAL_CI_PYTHONS="3.11 3.12 3.13" (pytest matrix, default: the
# versions uv can find), CARGO_DENY (path to cargo-deny, default: PATH).

set -u
# Keep compilation within a small cloud machine's memory budget; an explicit
# caller setting takes precedence. This changes parallelism, not the checks.
CARGO_BUILD_JOBS=${CARGO_BUILD_JOBS:-2}
export CARGO_BUILD_JOBS
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root" || exit 2
os=$(uname -s)
sha=$(git rev-parse --short=12 HEAD 2>/dev/null || echo unknown)
dirty=$(git status --porcelain --untracked-files=no 2>/dev/null | head -1)
out="$root/target/local-ci/$sha"
mkdir -p "$out" || exit 1
work=$(mktemp -d "${TMPDIR:-/tmp}/af-local-ci.XXXXXX") || exit 1
trap 'rm -rf "$work"' EXIT
report="$out/report.md"
: > "$out/results.tsv"

linux_x64=x86_64-unknown-linux-musl
linux_arm64=aarch64-unknown-linux-musl
darwin=aarch64-apple-darwin

# record/run_job/skip/partial live in local-ci-lib.sh (tests source it on their own).
. "$root/tools/local-ci-lib.sh"

af_x64() { echo "$root/target/$linux_x64/release/af"; }

job_lint_static() (
    command -v python3 > /dev/null 2>&1 || skip "python3 not installed"
    base=${LINT_BASE:-origin/main}
    diff_ran=0
    diff_missing=""
    if git -C "$root" rev-parse --verify "$base" > /dev/null 2>&1; then
        mb=$(git -C "$root" merge-base "$base" HEAD 2> /dev/null) || {
            echo "error: failed to compute merge-base between $base and HEAD" >&2
            exit 1
        }
        if ! git -C "$root" cat-file -e "$mb:./tools" 2> /dev/null; then
            mb=$(git -C "$root" log -1 --format=%H --grep='^git-subtree-dir: core$' "$mb..HEAD")
            [ -n "$mb" ] || { echo "error: no earlier core tree to compare with" >&2; exit 1; }
        fi
        sh "$root/tools/lint-diff.sh" --repo "$root" "${mb}..HEAD" || exit 1
        diff_ran=1
    else
        diff_missing="base ref $base not found"
    fi
    if ! command -v uv > /dev/null 2>&1; then
        if [ "$diff_ran" -eq 1 ]; then
            partial "uv not installed"
        fi
        skip "${diff_missing:-uv not installed}"
    fi
    uv run --project "$root/tests" --locked pytest -q -p no:cacheprovider \
        --basetemp "$work/pytest-lint" "$root/tests/test_lint_gates.py" || exit 1
    [ -z "$diff_missing" ] || partial "$diff_missing"
)

job_rust() (
    set -e
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --locked -- -D warnings
    # The default-off test-seams feature code is never built by the workspace commands above: lint and test it too.
    cargo clippy -p af-cli --all-targets --locked --features test-seams -- -D warnings
    cargo test --workspace --locked
    sh "$root/tools/check-regression-guards.sh"
    cargo test -p af-cli --locked --features test-seams
)

# ci.yml runs it inside the rust job; here it is its own job so that a missing
# cargo-deny shows as "not run", never as part of a pass.
job_cargo_deny() (
    deny=${CARGO_DENY:-$(command -v cargo-deny || true)}
    [ -n "$deny" ] || skip "cargo-deny not installed (cargo install cargo-deny --locked --version 0.20.2)"
    "$deny" --version
    "$deny" check
)

job_build_linux_x64() (
    set -e
    cargo build --release --locked --target "$linux_x64"
    bin=$(af_x64)
    sh tools/check-release-binary.sh "$bin"
    echo "size_bytes=$(stat -c %s "$bin")"
    "$bin" --version
)

job_build_linux_arm64() (
    rustup target list --installed 2>/dev/null | grep -qx "$linux_arm64" \
        || skip "rust target $linux_arm64 not installed (rustup target add $linux_arm64)"
    set -e
    # As ci.yml's job env: Rust's bundled rust-lld links the self-contained target.
    CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER=rust-lld cargo build --release --locked --target "$linux_arm64"
    bin="$root/target/$linux_arm64/release/af"
    sh tools/check-release-binary.sh "$bin"
    file -b "$bin" | grep -F "ARM aarch64"
    if command -v qemu-aarch64-static > /dev/null 2>&1; then
        version=$(awk -F '"' '/^\[workspace\.package\]/{s=1;next} /^\[/{s=0} s&&/^version/{print $2;exit}' Cargo.toml)
        test "$(qemu-aarch64-static "$bin" --version)" = "af $version"
    else
        partial "--version under qemu (qemu-aarch64-static not installed)"
    fi
)

# Linux stand-in for the macOS runner's compile: the workspace type-checks for
# macOS (no SDK, so no link and no run — build-darwin-arm64 on a Mac does that).
job_darwin_check() (
    rustup target list --installed 2>/dev/null | grep -qx "$darwin" \
        || skip "rust target $darwin not installed (rustup target add $darwin)"
    set -e
    cargo clippy --workspace --all-targets --locked --target "$darwin" -- -D warnings
)

job_build_darwin_arm64() (
    set -e
    cargo build --release --locked --target "$darwin"
    cargo test --workspace --locked --target "$darwin"
    sh "$root/tools/check-regression-guards.sh" --target "$darwin"
    cargo test -p af-cli --locked --target "$darwin" --features test-seams
    bin="$root/target/$darwin/release/af"
    probe=$(sh tools/sandbox-probe-fixture.sh "$bin")
    echo "$probe"
    echo "$probe" | grep -F '"backend": "seatbelt"'
    file -b "$bin" | grep -F "arm64"
    "$bin" --version
)

job_landlock() (
    python3 -I tools/landlock-abi-probe.py 2
)

pythons() {
    if [ -n "${LOCAL_CI_PYTHONS:-}" ]; then echo "$LOCAL_CI_PYTHONS"; return; fi
    for v in 3.11 3.12 3.13; do
        uv python find "$v" > /dev/null 2>&1 && printf '%s ' "$v"
    done
}

build_compat_writer() (
    revision=$1
    output=$2
    shift 2
    source="$work/source-$revision"
    archive="$work/source-$revision.tar"
    fixture_target="$work/compat-target-$revision"
    archive_root="$root"
    [ -e "$root/.git" ] || archive_root="$root/.."
    if ! { mkdir "$source" &&
        (cd "$archive_root" && GIT_NO_LAZY_FETCH=1 git --no-replace-objects archive --format=tar --output="$archive" "$revision") &&
        tar -xmf "$archive" -C "$source" &&
        cd "$source"; }; then
        echo "compat writer $revision: source preparation failed" >&2
        exit 1
    fi
    if [ "$#" -gt 0 ]; then
        AF_BUILD_COMMIT="$revision" CARGO_TARGET_DIR="$fixture_target" \
            CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 \
            cargo build --offline --locked --target "$linux_x64" "$@" || {
            echo "compat writer $revision: cargo build failed" >&2
            exit 1
        }
    else
        AF_BUILD_COMMIT="$revision" CARGO_TARGET_DIR="$fixture_target" \
            CARGO_INCREMENTAL=0 CARGO_PROFILE_DEV_DEBUG=0 \
            cargo build --offline --locked --target "$linux_x64" -p af-cli --no-default-features || {
            echo "compat writer $revision: cargo build failed" >&2
            exit 1
        }
    fi
    artifact="$fixture_target/$linux_x64/debug/af"
    if ! { [ -x "$artifact" ] && cp "$artifact" "$output" && [ -x "$output" ]; }; then
        echo "compat writer $revision: executable copy failed" >&2
        exit 1
    fi
    echo "compat writer: $revision"
)

job_pytest() (
    command -v uv > /dev/null 2>&1 || skip "uv not installed"
    bin=$(af_x64)
    versions=$(pythons)
    [ -n "$versions" ] || skip "no Python 3.11–3.13 found by uv"
    legacy_registry="$work/af-legacy-registry"
    k11_legacy="$work/af-baseline-1383c435"
    baseline="$work/af-baseline"
    build_compat_writer fd40a7f4b373e096ca5ae9afa9e8e2a95bca0cd9 "$legacy_registry" || exit 1
    build_compat_writer 1383c43534ff222bf50c273a1b904d6844ada828 "$k11_legacy" \
        --features af-cli/test-seams || exit 1
    build_compat_writer 4543c89fe4902c541be3e45b2d6d5f356f7e63f6 "$baseline" || exit 1
    default="$work/af-default"
    seam="$work/af-seams"
    seam_target="$work/target-seams"
    cargo build --release --locked --target "$linux_x64" --target-dir "$root/target" || {
        echo "default rebuild failed" >&2
        exit 1
    }
    if [ ! -x "$bin" ] || grep -qa AF_TEST_MANAGED_TIMEOUT_S "$bin"; then
        echo "the default output is missing or contains the test seam" >&2
        exit 1
    fi
    if ! { cp "$bin" "$default" && [ -x "$default" ]; }; then
        echo "executable copy failed for the default build" >&2
        exit 1
    fi
    cargo build --release --locked --target "$linux_x64" --target-dir "$seam_target" \
        --features af-cli/test-seams || {
        echo "the test-seams feature build failed" >&2
        exit 1
    }
    seam_artifact="$seam_target/$linux_x64/release/af"
    if ! { [ -x "$seam_artifact" ] && cp "$seam_artifact" "$seam" && [ -x "$seam" ]; }; then
        echo "executable copy failed for the test-seams build" >&2
        exit 1
    fi
    failed=0
    for v in $versions; do
        echo "== pytest on Python $v"
        AF_BIN="$default" AF_SEAM_BIN="$seam" AF_LEGACY_REGISTRY_BIN="$legacy_registry" AF_OLD_BIN="$baseline" AF_K11_LEGACY_BIN="$k11_legacy" \
            uv run --python "$v" --project tests --locked pytest -q -p no:cacheprovider \
            --ignore=tests/afdesk/test_profile_fixtures.py --basetemp "$work/pytest-$v" || failed=1
        rm -rf "$work/pytest-$v"
    done
    echo "python versions: $versions"
    exit "$failed"
)

job_install_smoke() (
    bin=$(af_x64)
    [ -x "$bin" ] || skip "no $bin (run build-linux-x64 first)"
    set -e
    t="$work/install-smoke"
    mkdir -p "$t"
    version=$("$bin" --version | cut -d ' ' -f 2)
    sh tools/release-dry-run.sh --bin "$bin" --out "$t/dist"
    (cd "$t/dist" && sha256sum -c SHA256SUMS)
    sh "$t/dist/install.sh" --prefix "$t/prefix" --base-url "file://$t/dist" "$version"
    launcher="$t/prefix/bin/agent-flow-kit"
    test "$("$launcher" --version)" = "af $version"
    cmp "$bin" "$t/prefix/share/agent-flow/versions/$version/af"
    repo="$t/smoke-repo"
    git init -q -b main "$repo"
    git -C "$repo" -c user.name=ci -c user.email=ci@example.invalid commit -q --allow-empty -m init
    "$launcher" install --root "$repo"
    (cd "$repo" && "$launcher" kit assets --list > /dev/null)
    (cd "$repo" && .agent-flow/bin/af status)
    expected=$(sha256sum "$bin" | cut -d ' ' -f 1)
    recorded=$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["binary"]["sha256"])' \
        "$repo/.git/agent-flow/kit/kit.json")
    test "$recorded" = "$expected"
    git -C "$repo" worktree add -q -b smoke-wt "$t/smoke-wt"
    (cd "$t/smoke-wt" && "$launcher" install) | grep -F "worktree install skipped: $repo"
    test ! -e "$t/smoke-wt/.agent-flow"
    installed="$t/prefix/share/agent-flow/versions/$version/af"
    AF_BIN="$installed" uv run --project tests --locked pytest -q -p no:cacheprovider \
        --basetemp "$t/pytest" "tests/test_review.py::test_done_requires_two_independent_reviewer_approvals"
)

job_v1_roundtrip() (
    bin=$(af_x64)
    [ -x "$bin" ] || skip "no $bin (run build-linux-x64 first)"
    sh tools/v1-roundtrip.sh "$bin" "$work/v1-roundtrip"
)

job_install_smoke_npm() (
    command -v node > /dev/null 2>&1 && command -v npm > /dev/null 2>&1 || skip "node/npm not installed"
    bin=$(af_x64)
    [ -x "$bin" ] || skip "no $bin (run build-linux-x64 first)"
    set -e
    node --version
    npm --version
    python3 -I tools/npm-pack-dry-run.py --allow-partial --bin "$linux_x64=$bin" --out "$work/npm"
    sh tools/install-smoke-npm.sh "$work/npm" "$work/npm-smoke"
)

job_profile_fixtures() (
    command -v uv > /dev/null 2>&1 || skip "uv not installed"
    if [ -n "${AF_BIN:-}" ]; then
        bin=$AF_BIN
    elif [ "$os" = "Darwin" ]; then
        bin="$root/target/$darwin/release/af"
    else
        bin=$(af_x64)
    fi
    [ -x "$bin" ] || skip "no $bin (run build-linux-x64 first)"
    command -v node > /dev/null 2>&1 && command -v npm > /dev/null 2>&1 || skip "node/npm not installed"
    node_major=$(node -v 2>/dev/null | sed 's/^v//' | cut -d. -f1)
    case "$node_major" in
        ''|*[!0-9]*) skip "node >= 20 required (found: $(node -v 2>/dev/null || echo unknown))" ;;
    esac
    [ "$node_major" -ge 20 ] || skip "node >= 20 required (found: $(node -v))"
    command -v java > /dev/null 2>&1 || skip "java not installed (run sh tools/dev-setup.sh --android)"
    android_sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
    [ -n "$android_sdk" ] && [ -d "$android_sdk/platforms/android-36" ] \
        || skip "ANDROID_HOME with platforms/android-36 not found (run sh tools/dev-setup.sh --android)"
    if [ -n "${PLAYWRIGHT_BROWSERS_PATH:-}" ] && [ "${PLAYWRIGHT_BROWSERS_PATH}" != "0" ]; then
        pw_cache=$PLAYWRIGHT_BROWSERS_PATH
    elif [ "$os" = "Darwin" ]; then
        pw_cache="$HOME/Library/Caches/ms-playwright"
    else
        pw_cache="${XDG_CACHE_HOME:-$HOME/.cache}/ms-playwright"
    fi
    [ -f "$pw_cache/chromium_headless_shell-1248/INSTALLATION_COMPLETE" ] \
        || skip "Playwright 1.64.1 Chromium (rev 1248) not installed in $pw_cache (run npx --yes playwright@1.64.1 install chromium)"
    set -e
    AF_BIN="$bin" ANDROID_HOME="$android_sdk" uv run --project tests --locked pytest -q -p no:cacheprovider \
        --basetemp "$work/pytest-profile-fixtures" tests/afdesk/test_profile_fixtures.py
)

if [ "$os" = "Darwin" ]; then
    all="lint-static rust cargo-deny build-darwin-arm64"
else
    all="lint-static rust cargo-deny build-linux-x64 build-linux-arm64 landlock pytest install-smoke v1-roundtrip install-smoke-npm profile-fixtures"
fi
jobs=${*:-$all}

for job in $jobs; do
    case "$job" in
        lint-static) run_job "$job" job_lint_static ;;
        rust) run_job rust job_rust ;;
        cargo-deny) run_job "$job" job_cargo_deny ;;
        build-linux-x64) run_job "$job" job_build_linux_x64 ;;
        build-linux-arm64) run_job "$job" job_build_linux_arm64 ;;
        darwin-check) run_job "$job" job_darwin_check ;;
        build-darwin-arm64) run_job "$job" job_build_darwin_arm64 ;;
        landlock) run_job "$job" job_landlock ;;
        pytest) run_job "$job" job_pytest ;;
        install-smoke) run_job "$job" job_install_smoke ;;
        v1-roundtrip) run_job "$job" job_v1_roundtrip ;;
        install-smoke-npm) run_job "$job" job_install_smoke_npm ;;
        profile-fixtures) run_job "$job" job_profile_fixtures ;;
        *) record "$job" fail "unknown job" ;;
    esac
done

{
    echo "# local CI — $sha${dirty:+ (uncommitted changes)}"
    echo
    echo "$(uname -sm) · $(date -u +%Y-%m-%dT%H:%M:%SZ) · local checks; remote work paused before 2026-12-02"
    echo
    echo "| job | result | detail |"
    echo "|---|---|---|"
    awk -F '\t' '{printf "| %s | %s | %s |\n", $1, $2, $3}' "$out/results.tsv"
} > "$report"
echo
cat "$report"
echo
echo "report: $report"
if awk -F '	' '$2 == "fail" {found = 1} END {exit !found}' "$out/results.tsv"; then exit 1; fi
exit 0
