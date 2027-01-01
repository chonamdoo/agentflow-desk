"""The "v1 can be reinstalled" judgement V1–V6 (design §32.x feat/1b-uninstall-v1).

    python3 -I tools/v1-reinstallable.py <leader checkout> [<copy of kit-assets.json>]

Not distributed; the CI job v1-roundtrip and tests/test_uninstall.py use it
through tools/v1-roundtrip.sh. Reads only. Prints one line per blocker and
exits 1 when there is any, 0 otherwise. V6 needs the receipt the
uninstalled kit kept (copied before the uninstall): no file it recorded may
still hold the recorded bytes unless git tracks it. v1 is never run.
"""

import hashlib
import json
import os
import subprocess
import shlex
import sys
from pathlib import Path

BEGIN = "# >>> agent-flow (managed by `af install`; edit outside this block)"
HOST_FILES = (".claude/settings.local.json", ".claude/settings.json", ".codex/hooks.json", ".Codex/hooks.json")
ENTRY_TARGET = "../../.agent-flow/skills/agent-flow"


def commands(value):
    for blocks in (value.get("hooks") or {}).values():
        for block in blocks or []:
            for hook in (block or {}).get("hooks") or []:
                command = hook.get("command") if isinstance(hook, dict) else None
                if isinstance(command, str):
                    yield command


def tracked(leader: Path, rel: str) -> bool:
    result = subprocess.run(["git", "-C", str(leader), "ls-files", "--error-unmatch", "--", rel],
                            capture_output=True, check=False)
    return result.returncode == 0


def blockers(leader: Path, receipt: Path | None = None) -> list:
    common = (leader / ".git").resolve()
    runtime = common / "agent-flow"
    binary = str(runtime / "kit" / "bin" / "af")
    out = []
    if (runtime / "kit").exists() or (runtime / "kit").is_symlink():
        out.append(f"V1: {runtime / 'kit'} is still there")
    if (leader / ".agent-flow" / "kit.json").exists():
        out.append("V1: .agent-flow/kit.json is there")
    links = list((leader / ".agent-flow").rglob("*")) + [leader / ".claude" / "skills" / "agent-flow"]
    for path in links:
        if path.is_symlink():
            target = os.readlink(path)
            if target.startswith(str(runtime)) or target == ENTRY_TARGET:
                out.append(f"V2: {path.relative_to(leader)} -> {target}")
    for rel in HOST_FILES:
        path = leader / rel
        if not path.is_file() or path.is_symlink():
            continue
        try:
            value = json.loads(path.read_text("utf-8"))
        except ValueError as error:
            out.append(f"V3: {rel} cannot be read ({error})")
            continue
        for command in commands(value):
            try:
                words = shlex.split(command)
            except ValueError:
                continue
            if words and words[0] == binary:
                out.append(f"V3: {rel}: {command}")
    exclude = common / "info" / "exclude"
    if exclude.is_file() and BEGIN in exclude.read_text("utf-8", "replace"):
        out.append("V4: info/exclude still holds the agent-flow block")
    for claim in sorted((leader / ".agent-flow" / "runs").glob("*/active")):
        out.append(f"V5: {claim.relative_to(leader)} (v1 install would see an active run)")
    if receipt is not None:
        for rel, digest in sorted(json.loads(receipt.read_text("utf-8"))["files"].items()):
            path = leader / rel
            if path.is_file() and not path.is_symlink() \
                    and hashlib.sha256(path.read_bytes()).hexdigest() == digest and not tracked(leader, rel):
                out.append(f"V6: {rel} still holds the bytes the kit recorded")
    return out


def main() -> int:
    if len(sys.argv) not in (2, 3):
        print("usage: v1-reinstallable.py <leader checkout> [<copy of kit-assets.json>]", file=sys.stderr)
        return 2
    found = blockers(Path(sys.argv[1]), Path(sys.argv[2]) if len(sys.argv) == 3 else None)
    for line in found:
        print(line)
    return 1 if found else 0


if __name__ == "__main__":
    sys.exit(main())
