#!/bin/sh
set -eu

target=""
while [ "$#" -gt 0 ]; do
    case "$1" in
        --target)
            [ "$#" -ge 2 ] || { echo "error: --target requires a value" >&2; exit 2; }
            target=$2
            shift 2
            ;;
        *)
            echo "error: unknown argument $1" >&2
            exit 2
            ;;
    esac
done

log=$(mktemp "${TMPDIR:-/tmp}/af-reg-guards.XXXXXX")
trap 'rm -f "$log"' EXIT

run_suite() {
    pkg=$1
    suite=$2
    min_passed=$3
    if [ -n "$target" ]; then
        cargo test --locked -p "$pkg" --target "$target" --test "$suite" > "$log" || {
            cat "$log"
            exit 1
        }
    else
        cargo test --locked -p "$pkg" --test "$suite" > "$log" || {
            cat "$log"
            exit 1
        }
    fi
    cat "$log"
    summary=$(grep -E '^test result: ok\. [0-9]+ passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;' "$log" | tail -n 1 || true)
    if [ -z "$summary" ]; then
        echo "error: regression guard suite ${pkg}::${suite} missing clean zero-ignored zero-filtered pass summary" >&2
        exit 1
    fi
    passed=$(printf '%s\n' "$summary" | sed -n 's/^test result: ok\. \([0-9][0-9]*\) passed;.*/\1/p')
    if [ -z "$passed" ] || [ "$passed" -lt "$min_passed" ]; then
        echo "error: regression guard suite ${pkg}::${suite} executed ${passed:-0} tests (expected >= ${min_passed})" >&2
        exit 1
    fi
}

run_suite af-boundary git_observation_hygiene 4
run_suite af-cli leader_regression_guards 5
run_suite af-cli core_invariants_guards 4
run_suite af-cli agy_host 26
