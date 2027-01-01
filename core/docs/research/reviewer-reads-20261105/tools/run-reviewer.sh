#!/bin/sh
k=$1
timeout 3600 script -qc "vng --rwdir /home/user/vmrun/out --run /home/user/vm-kernels/root/boot/vmlinuz-$k --user root --memory 3G --cpus 4 --exec /home/user/vmrun/vm-reviewer.sh" /home/user/vmrun/typescript-rv-$k.log > /dev/null 2>&1
echo "kernel $k vng_rc=$? $(grep -E 'pytest rc|passed|failed' /home/user/vmrun/out/$k/reviewer.log 2>/dev/null | tr '\n' ' ')"
