#!/bin/sh
# agentFlow kit installer (packaging r1 §3.2).
#
#   curl -fsSL <release>/install.sh | sh -s -- <version>
#
# Downloads af-<version>-<target>.tar.gz and SHA256SUMS from the release
# (target: x86_64- or aarch64-unknown-linux-musl, from uname),
# verifies the tarball digest before anything from it is extracted or run,
# then places <prefix>/share/agent-flow/versions/<version>/af (0755) and the
# launcher symlink <prefix>/bin/agent-flow-kit. The only program it runs from
# the release is `af --version`. There is no "latest": the version is required.
set -eu

DEFAULT_BASE="https://github.com/chonamdoo/agentflow-core/releases/download"

usage() {
    echo "usage: install.sh [--prefix DIR] [--base-url URL] VERSION" >&2
}

die() {
    code=$1
    shift
    echo "install.sh: $*" >&2
    exit "$code"
}

prefix=""
base_url=""
version=""
while [ $# -gt 0 ]; do
    case "$1" in
        --prefix)
            [ $# -ge 2 ] || { usage; exit 2; }
            prefix=$2
            shift 2
            ;;
        --prefix=*)
            prefix=${1#--prefix=}
            shift
            ;;
        --base-url)
            [ $# -ge 2 ] || { usage; exit 2; }
            base_url=$2
            shift 2
            ;;
        --base-url=*)
            base_url=${1#--base-url=}
            shift
            ;;
        -h | --help)
            usage
            exit 0
            ;;
        --)
            shift
            ;;
        -*)
            usage
            die 2 "unknown option: $1"
            ;;
        *)
            [ -z "$version" ] || { usage; die 2 "unexpected argument: $1"; }
            version=$1
            shift
            ;;
    esac
done

system=$(uname -s)
machine=$(uname -m)
# darwin-arm64 is not offered until the source runs on macOS (design §32.x
# feat/1b-packaging); Windows and other systems are refused the same way.
case "$system/$machine" in
    Linux/x86_64 | Linux/amd64) TARGET="x86_64-unknown-linux-musl" ;;
    Linux/aarch64 | Linux/arm64) TARGET="aarch64-unknown-linux-musl" ;;
    *) die 2 "unsupported platform: $system/$machine" ;;
esac

if [ -z "$version" ]; then
    usage
    die 2 "a release version is required (there is no 'latest')"
fi
case "$version" in
    *[!0-9A-Za-z.+-]* | .* | -*) die 2 "invalid version: $version" ;;
    [0-9]*.[0-9]*.[0-9]*) ;;
    *) die 2 "invalid version: $version (expected an exact release such as 2.0.0-alpha.1)" ;;
esac

if [ -z "$prefix" ]; then
    [ -n "${HOME:-}" ] || die 2 "HOME is not set; pass --prefix"
    prefix="$HOME/.local"
fi
case "$prefix" in
    /*) ;;
    *) die 2 "--prefix must be an absolute path: $prefix" ;;
esac
[ -n "$base_url" ] || base_url="$DEFAULT_BASE/v$version"

command -v curl >/dev/null 2>&1 || die 2 "curl is required"
if command -v sha256sum >/dev/null 2>&1; then
    digest() { sha256sum "$1" | cut -d ' ' -f 1; }
elif command -v shasum >/dev/null 2>&1; then
    digest() { shasum -a 256 "$1" | cut -d ' ' -f 1; }
else
    die 2 "sha256sum or shasum is required"
fi

tarball="af-$version-$TARGET.tar.gz"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

curl -fsSL -o "$work/$tarball" "$base_url/$tarball" || die 1 "download failed: $base_url/$tarball"
curl -fsSL -o "$work/SHA256SUMS" "$base_url/SHA256SUMS" || die 1 "download failed: $base_url/SHA256SUMS"

expected=$(awk -v name="$tarball" '$2 == name { print $1; count++ } END { if (count != 1) exit 1 }' "$work/SHA256SUMS") ||
    die 1 "checksum entry for $tarball missing or duplicated in SHA256SUMS"
actual=$(digest "$work/$tarball")
[ "$expected" = "$actual" ] || die 1 "checksum mismatch for $tarball (expected $expected, got $actual)"

mkdir "$work/x"
tar -xzf "$work/$tarball" -C "$work/x" af || die 1 "tarball does not contain af"
[ -f "$work/x/af" ] && [ ! -h "$work/x/af" ] || die 1 "af in the tarball is not a regular file"

# Verify the extracted binary before anything under the prefix changes.
chmod 0755 "$work/x/af"
reported=$("$work/x/af" --version) ||
    die 1 "release binary failed to report its version (a noexec TMPDIR also causes this)"
[ "$reported" = "af $version" ] || die 1 "release binary reports '$reported', expected 'af $version'"

dest="$prefix/share/agent-flow/versions/$version"
launcher="$prefix/bin/agent-flow-kit"
if [ -h "$launcher" ] && [ -d "$launcher" ]; then
    die 2 "refusing to replace a symlink to a directory at $launcher"
elif [ -e "$launcher" ] && [ ! -h "$launcher" ]; then
    die 2 "refusing to replace a non-symlink at $launcher"
fi
if [ -h "$dest/af" ]; then
    die 2 "refusing to use a symlink at $dest/af"
elif [ -e "$dest/af" ]; then
    # Release versions are immutable: an existing install must be byte-identical.
    cmp -s "$work/x/af" "$dest/af" ||
        die 1 "$dest/af already exists with different bytes; refusing to replace version $version"
else
    mkdir -p "$dest"
    cp "$work/x/af" "$dest/.af.$$"
    chmod 0755 "$dest/.af.$$"
    cmp -s "$work/x/af" "$dest/.af.$$" || { rm -f "$dest/.af.$$"; die 1 "copy to $dest failed"; }
    mv -f "$dest/.af.$$" "$dest/af"
fi

# Switch the launcher only after the versioned binary is in place.
mkdir -p "$prefix/bin"
ln -s "$dest/af" "$prefix/bin/.agent-flow-kit.$$"
mv -f "$prefix/bin/.agent-flow-kit.$$" "$launcher"

echo "installed agent-flow-kit $version: $launcher -> $dest/af"
case ":${PATH:-}:" in
    *":$prefix/bin:"*) ;;
    *) echo "note: $prefix/bin is not on PATH" >&2 ;;
esac
