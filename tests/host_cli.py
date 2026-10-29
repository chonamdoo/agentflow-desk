"""Black-box drivers for the host adapter surface (design §8.2, R12 K4·K5).

``af host normalize|collect|transcript|capabilities`` are read-only views of
the ``af-host`` adapter verbs (``normalize``, result/exit collection,
``collect_usage``, capability declaration). The guards feed them bytes on
stdin or a file path and read one JSON object from stdout.
"""

from __future__ import annotations

import json
import subprocess
from pathlib import Path

FIXTURES = Path(__file__).resolve().parent / "fixtures" / "host"

HOST_EVENT_KEYS = {
    "schema",
    "host",
    "host_version",
    "event",
    "tool",
    "tool_use_id",
    "command",
    "cwd",
    "paths",
    "exit_code",
    "exit_source",
    "host_reported_success",
    "output_lines",
    "session_id",
    "agent_id",
    "permission_mode",
    "transcript_path",
    "session_source",
    "compact_trigger",
    "attribution",
    "unrecognized_payload",
    "raw_digest",
}


def env(home: Path, extra: dict | None = None) -> dict:
    out = {"PATH": "/usr/bin:/bin", "HOME": str(home), "LC_ALL": "C"}
    out.update(extra or {})
    return out


def af(
    af_bin: Path,
    cwd: Path,
    *args: str,
    stdin: bytes = b"",
    extra_env: dict | None = None,
) -> subprocess.CompletedProcess[bytes]:
    return subprocess.run(
        [str(af_bin), *args],
        cwd=cwd,
        env=env(cwd, extra_env),
        input=stdin,
        capture_output=True,
        timeout=60,
        check=False,
    )


def body(result: subprocess.CompletedProcess[bytes]) -> dict:
    assert result.returncode == 0, result.stderr.decode(errors="replace")
    text = result.stdout.decode()
    assert text.endswith("\n") and text.count("\n") == 1, text
    return json.loads(text)


def normalize(af_bin: Path, cwd: Path, host: str, payload, *, extra_env: dict | None = None) -> dict:
    raw = payload if isinstance(payload, bytes) else json.dumps(payload).encode()
    return body(af(af_bin, cwd, "host", "normalize", "--host", host, stdin=raw, extra_env=extra_env))


def collect(af_bin: Path, cwd: Path, lines: list, *extra: str, host: str = "claude", tail: str = "") -> dict:
    raw = "".join((line if isinstance(line, str) else json.dumps(line)) + "\n" for line in lines) + tail
    return body(af(af_bin, cwd, "host", "collect", "--host", host, *extra, stdin=raw.encode()))


def transcript(af_bin: Path, cwd: Path, path: Path, since: str, until: str, host: str = "claude") -> dict:
    return body(
        af(
            af_bin,
            cwd,
            "host",
            "transcript",
            "--host",
            host,
            "--transcript",
            str(path),
            "--since",
            since,
            "--until",
            until,
        )
    )


def capabilities(af_bin: Path, cwd: Path, host: str) -> dict:
    return body(af(af_bin, cwd, "host", "capabilities", "--host", host))


def fixture(name: str):
    return json.loads((FIXTURES / name).read_text("utf-8"))


def tree(root: Path) -> list[str]:
    return sorted(p.relative_to(root).as_posix() for p in root.rglob("*"))
