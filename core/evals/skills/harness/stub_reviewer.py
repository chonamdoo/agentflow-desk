"""The fixture reviewer of the dry run (design §17 Stage C v2 checklist:
`--fixture` makes no model call). One executable per provider name
(`claude`, `codex`), pinned at install as `--toolchain <name>=<path>` in
place of the real CLIs. It reads nothing from the network and calls no
model: it answers `--version`, then prints an approving review in the
provider's output shape (Claude: the `--output-format json` result
envelope with a zero cost; Codex: the text verdict and a `tokens used`
total of 0 on stderr). Each launch appends one line to `$HOME/stub-calls`
(the reviewer's provider home, the one place its profile lets it write).
"""

from __future__ import annotations

import stat
from pathlib import Path

VERSION = "stub-reviewer 0.0.0"

SCRIPT = r'''#!/usr/bin/python3 -I
import json, os, sys
name = os.path.basename(sys.argv[0])
if sys.argv[1:] == ["--version"]:
    print("%VERSION%")
    raise SystemExit(0)
try:
    with open(os.path.join(os.environ.get("HOME", "/nonexistent"), "stub-calls"), "a") as handle:
        handle.write(name + "\n")
except OSError:
    pass
text = "## Review\nThe fixture reviewer approves (dry run: no model).\n\nverdict: approve\n"
argv = sys.argv[1:]
if name == "claude" and "--output-format" in argv:
    sys.stdout.write(json.dumps({"type": "result", "subtype": "success", "is_error": False, "result": text,
                                 "total_cost_usd": 0.0,
                                 "usage": {"input_tokens": 0, "cache_creation_input_tokens": 0,
                                           "cache_read_input_tokens": 0, "output_tokens": 0},
                                 "modelUsage": {"stub": {}}}))
else:
    sys.stdout.write(text)
    sys.stderr.write("stub\ntokens used\n0\n")
raise SystemExit(0)
'''.replace("%VERSION%", VERSION)

PROVIDERS = ("claude", "codex")


def write(directory: Path) -> dict[str, str]:
    """The stub CLIs under `directory`, by provider name."""
    directory.mkdir(parents=True, exist_ok=True)
    out = {}
    for name in PROVIDERS:
        path = directory / name
        # Independence is by executable identity (path, inode, digest — design
        # §32.x PR 12): each provider is its own file with its own bytes.
        path.write_text(SCRIPT + f"# stub provider: {name}\n", encoding="utf-8")
        path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
        out[name] = str(path)
    return out
