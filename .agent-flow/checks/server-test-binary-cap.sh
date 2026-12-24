#!/bin/sh
set -eu
export LC_ALL=C

target="${1:-.}"
rule_id="${AF_ARCH_RULE_ID:-server-test-binary-cap}"

cd "$target"

cap_file=".agent-flow/checks/server-test-binary-cap.txt"
tests_dir="server-rs/crates/af-desk-server/tests"
cargo_toml="server-rs/crates/af-desk-server/Cargo.toml"

if [ ! -d "$tests_dir" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
  exit 0
fi

if [ ! -f "$cap_file" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[{"ruleId":"%s","path":"%s","line":1,"fingerprint":"%s:missing-cap","message":"missing cap file %s while %s exists"}]}\n' \
    "$rule_id" "$cap_file" "$rule_id" "$cap_file" "$tests_dir"
  exit 0
fi

cap=$(tr -d ' \t\r\n' < "$cap_file")
case "$cap" in
  ''|*[!0-9]*)
    printf '{"schemaVersion":"af-arch-check/1","violations":[{"ruleId":"%s","path":"%s","line":1,"fingerprint":"%s:invalid-cap","message":"invalid numeric cap in %s"}]}\n' \
      "$rule_id" "$cap_file" "$rule_id" "$cap_file"
    exit 0
    ;;
esac

top_count=$(find "$tests_dir" -maxdepth 1 -type f -name '*.rs' | wc -l | tr -d ' ')
dir_count=$(find "$tests_dir" -mindepth 2 -maxdepth 2 -type f -name 'main.rs' | wc -l | tr -d ' ')
explicit_count=0
if [ -f "$cargo_toml" ]; then
  explicit_count=$(grep -c '^[[:space:]]*\[\[test\]\]' "$cargo_toml" || true)
fi
count=$((top_count + dir_count + explicit_count))

if [ "$count" -gt "$cap" ]; then
  printf '{"schemaVersion":"af-arch-check/1","violations":[{"ruleId":"%s","path":"%s","line":1,"fingerprint":"%s:cap-exceeded","message":"af-desk-server integration test binary count %s (top=%s, main=%s, cargo_test=%s) exceeds cap %s; add cases to an existing domain suite instead of creating a new test binary"}]}\n' \
    "$rule_id" "$tests_dir" "$rule_id" "$count" "$top_count" "$dir_count" "$explicit_count" "$cap"
  exit 0
fi

printf '{"schemaVersion":"af-arch-check/1","violations":[]}\n'
