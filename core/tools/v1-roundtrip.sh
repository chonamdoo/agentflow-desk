#!/bin/sh
# v1-roundtrip (design §32.x feat/1b-uninstall-v1; packaging r1 §5.6·§6.5).
# Not distributed. The CI job and tests/test_uninstall.py run this script.
#
#   sh tools/v1-roundtrip.sh <af binary> <empty work dir>
#
# A fresh git repository gets the host registrations a v1 project leaves
# behind once its .agent-flow/ is removed (written by hand in the shapes the
# v1 guards document — v1 is never downloaded or run), then: v2 install is
# refused (rc 2, no kit) -> install --remove-v1-registrations -> status ->
# a user edit -> uninstall -> tools/v1-reinstallable.py judges V1–V6 -> the
# user's bytes, backups and the install lock inode are still there (V7) ->
# v2 installs again (V8).
set -eu

die() {
    echo "v1-roundtrip: $*" >&2
    exit 1
}

[ $# -eq 2 ] || { echo "usage: v1-roundtrip.sh AF_BINARY WORK_DIR" >&2; exit 2; }
[ -x "$1" ] || die "not an executable: $1"
af=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
work=$2
if [ -e "$work" ]; then
    [ -d "$work" ] && [ -z "$(ls -A "$work")" ] || die "work dir must be empty or missing: $work"
fi
mkdir -p "$work"
work=$(cd "$work" && pwd)
tools=$(cd "$(dirname "$0")" && pwd)
repo="$work/project"
HOME="$work/home"
AGENT_FLOW_STATE_ROOT="$work/state"
LC_ALL=C
export HOME AGENT_FLOW_STATE_ROOT LC_ALL
mkdir -p "$HOME"

git init -q -b main "$repo"
git -C "$repo" -c user.name=ci -c user.email=ci@example.invalid commit -q --allow-empty -m init
repo=$(cd "$repo" && pwd -P)

# The v1 residue: shell-quoted launcher + script (+ --host on recorders) in
# .claude/settings.json next to a custom hook, the old relative form alone
# in .codex/hooks.json.
python3 -I - "$repo" <<'PY'
import json, shlex, sys
from pathlib import Path
root = Path(sys.argv[1])
def v1(name, host=None):
    command = (shlex.quote(str(root / ".agent-flow/bin/agent-flow-hook")) + " "
               + shlex.quote(str(root / ".agent-flow/scripts/hooks" / name)))
    return {"type": "command", "command": command + (f" --host {shlex.quote(host)}" if host else "")}
settings = {"hooks": {
    "PreToolUse": [{"matcher": "Bash", "hooks": [v1("guard-protected-branch.sh"), v1("guard-host-worktree.sh"),
                                                 {"type": "command", "command": "./custom-hook.sh"}]}],
    "PostToolUse": [{"hooks": [v1("record-command-run.py", "claude"), v1("bind-host-worktree.py", "claude"),
                               v1("comment-checker.py"), v1("worktree-tripwire.py")]}],
    "Stop": [{"matcher": "", "hooks": [v1("show-phase-status.sh")]}]}}
(root / ".claude").mkdir()
(root / ".claude/settings.json").write_text(json.dumps(settings, indent=2) + "\n")
(root / ".codex").mkdir()
(root / ".codex/hooks.json").write_text(json.dumps({"hooks": {"PostToolUse": [{"hooks": [
    {"type": "command", "command": ".agent-flow/scripts/hooks/comment-checker.py"}]}]}}, indent=2) + "\n")
PY

set +e
"$af" install --root "$repo" > "$work/refused.out" 2> "$work/refused.err"
rc=$?
set -e
[ "$rc" -eq 2 ] || die "install with v1 residue exited $rc, expected 2"
grep -q "v1 registration: .claude/settings.json" "$work/refused.err" || die "the refusal names no v1 entry"
[ ! -e "$repo/.git/agent-flow/kit" ] || die "the refused install wrote kit/"

"$af" install --root "$repo" --remove-v1-registrations > "$work/install.out"
grep -q "removed v1 registration: .claude/settings.json" "$work/install.out" || die "no v1 entry was removed"
[ ! -e "$repo/.codex/hooks.json" ] || die ".codex/hooks.json held only v1 entries and stayed"
(cd "$repo" && .agent-flow/bin/af status > /dev/null) || die "status after install failed"

printf '\n# team rule\n' >> "$repo/.agent-flow/skills/agent-flow/SKILL.md"
cp "$repo/.git/agent-flow/kit/kit-assets.json" "$work/receipt.json"
lock_inode=$(stat -c %i "$repo/.git/agent-flow/install.lock")

"$af" uninstall --root "$repo" > "$work/uninstall.out"
python3 -I "$tools/v1-reinstallable.py" "$repo" "$work/receipt.json" || die "the checkout is not v1-reinstallable"

python3 -I - "$repo" <<'PY' || die "user bytes were lost (V7)"
import json, sys
from pathlib import Path
root = Path(sys.argv[1])
settings = json.loads((root / ".claude/settings.json").read_text())
assert settings == {"hooks": {"PreToolUse": [{"matcher": "Bash", "hooks": [
    {"type": "command", "command": "./custom-hook.sh"}]}]}}, settings
assert (root / ".agent-flow/skills/agent-flow/SKILL.md").read_text().endswith("# team rule\n")
assert any((root / ".agent-flow/backups").rglob("settings.json"))
assert (root / ".git/agent-flow/repo-id").is_file()
PY
[ "$(stat -c %i "$repo/.git/agent-flow/install.lock")" = "$lock_inode" ] || die "the install lock was replaced"

"$af" install --root "$repo" > "$work/reinstall.out" || die "v2 does not install again (V8)"
(cd "$repo" && .agent-flow/bin/af status > /dev/null) || die "status after the reinstall failed"
echo "v1-roundtrip: ok"
