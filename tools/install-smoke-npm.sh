#!/bin/sh
# install-smoke-npm (design §32.x feat/1b-packaging; packaging r1 §6.5). Not
# distributed. The CI job and tests/test_release.py run this same script.
#
#   sh tools/install-smoke-npm.sh <npm dry-run dir> <empty work dir>
#
# Installs the wrapper and this machine's platform package from the local
# tarballs of tools/npm-pack-dry-run.py into a temporary prefix — offline,
# with lifecycle scripts disabled and a registry that cannot answer — then
# runs the npm launcher: --version, `install` into a fresh git repository
# (kit_origin.kind must be npm and binary.sha256 the manifest digest) and
# `status` there. Publishes and downloads nothing.
set -eu

die() {
    echo "install-smoke-npm: $*" >&2
    exit 1
}

[ $# -eq 2 ] || { echo "usage: install-smoke-npm.sh NPM_DIR WORK_DIR" >&2; exit 2; }
npm_dir=$(cd "$1" && pwd) || die "no such directory: $1"
work=$2
if [ -e "$work" ]; then
    [ -d "$work" ] && [ -z "$(ls -A "$work")" ] || die "work dir must be empty or missing: $work"
fi
mkdir -p "$work"
work=$(cd "$work" && pwd)
root=$(cd "$(dirname "$0")/.." && pwd)

command -v node >/dev/null 2>&1 || die "node is required"
command -v npm >/dev/null 2>&1 || die "npm is required"

version=$(awk '
    /^\[workspace\.package\]/ { section = 1; next }
    /^\[/ { section = 0 }
    section && /^version *= *"/ { sub(/^version *= *"/, ""); sub(/".*$/, ""); print; exit }
' "$root/Cargo.toml")
[ -n "$version" ] || die "workspace version not found in Cargo.toml"

case "$(uname -s)/$(uname -m)" in
    Linux/x86_64 | Linux/amd64) key=linux-x64 ;;
    Linux/aarch64 | Linux/arm64) key=linux-arm64 ;;
    Darwin/arm64) key=darwin-arm64 ;;
    *) die "no platform package for $(uname -s)/$(uname -m)" ;;
esac
wrapper="$npm_dir/agent-flow-kit-$version.tgz"
platform="$npm_dir/agent-flow-kit-$key-$version.tgz"
[ -f "$wrapper" ] || die "missing $wrapper"
[ -f "$platform" ] || die "missing $platform"
(cd "$npm_dir" && sha256sum -c --quiet SHA256SUMS) || die "SHA256SUMS does not verify"

prefix="$work/prefix"
home="$work/home"
mkdir -p "$prefix" "$home" "$work/cache"
# An empty user and global npmrc, a private cache and an unreachable
# registry: any attempt to fetch from a registry fails the smoke.
: >"$work/npmrc"
: >"$work/npmrc-global"
HOME="$home" \
npm_config_userconfig="$work/npmrc" \
npm_config_globalconfig="$work/npmrc-global" \
npm_config_update_notifier=false \
    npm install --prefix "$prefix" --ignore-scripts --offline --no-audit --no-fund \
    --registry http://127.0.0.1:9/ --cache "$work/cache" \
    "$platform" "$wrapper" || die "npm install of the local tarballs failed"

bin_dir="$prefix/node_modules/.bin"
launcher="$bin_dir/agent-flow-kit"
[ -x "$launcher" ] || die "npm did not link $launcher"
for name in agent-flow af; do
    [ ! -e "$bin_dir/$name" ] && [ ! -h "$bin_dir/$name" ] || die "npm linked a global '$name' ($bin_dir/$name)"
done
reported=$(HOME="$home" "$launcher" --version) || die "launcher --version failed"
[ "$reported" = "af $version" ] || die "launcher reports '$reported', expected 'af $version'"

expected=$(node -e '
    const m = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
    process.stdout.write(m.platforms[process.argv[2]].sha256);
' "$prefix/node_modules/agent-flow-kit/manifest.json" "$key") || die "manifest has no $key entry"

repo="$work/repo"
git init -q -b main "$repo"
git -C "$repo" -c user.name=smoke -c user.email=smoke@example.invalid commit -q --allow-empty -m init
HOME="$home" "$launcher" install --root "$repo" >"$work/install.out" 2>&1 ||
    { cat "$work/install.out" >&2; die "agent-flow-kit install failed"; }
recorded=$(node -e '
    const k = JSON.parse(require("fs").readFileSync(process.argv[1], "utf8"));
    process.stdout.write(`${k.kit_origin.kind} ${k.binary.sha256}`);
' "$repo/.git/agent-flow/kit/kit.json") || die "kit.json unreadable"
[ "$recorded" = "npm $expected" ] || die "kit.json records '$recorded', expected 'npm $expected'"
(cd "$repo" && HOME="$home" "$launcher" status >/dev/null) || die "status through the npm launcher failed"

echo "install-smoke-npm: ok ($key, af $version, kit_origin npm)"
