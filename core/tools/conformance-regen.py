#!/usr/bin/env python3
"""Regenerate assets/conformance.json (design §32.x feat/1b-host-conformance).

    python3 tools/conformance-regen.py --af <af> [--add <host> <probe-output.json>]...

Derived fields come from the repository and the binary: `checks` from
tests/fixtures/host/conformance/catalog.json, `adapter_digest` and `delta`
from `af host capabilities --host <h>`, `fixtures_digest` from the host's
fixture directory, and `grades`/`measured`/`last_verified_version` by the
§32.x rule. `measurements[]` are kept as recorded; `--add` appends the
`measurement` object of an `evals.host_conformance probe` output. The kit CI
(tests/test_conformance.py) recomputes all of it independently.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
ASSET = REPO / "assets" / "conformance.json"
FIXTURES = REPO / "tests" / "fixtures" / "host" / "conformance"
HOSTS = ("claude", "codex", "omp", "pi", "agy", "generic")
ROLES = ("session", "worker", "reviewer")


def canonical(value) -> bytes:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")


def sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def caps(af: str, host: str):
    r = subprocess.run([af, "host", "capabilities", "--host", host], capture_output=True, check=False,
                       env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"})
    return json.loads(r.stdout) if r.returncode == 0 else None


def fixtures_digest(host: str):
    root = FIXTURES / host
    files = sorted(p for p in root.rglob("*") if p.is_file()) if root.is_dir() else []
    return sha(canonical({p.relative_to(root).as_posix(): sha(p.read_bytes()) for p in files})) if files else None


def main(argv: list[str]) -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--af", required=True)
    ap.add_argument("--add", nargs=2, action="append", default=[], metavar=("HOST", "FILE"))
    args = ap.parse_args(argv)
    catalog = json.loads((FIXTURES / "catalog.json").read_text(encoding="utf-8"))
    old = json.loads(ASSET.read_text(encoding="utf-8")) if ASSET.is_file() else {"hosts": {}}
    measurements = {h: list(old["hosts"].get(h, {}).get("measurements", [])) for h in HOSTS}
    for host, file in args.add:
        measurements[host].append(json.loads(Path(file).read_text(encoding="utf-8"))["measurement"])
    hosts = {}
    for host in HOSTS:
        c = caps(args.af, host)
        checks = {cid: {"ld": ch["hosts"][host]["ld"], "lh": ch["hosts"][host]["lh"]}
                  for cid, ch in catalog["checks"].items()}
        ld_ok = all(v["ld"] != "no_adapter" for v in checks.values())
        lh = [v["lh"] for v in checks.values() if v["lh"] != "not_applicable"]
        measured = bool(lh) and all(v == "pass" for v in lh)
        complete = all(v["ld"] != "deferred" for v in checks.values())
        delta = [] if c is None else c["degraded_delta"]
        grades = {}
        for role in ROLES:
            if c is None or not c["roles"][role]["available"] or not ld_ok:
                grades[role] = "unsupported"
            elif delta or not measured or not complete:
                grades[role] = "degraded"
            else:
                grades[role] = "full"
        verified = sorted((m for m in measurements[host] if m["check"] != "probe"), key=lambda m: m["date"])
        hosts[host] = {
            "adapter_digest": None if c is None else sha(canonical(c)),
            "fixtures_digest": fixtures_digest(host),
            "delta": delta,
            "checks": checks,
            "measured": measured,
            "last_verified_version": verified[-1]["host_version"] if verified else None,
            "grades": grades,
            "measurements": measurements[host],
        }
    doc = {"schema": 1, "projection_schema": 1, "hosts": hosts}
    ASSET.write_text(json.dumps(doc, indent=1, ensure_ascii=False) + "\n", encoding="utf-8")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
