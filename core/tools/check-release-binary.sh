#!/bin/sh
# Judge a built af binary for the CI `build-linux-x64` job (packaging r1
# §6.5): statically linked and stripped, according to file(1). Not
# distributed. tests/test_dev_config.py runs this same script.
#
#   sh tools/check-release-binary.sh <path>
set -eu

[ $# -eq 1 ] || { echo "usage: check-release-binary.sh PATH" >&2; exit 2; }
bin=$1
[ -f "$bin" ] || { echo "check-release-binary: not a file: $bin" >&2; exit 2; }

desc=$(file -b "$bin") || { echo "check-release-binary: file(1) failed" >&2; exit 2; }
echo "file: $desc"
status=0

case "$desc" in
    *"static-pie linked"* | *"statically linked"*) ;;
    *)
        echo "check-release-binary: not statically linked" >&2
        status=1
        ;;
esac

# file(1) prints ", stripped" or ", not stripped"; a bare substring test
# for "stripped" would accept both.
case "$desc" in
    *", not stripped"*)
        echo "check-release-binary: not stripped" >&2
        status=1
        ;;
    *", stripped"*) ;;
    *)
        echo "check-release-binary: strip status not reported" >&2
        status=1
        ;;
esac

# A build with the af-cli `test-seams` feature reads AF_TEST_MANAGED_TIMEOUT_S (a test-only managed time limit); it must
# never be distributed. grep -a searches the binary as text; it is quiet and exits 0 only on a match (1 = absent).
for seam in AF_TEST_MANAGED_TIMEOUT_S AF_TEST_BUDGET_PAUSE; do
    rc=0
    grep -aq "$seam" "$bin" || rc=$?
    case "$rc" in
        0)
            echo "check-release-binary: contains the test seam $seam (a test-seams build); not releasable" >&2
            status=1
            ;;
        1) ;;
        *)
            echo "check-release-binary: could not scan the binary for the test seam $seam" >&2
            status=1
            ;;
    esac
done

exit "$status"
