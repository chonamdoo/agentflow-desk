#!/bin/sh
# Release dry run (packaging r1 §3.2, §3.4; design §32.x feat/1b-packaging).
# Not distributed.
#
#   sh tools/release-dry-run.sh --bin [TARGET=]PATH [--bin ...] [--all-targets] --out <empty dir>
#
# Produces af-<version>-<target>.tar.gz (af + LICENSE only) per given binary,
# install.sh and SHA256SUMS in <out>. A --bin without TARGET= is the
# x86_64-unknown-linux-musl binary. --all-targets requires every release
# target. Publishes nothing. The version is the Cargo workspace version: a
# binary this machine can run must report exactly that version; a
# cross-built one must carry that version string and the header of its
# target (its build job ran --version). Archives are reproducible:
# SOURCE_DATE_EPOCH (default 0) fixes mtimes.
set -eu

DEFAULT_TARGET="x86_64-unknown-linux-musl"
TARGETS="x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-apple-darwin"

die() {
    echo "release-dry-run: $*" >&2
    exit 1
}

# Binaries are kept as "<target> <path>" lines; a path may not hold a newline.
newline='
'
bins=""
out=""
all_targets=0
while [ $# -gt 0 ]; do
    case "$1" in
        --bin)
            [ $# -ge 2 ] || die "--bin needs a value"
            case "$2" in
                *"$newline"*) die "--bin path must not contain a newline" ;;
                *=*) target=${2%%=*}; path=${2#*=} ;;
                *) target=$DEFAULT_TARGET; path=$2 ;;
            esac
            case " $TARGETS " in
                *" $target "*) ;;
                *) die "unknown target: $target (one of: $TARGETS)" ;;
            esac
            case "$newline$bins" in
                *"$newline$target "*) die "--bin given twice for $target" ;;
            esac
            [ -f "$path" ] && [ -x "$path" ] || die "not an executable file: $path"
            bins="$bins$target $path$newline"
            shift 2
            ;;
        --all-targets) all_targets=1; shift ;;
        --out) [ $# -ge 2 ] || die "--out needs a value"; out=$2; shift 2 ;;
        *) die "unknown argument: $1" ;;
    esac
done
[ -n "$bins" ] && [ -n "$out" ] || die "usage: release-dry-run.sh --bin [TARGET=]PATH [--all-targets] --out DIR"
if [ "$all_targets" -eq 1 ]; then
    for target in $TARGETS; do
        case "$newline$bins" in
            *"$newline$target "*) ;;
            *) die "--all-targets: no binary for $target" ;;
        esac
    done
fi

root=$(cd "$(dirname "$0")/.." && pwd)
version=$(awk '
    /^\[workspace\.package\]/ { section = 1; next }
    /^\[/ { section = 0 }
    section && /^version *= *"/ { sub(/^version *= *"/, ""); sub(/".*$/, ""); print; exit }
' "$root/Cargo.toml")
[ -n "$version" ] || die "workspace version not found in Cargo.toml"

# Bytes of a file as one line of space-separated hex pairs (no pipeline).
hex_at() {
    raw=$(od -An -tx1 -j "$2" -N "$3" "$1") || return 1
    # shellcheck disable=SC2086 # word splitting normalizes od's spacing
    set -- $raw
    printf '%s' "$*"
}

# The target's executable header: ELF64 little-endian with its e_machine
# (offset 18), or the Mach-O 64 magic with the arm64 cputype.
header_ok() {
    case "$1" in
        x86_64-unknown-linux-musl) magic="7f 45 4c 46 02 01" machine="3e 00" ;;
        aarch64-unknown-linux-musl) magic="7f 45 4c 46 02 01" machine="b7 00" ;;
        aarch64-apple-darwin) magic="cf fa ed fe 0c 00 00 01" machine="" ;;
        *) return 1 ;;
    esac
    case "$magic" in
        7f*) n=6 ;;
        *) n=8 ;;
    esac
    [ "$(hex_at "$2" 0 "$n")" = "$magic" ] || return 1
    [ -z "$machine" ] || [ "$(hex_at "$2" 18 2)" = "$machine" ]
}

runnable_here() {
    case "$(uname -s)/$(uname -m)/$1" in
        Linux/x86_64/x86_64-unknown-linux-musl) return 0 ;;
        Linux/aarch64/aarch64-unknown-linux-musl) return 0 ;;
        Darwin/arm64/aarch64-apple-darwin) return 0 ;;
    esac
    return 1
}

while IFS=' ' read -r target bin; do
    [ -n "$target" ] || continue
    if runnable_here "$target"; then
        reported=$("$bin" --version) || die "binary failed to report its version: $bin"
        [ "$reported" = "af $version" ] || die "binary reports '$reported', Cargo.toml says $version"
        header_ok "$target" "$bin" || die "$bin is not a $target executable"
    else
        header_ok "$target" "$bin" || die "$bin is not a $target executable"
        LC_ALL=C grep -a -q -F "$version" "$bin" ||
            die "$bin ($target, not runnable here) does not carry version $version"
    fi
done <<EOF
$bins
EOF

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

tarballs=""
while IFS=' ' read -r target bin; do
    [ -n "$target" ] || continue
    mkdir "$stage/$target" || die "mkdir failed"
    cp "$bin" "$stage/$target/af" || die "copy of the binary failed"
    cp "$root/LICENSE" "$stage/$target/LICENSE" || die "copy of LICENSE failed"
    cmp -s "$bin" "$stage/$target/af" || die "staged binary differs from $bin"
    chmod 0755 "$stage/$target/af" || die "chmod failed"
    chmod 0644 "$stage/$target/LICENSE" || die "chmod failed"

    tarball="af-$version-$target.tar.gz"
    tar --sort=name --owner=0 --group=0 --numeric-owner --format=ustar \
        --mtime="@${SOURCE_DATE_EPOCH:-0}" -cf "$stage/$target.tar" -C "$stage/$target" LICENSE af ||
        die "tar failed"
    gzip -n -9 -c "$stage/$target.tar" >"$publish/$tarball" || die "gzip failed"
    gzip -t "$publish/$tarball" || die "gzip produced an invalid archive"
    tarballs="$tarballs $tarball"
done <<EOF
$bins
EOF
cp "$root/installer/install.sh" "$publish/install.sh" || die "copy of install.sh failed"
cmp -s "$root/installer/install.sh" "$publish/install.sh" || die "copied install.sh differs"
chmod 0755 "$publish/install.sh" || die "chmod failed"
# shellcheck disable=SC2086 # tarball names hold no spaces
(cd "$publish" && sha256sum $tarballs install.sh >SHA256SUMS) || die "sha256sum failed"
(cd "$publish" && sha256sum -c --quiet SHA256SUMS) || die "SHA256SUMS does not verify"

if [ -d "$out" ]; then
    rmdir "$out" || die "cannot replace the empty directory $out"
fi
mv "$publish" "$out" || die "publishing to $out failed"

for tarball in $tarballs; do
    echo "release dry run: $out/$tarball"
done
echo "release dry run: $out/install.sh, $out/SHA256SUMS"
