#!/bin/sh
# Release dry run (packaging r1 §3.2, §3.4). Not distributed.
#
#   sh tools/release-dry-run.sh --bin <built af> --out <empty dir>
#
# Produces af-<version>-x86_64-unknown-linux-musl.tar.gz (af + LICENSE only),
# install.sh and SHA256SUMS in <out>. Publishes nothing. The version is the
# Cargo workspace version and the binary must report exactly that version.
# Archives are reproducible: SOURCE_DATE_EPOCH (default 0) fixes mtimes.
set -eu

TARGET="x86_64-unknown-linux-musl"

die() {
    echo "release-dry-run: $*" >&2
    exit 1
}

bin=""
out=""
while [ $# -gt 0 ]; do
    case "$1" in
        --bin) [ $# -ge 2 ] || die "--bin needs a value"; bin=$2; shift 2 ;;
        --out) [ $# -ge 2 ] || die "--out needs a value"; out=$2; shift 2 ;;
        *) die "unknown argument: $1" ;;
    esac
done
[ -n "$bin" ] && [ -n "$out" ] || die "usage: release-dry-run.sh --bin PATH --out DIR"
[ -f "$bin" ] && [ -x "$bin" ] || die "not an executable file: $bin"

root=$(cd "$(dirname "$0")/.." && pwd)
version=$(awk '
    /^\[workspace\.package\]/ { section = 1; next }
    /^\[/ { section = 0 }
    section && /^version *= *"/ { sub(/^version *= *"/, ""); sub(/".*$/, ""); print; exit }
' "$root/Cargo.toml")
[ -n "$version" ] || die "workspace version not found in Cargo.toml"

reported=$("$bin" --version) || die "binary failed to report its version"
[ "$reported" = "af $version" ] || die "binary reports '$reported', Cargo.toml says $version"

if [ -e "$out" ]; then
    [ -d "$out" ] && [ -z "$(ls -A "$out")" ] || die "output must be an empty or missing directory: $out"
fi

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT INT TERM HUP
cp "$bin" "$stage/af"
cp "$root/LICENSE" "$stage/LICENSE"
chmod 0755 "$stage/af"
chmod 0644 "$stage/LICENSE"

tarball="af-$version-$TARGET.tar.gz"
mkdir -p "$out"
tar --sort=name --owner=0 --group=0 --numeric-owner --format=ustar \
    --mtime="@${SOURCE_DATE_EPOCH:-0}" -cf - -C "$stage" LICENSE af |
    gzip -n -9 >"$out/$tarball"
cp "$root/installer/install.sh" "$out/install.sh"
chmod 0755 "$out/install.sh"
(cd "$out" && sha256sum "$tarball" install.sh >SHA256SUMS)

echo "release dry run: $out/$tarball, $out/install.sh, $out/SHA256SUMS"
