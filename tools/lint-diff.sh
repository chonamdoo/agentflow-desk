#!/bin/sh
set -u

script_dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
repo="."
mode=""
diff_range=""

while [ "$#" -gt 0 ]; do
    case "$1" in
        --staged)
            [ -z "$mode" ] || { echo "error: --staged conflicts with $mode" >&2; exit 2; }
            mode="staged"
            shift
            ;;
        --repo)
            [ "$#" -ge 2 ] || { echo "error: --repo requires a directory" >&2; exit 2; }
            repo=$2
            shift 2
            ;;
        --repo=*)
            repo=${1#--repo=}
            shift
            ;;
        -h|--help)
            echo "usage: lint-diff.sh [--repo <dir>] (--staged | <base>..<head>)"
            exit 0
            ;;
        -*)
            echo "error: unknown option $1" >&2
            exit 2
            ;;
        *)
            [ -z "$mode" ] || { echo "error: unexpected argument $1" >&2; exit 2; }
            mode="diff"
            diff_range=$1
            shift
            ;;
    esac
done

if [ -z "$mode" ]; then
    mode="diff"
    diff_range="origin/main..HEAD"
fi

rc=0
if [ "$mode" = "staged" ]; then
    python3 "$script_dir/lint-no-comments.py" --repo "$repo" --staged || rc=1
    python3 "$script_dir/lint-rust-invariants.py" --repo "$repo" --staged || rc=1
    python3 "$script_dir/lint-python-guards.py" --repo "$repo" --staged || rc=1
else
    python3 "$script_dir/lint-no-comments.py" --repo "$repo" --diff "$diff_range" || rc=1
    python3 "$script_dir/lint-rust-invariants.py" --repo "$repo" --diff "$diff_range" || rc=1
    python3 "$script_dir/lint-python-guards.py" --repo "$repo" --diff "$diff_range" || rc=1
fi

exit "$rc"
