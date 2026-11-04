#!/bin/sh
# Probe a built binary through its verified installation in a disposable Git
# repository. The caller's checkout, HOME and registrations remain untouched.
# Usage: sh tools/sandbox-probe-fixture.sh <built-af>
set -eu
[ "$#" -eq 1 ] || { echo 'usage: sandbox-probe-fixture.sh <built-af>' >&2; exit 2; }
bin_dir=$(cd "$(dirname "$1")" && pwd -P)
bin="$bin_dir/$(basename "$1")"
[ -x "$bin" ] || { echo 'built af is not executable' >&2; exit 2; }
probe_root=$(mktemp -d "${TMPDIR:-/tmp}/af-sandbox-probe.XXXXXX")
trap 'rm -rf "$probe_root"' 0
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM
mkdir "$probe_root/home" "$probe_root/state" "$probe_root/config" "$probe_root/cache" "$probe_root/tmp"
probe_env() {
    env -i PATH="$PATH" HOME="$probe_root/home" \
        XDG_STATE_HOME="$probe_root/state" XDG_CONFIG_HOME="$probe_root/config" \
        XDG_CACHE_HOME="$probe_root/cache" TMPDIR="$probe_root/tmp" LC_ALL=C \
        GIT_CONFIG_GLOBAL=/dev/null GIT_CONFIG_NOSYSTEM=1 "$@"
}
probe_env git -c core.hooksPath=/dev/null -c init.templateDir= init -q -b main "$probe_root/repo"
probe_env git -C "$probe_root/repo" -c user.name=ci -c user.email=ci@example.invalid \
    -c core.hooksPath=/dev/null -c commit.gpgsign=false commit -q --allow-empty -m init
if ! (cd "$probe_root/repo" && probe_env "$bin" install --root "$probe_root/repo") \
    >"$probe_root/install.log" 2>&1; then
    cat "$probe_root/install.log" >&2
    exit 2
fi
(cd "$probe_root/repo" && probe_env "$bin" sandbox probe)
