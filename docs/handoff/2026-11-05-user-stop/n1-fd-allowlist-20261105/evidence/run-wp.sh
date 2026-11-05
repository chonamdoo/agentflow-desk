#!/bin/sh
# usage: run-wp.sh <binary>   (run as afnr; same env for every variant)
echo "== $1 sha256=$(sha256sum "$1" | cut -d' ' -f1)"
env -i PATH=/usr/bin:/bin HOME=/home/afnr AF_CONTROLLER_ENV_CANARY=canary-not-secret "$1" --ignored --test-threads=1 2>&1 | grep -E "^test |test result|panicked|FD_PROBE|assertion"
