#!/bin/bash
K=$(uname -r); O=/home/user/vmrun/out/$K; mkdir -p "$O"; exec > "$O/installprobe.log" 2>&1
B=/opt/af-c2/af-g-FIX
echo "== $K nproc=$(nproc)"
time sha256sum $B
W=$(mktemp -d /tmp/ip.XXXX); chown afnr $W
runuser -u afnr -- sh -c "cd $W && git init -q r && cd r && git -c user.name=t -c user.email=t@e commit -q --allow-empty -m x && echo repo-ok"
start=$(date +%s)
runuser -u afnr -- sh -c "cd $W/r && env -i PATH=/usr/bin:/bin HOME=$W/home LC_ALL=C timeout 1200 strace -f -tt -e trace=%process,connect,flock,fcntl,openat -o $W/install.strace $B install --ci > $W/out 2>&1 < /dev/null"; echo "install rc=$? secs=$(( $(date +%s) - start ))"
tail -5 $W/out
tail -30 $W/install.strace | cut -c1-200
grep -c . $W/install.strace
