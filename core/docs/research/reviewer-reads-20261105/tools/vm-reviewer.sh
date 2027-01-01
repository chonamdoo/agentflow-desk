#!/bin/bash
# G-6: the enumerated reviewer profile on this kernel. Run as root inside a
# virtme-ng guest that shares the host filesystem; the tests run as afnr.
# Results: /home/user/vmrun/out/<kernel>/reviewer.log (+ pytest log).
set -u
K=$(uname -r); O=/home/user/vmrun/out/$K; mkdir -p "$O"
exec > "$O/reviewer.log" 2>&1
B=/opt/af-c2/af-g-FIX-release
echo "== kernel $K"
python3 -c 'import ctypes; l=ctypes.CDLL(None,use_errno=True); print("landlock_abi", l.syscall(444,None,0,1))'
sha256sum "$B"
W=$(mktemp -d /tmp/gvm.XXXX); chown afnr "$W"
runuser -u afnr -- env -i PATH=/usr/bin:/bin HOME=/home/afnr AF_BIN="$B" AF_TEST_TIMEOUT_SCALE=6 \
  PYTEST_ADDOPTS="-o tmp_path_retention_policy=none" sh -c "cd /home/user/g-wt && python3 -m pytest -p no:cacheprovider --basetemp $W/pt -q -rA \
    tests/test_reviewer_reads.py \
    tests/test_sandbox.py::test_landlock_profile_is_allow_list_and_denies_outside_paths 2>&1" > "$O/reviewer-pytest.log" 2>&1

echo "pytest rc=$?"
grep -E "^(PASSED|FAILED|ERROR|SKIPPED)|passed|failed" "$O/reviewer-pytest.log" | tail -20
echo "== done $K"
