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
parent=$(dirname "$out")
mkdir -p "$parent" || die "cannot create $parent"

# Every step is checked on its own (no pipelines: POSIX sh reports only the
# last command of a pipeline). Outputs are built in a private directory next
# to <out> and published by one rename only after all of them succeeded.
stage=$(mktemp -d) || die "mktemp failed"
publish=$(mktemp -d "$parent/.release-dry-run.XXXXXX") || die "mktemp in $parent failed"
chmod 0755 "$publish" || die "chmod failed"
trap 'rm -rf "$stage" "$publish"' EXIT
trap 'exit 129' HUP
trap 'exit 130' INT
trap 'exit 143' TERM

cp "$bin" "$stage/af" || die "copy of the binary failed"
cp "$root/LICENSE" "$stage/LICENSE" || die "copy of LICENSE failed"
cmp -s "$bin" "$stage/af" || die "staged binary differs from $bin"
chmod 0755 "$stage/af" || die "chmod failed"
chmod 0644 "$stage/LICENSE" || die "chmod failed"

tarball="af-$version-$TARGET.tar.gz"
tar --sort=name --owner=0 --group=0 --numeric-owner --format=ustar \
    --mtime="@${SOURCE_DATE_EPOCH:-0}" -cf "$stage/af.tar" -C "$stage" LICENSE af ||
    die "tar failed"
gzip -n -9 -c "$stage/af.tar" >"$publish/$tarball" || die "gzip failed"
gzip -t "$publish/$tarball" || die "gzip produced an invalid archive"
cp "$root/installer/install.sh" "$publish/install.sh" || die "copy of install.sh failed"
cmp -s "$root/installer/install.sh" "$publish/install.sh" || die "copied install.sh differs"
chmod 0755 "$publish/install.sh" || die "chmod failed"
(cd "$publish" && sha256sum "$tarball" install.sh >SHA256SUMS) || die "sha256sum failed"
(cd "$publish" && sha256sum -c --quiet SHA256SUMS) || die "SHA256SUMS does not verify"

if [ -d "$out" ]; then
    rmdir "$out" || die "cannot replace the empty directory $out"
fi
mv "$publish" "$out" || die "publishing to $out failed"

echo "release dry run: $out/$tarball, $out/install.sh, $out/SHA256SUMS"
