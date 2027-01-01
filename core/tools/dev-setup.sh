#!/bin/sh
# Development environment for this repository (Linux; handoff 2026-11-04).
# Idempotent. Usable as a Codex cloud / CI-like setup script:
#
#   sh tools/dev-setup.sh            # Rust toolchain + targets, uv + Pythons, cargo-deny
#   sh tools/dev-setup.sh --android  # also JDK 21 + Android SDK (lumi-app verify, #103)
#
# What the product needs at runtime is only the `af` binary; everything here
# is for building it and for the guards (AGENTS.md "환경"). Versions follow
# rust-toolchain.toml and .github/workflows/ci.yml. Nothing here publishes.
set -eu

UV_VERSION=0.11.32
CARGO_DENY_VERSION=0.20.2
PYTHONS="3.11 3.12 3.13"
ANDROID_HOME_DEFAULT=/opt/android-sdk
ANDROID_CMDLINE_TOOLS=https://dl.google.com/android/repository/commandlinetools-linux-11076708_latest.zip
NODE_MIN_MAJOR=20
PLAYWRIGHT_VERSION=1.64.1

android=0
for arg in "$@"; do
    case "$arg" in
        --android|--fixtures) android=1 ;;
        *) echo "usage: sh tools/dev-setup.sh [--android] [--fixtures]" >&2; exit 2 ;;
    esac
done

root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
say() { printf '[dev-setup] %s\n' "$*"; }
have() { command -v "$1" > /dev/null 2>&1; }
sudo_() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo "$@"; fi; }
node_major() {
    have node || return 1
    node -v 2>/dev/null | sed 's/^v//' | cut -d. -f1
}
node_ok() {
    major=$(node_major || true)
    case "$major" in
        ''|*[!0-9]*) return 1 ;;
    esac
    [ "$major" -ge "$NODE_MIN_MAJOR" ]
}

# 1. Rust: rust-toolchain.toml pins the channel (1.97.0) and the musl target.
if ! have rustup; then
    say "installing rustup"
    curl -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none --profile minimal
fi
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
say "rust toolchain from rust-toolchain.toml"
rustup toolchain install
# arm64 cross build (links with rust-lld) and the macOS type-check (rust-std only).
rustup target add x86_64-unknown-linux-musl aarch64-unknown-linux-musl aarch64-apple-darwin

if ! cargo deny --version 2> /dev/null | grep -q "$CARGO_DENY_VERSION"; then
    say "cargo-deny $CARGO_DENY_VERSION"
    cargo install cargo-deny --locked --version "$CARGO_DENY_VERSION"
fi

# 2. Python guards: uv + Python 3.11–3.13 (the CI matrix).
if ! uv --version 2> /dev/null | grep -q "$UV_VERSION"; then
    say "uv $UV_VERSION"
    curl -LsSf "https://astral.sh/uv/$UV_VERSION/install.sh" | sh
    [ -f "$HOME/.local/bin/env" ] && . "$HOME/.local/bin/env"
fi
for v in $PYTHONS; do
    uv python find "$v" > /dev/null 2>&1 || uv python install "$v"
done
uv sync --project tests --locked

# 3. System tools the guards use: git >= 2.43, unshare, file, node/npm (install-smoke-npm).
if have apt-get; then
    missing=""
    for tool in git file unshare; do have "$tool" || missing="$missing $tool"; done
    if [ -n "$missing" ]; then
        say "apt packages for:$missing"
        sudo_ apt-get update -q
        sudo_ apt-get install -y -q git file util-linux
    fi
    if ! node_ok || ! have npm; then
        say "installing Node.js >= $NODE_MIN_MAJOR (nodesource 20.x)"
        sudo_ apt-get update -q
        sudo_ apt-get install -y -q ca-certificates curl gnupg
        tmp_node=$(mktemp)
        curl -fsSL https://deb.nodesource.com/setup_20.x -o "$tmp_node"
        sudo_ bash "$tmp_node"
        rm -f "$tmp_node"
        sudo_ apt-get install -y -q nodejs
    fi
fi
if ! node_ok || ! have npm; then
    say "WARNING: Node.js >= $NODE_MIN_MAJOR and npm are required for profile fixtures (current: $(node -v 2>/dev/null || echo missing)); install Node.js 20+ (e.g. NodeSource 20.x or https://nodejs.org/)"
fi

# 4. Optional: JDK 21 + Android SDK (design §32.x feat/1a-jvm-android-verify; #103).
if [ "$android" -eq 1 ]; then
    if ! [ -x /usr/lib/jvm/java-21-openjdk-amd64/bin/java ]; then
        say "openjdk-21"
        sudo_ apt-get update -q
        sudo_ apt-get install -y -q openjdk-21-jdk-headless unzip
    fi
    sdk=${ANDROID_HOME:-$ANDROID_HOME_DEFAULT}
    if ! [ -x "$sdk/cmdline-tools/latest/bin/sdkmanager" ]; then
        say "Android command-line tools into $sdk"
        tmp=$(mktemp -d)
        curl -sSLo "$tmp/tools.zip" "$ANDROID_CMDLINE_TOOLS"
        sudo_ mkdir -p "$sdk/cmdline-tools"
        sudo_ unzip -q "$tmp/tools.zip" -d "$tmp"
        sudo_ rm -rf "$sdk/cmdline-tools/latest"
        sudo_ mv "$tmp/cmdline-tools" "$sdk/cmdline-tools/latest"
        rm -rf "$tmp"
    fi
    say "Android platform/build-tools (licenses accepted)"
    yes | sudo_ "$sdk/cmdline-tools/latest/bin/sdkmanager" --licenses > /dev/null || true
    sudo_ "$sdk/cmdline-tools/latest/bin/sdkmanager" "platform-tools" "platforms;android-36" "build-tools;35.0.0" "build-tools;36.0.0"
    say "JAVA_HOME=/usr/lib/jvm/java-21-openjdk-amd64 ANDROID_HOME=$sdk"
    say "then: af install --toolchain java=/usr/lib/jvm/java-21-openjdk-amd64 --toolchain android-sdk=$sdk"
    if ! node_ok || ! have npm || ! have npx; then
        say "Node.js >= $NODE_MIN_MAJOR, npm, and npx are required to install Playwright $PLAYWRIGHT_VERSION Chromium"
        exit 1
    fi
    say "Playwright $PLAYWRIGHT_VERSION Chromium browser"
    npx --yes "playwright@$PLAYWRIGHT_VERSION" install chromium
    if have apt-get; then
        sudo_ env "PATH=$PATH" npx --yes "playwright@$PLAYWRIGHT_VERSION" install-deps chromium
    fi
fi

# 5. What this machine can confine (Landlock ABI >= 2 for the guards, unshare -r).
say "landlock probe:"
python3 -I tools/landlock-abi-probe.py 2 || say "Landlock ABI < 2 here: sandbox guards will fail or be skipped (see local-ci landlock job)"
say "done — next: sh tools/local-ci.sh"
