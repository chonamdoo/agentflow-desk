#!/usr/bin/env bash
# C-skill measurement environment (design §17 C-skill Stage P 실행 규약 (4), S5).
# For the cloud environment's Setup script: the container is rebuilt per
# session, so these are installed again at start.
#  - host python3 pytest (same version as the guard env): the repos' own tests
#    and the agents' tests run on it in every arm;
#  - Android SDK platform 36 + build-tools 36.0.0 + platform-tools for the
#    lumi app tasks (Robolectric, JVM only; no emulator). Running this script
#    accepts the Android SDK licenses (the user agreed on 2026-10-29).
set -euo pipefail

if ! /usr/bin/python3 -c "import pytest" 2>/dev/null; then
  uv pip install --python /usr/bin/python3 --system --break-system-packages "pytest==9.1.1"
fi

SDK=/opt/android-sdk
if [ ! -d "$SDK/platforms/android-36" ]; then
  mkdir -p "$SDK/cmdline-tools"
  tmp=$(mktemp -d)
  curl -fsSL -o "$tmp/cmdtools.zip" "https://dl.google.com/android/repository/commandlinetools-linux-13114758_latest.zip"
  unzip -q -o "$tmp/cmdtools.zip" -d "$SDK/cmdline-tools"
  rm -rf "$SDK/cmdline-tools/latest" && mv "$SDK/cmdline-tools/cmdline-tools" "$SDK/cmdline-tools/latest"
  rm -rf "$tmp"
  yes | "$SDK/cmdline-tools/latest/bin/sdkmanager" --sdk_root="$SDK" --licenses >/dev/null
  "$SDK/cmdline-tools/latest/bin/sdkmanager" --sdk_root="$SDK" \
    "platforms;android-36" "build-tools;36.0.0" "platform-tools" >/dev/null
fi

# Maven Central rate-limits the shared egress (429): resolve through Google's
# public Maven Central mirror (user-approved 2026-10-29). Project files are untouched.
mkdir -p "$HOME/.gradle/init.d"
cp "$(dirname "$0")/cskill-maven-mirror.gradle.kts" "$HOME/.gradle/init.d/cskill-maven-mirror.gradle.kts"
