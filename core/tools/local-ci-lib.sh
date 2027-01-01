#!/bin/sh
# Result bookkeeping of tools/local-ci.sh, kept apart so tests can source it
# and drive run_job with fake job functions. Needs $out (a directory holding
# results.tsv) set by the caller; sourcing defines functions only.

record() { # job status detail
    printf '%s\t%s\t%s\n' "$1" "$2" "$3" >> "$out/results.tsv"
    printf '[local-ci] %-18s %-8s %s\n' "$1" "$2" "$3"
}

run_job() { # job function
    job=$1
    log="$out/$job.log"
    start=$(date +%s)
    reason=""
    "$2" > "$log" 2>&1
    rc=$?
    secs=$(( $(date +%s) - start ))
    if [ "$rc" -eq 0 ]; then
        record "$job" pass "${secs}s"
    elif [ "$rc" -eq 77 ]; then
        record "$job" "not run" "$(tail -n 1 "$log")"
    elif [ "$rc" -eq 78 ]; then
        record "$job" "partial" "${secs}s — passed, but not run: $(tail -n 1 "$log")"
    else
        record "$job" fail "${secs}s — see $log"
    fi
}

skip() { echo "$1"; exit 77; }
# Every step that ran passed, but one could not run here (the last line says
# which): shown as "partial", never as a plain pass.
partial() { echo "$1"; exit 78; }
