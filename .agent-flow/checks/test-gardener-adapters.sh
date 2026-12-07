#!/bin/sh
set -eu
export LC_ALL=C

SCRIPT_DIR="$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)"
REPO_ROOT="$(CDPATH= cd -- "$SCRIPT_DIR/../.." && pwd)"
TARGET_DIR="${CARGO_TARGET_DIR:-$REPO_ROOT/server-rs/target}"
LINT_BIN="${AF_ARCH_LINT_BIN:-$TARGET_DIR/debug/af-arch-lint}"

if [ ! -x "$LINT_BIN" ]; then
  cargo build --offline --locked --manifest-path "$REPO_ROOT/server-rs/Cargo.toml" -p af-arch-lint --bin af-arch-lint
  LINT_BIN="$TARGET_DIR/debug/af-arch-lint"
fi

TMP_DIR="$(mktemp -d "${TMPDIR:-/tmp}/af-gardener-arch-test.XXXXXX")"
cleanup() {
  rm -rf "$TMP_DIR"
}
trap cleanup EXIT

PILOT_REPO="$TMP_DIR/repo"
cp -Rc "$REPO_ROOT" "$PILOT_REPO"

python3 -I - "$PILOT_REPO/.agent-flow/arch-rules.toml" <<'PY'
import sys
from pathlib import Path
p = Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
header = 'schema_version = "af-arch-rules/1"\n\n[repo]\ndefault_branch = "main"\n\n'
marker = 'id = "macos-test-gate"'
idx = txt.find(marker)
assert idx != -1
block_start = txt.rfind("[[rules]]", 0, idx)
p.write_text(header + txt[block_start:], encoding="utf-8")
PY

echo "==> [1/4] Clean repo with 3 pilot rules expects exit 0"
set +e
OUT0="$("$LINT_BIN" check --repo-root "$PILOT_REPO" --config "$PILOT_REPO/.agent-flow/arch-rules.toml" --format text 2>&1)"
RC0=$?
set -e
printf '%s\n' "$OUT0"
if [ "$RC0" -ne 0 ]; then
  echo "FAIL: expected exit 0 on clean pilot repo, got $RC0" >&2
  exit 1
fi

echo "==> [2/4] Repro fixtures (56e44dba4 + 680ca6c0e + partial gardener wiring) expect exit 1"
REPRO_REPO="$TMP_DIR/repro"
cp -Rc "$PILOT_REPO" "$REPRO_REPO"
python3 -I - "$REPRO_REPO" <<'PY'
import json
import shutil
from pathlib import Path
import sys
root = Path(sys.argv[1])
sys_fs = root / "server-rs/crates/af-desk-server/src/features/read_api/system_fs.rs"
s = sys_fs.read_text(encoding="utf-8")
assert '#[cfg(all(test, target_os = "macos"))]' in s
s = s.replace(
    '#[cfg(all(test, target_os = "macos"))]\nmod tests {\n    use super::*;\n\n    #[test]',
    '#[cfg(test)]\nmod tests {\n    use super::*;\n\n    #[cfg(target_os = "macos")]\n    #[test]',
    1,
)
sys_fs.write_text(s, encoding="utf-8")

cd_map = root / "skills/desk/control-desk/1.0.0/references/desk-feature-map.md"
cd_map.write_text(cd_map.read_text(encoding="utf-8") + "\n", encoding="utf-8")

pos_lock = json.loads((root / ".agent-flow/checks/fixtures/gardener-wiring-parity/positive/skills/skills.lock.json").read_text(encoding="utf-8"))
cur_lock_path = root / "skills/skills.lock.json"
cur_lock = json.loads(cur_lock_path.read_text(encoding="utf-8"))
cur_lock["skills"].extend(pos_lock["skills"])
cur_lock_path.write_text(json.dumps(cur_lock, indent=2) + "\n", encoding="utf-8")
pos_skill = root / ".agent-flow/checks/fixtures/gardener-wiring-parity/positive/skills/desk/codebase-gardener"
shutil.copytree(pos_skill, root / "skills/desk/codebase-gardener")
PY

set +e
OUT1="$("$LINT_BIN" check --repo-root "$REPRO_REPO" --config "$REPRO_REPO/.agent-flow/arch-rules.toml" --format text 2>&1)"
RC1=$?
set -e
printf '%s\n' "$OUT1"
if [ "$RC1" -ne 1 ]; then
  echo "FAIL: expected exit 1 on repro repo, got $RC1" >&2
  exit 1
fi
for rule_id in macos-test-gate control-desk-sync gardener-wiring-parity; do
  case "$OUT1" in
    *"[BLOCKING:${rule_id}]"*) ;;
    *) echo "FAIL: missing blocking violation for ${rule_id}" >&2; exit 1 ;;
  esac
done

echo "==> [3/4] Vacuous adapter tamper expects exit 2 (invalid_rule_fixture)"
for rule_script in macos-test-gate.sh control-desk-sync.sh gardener-wiring-parity.sh; do
  VAC_REPO="$TMP_DIR/vac-$rule_script"
  cp -Rc "$PILOT_REPO" "$VAC_REPO"
  cat > "$VAC_REPO/.agent-flow/checks/$rule_script" <<'SH'
#!/bin/sh
echo '{"schemaVersion":"af-arch-check/1","violations":[]}'
SH
  chmod +x "$VAC_REPO/.agent-flow/checks/$rule_script"
  set +e
  OUT2="$("$LINT_BIN" check --repo-root "$VAC_REPO" --config "$VAC_REPO/.agent-flow/arch-rules.toml" --format text 2>&1)"
  RC2=$?
  set -e
  printf '%s\n' "$OUT2"
  if [ "$RC2" -ne 2 ]; then
    echo "FAIL: expected exit 2 on vacuous $rule_script, got $RC2" >&2
    exit 1
  fi
  case "$OUT2" in
    *"invalid_rule_fixture"*) ;;
    *) echo "FAIL: expected invalid_rule_fixture error for $rule_script" >&2; exit 1 ;;
  esac
done

echo "==> [4/4] --strict-gardener-wiring catches unlanded wiring on main"
STRICT_OUT="$(sh "$REPO_ROOT/.agent-flow/checks/gardener-wiring-parity.sh" --strict-gardener-wiring "$REPO_ROOT")"
case "$STRICT_OUT" in
  *'"ruleId": "gardener-wiring-parity"'*|*'"ruleId":"gardener-wiring-parity"'*) ;;
  *) echo "FAIL: --strict-gardener-wiring did not emit violations" >&2; exit 1 ;;
esac

echo "PASS: test-gardener-adapters verified exit 0 (clean), exit 1 (3/3 repros), exit 2 (3/3 vacuous fail-closed), and strict parity"
