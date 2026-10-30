"""``host-canary`` — host version regression detection (design §32.x ``feat/1b-multi`` 5;
multi r1 K8 (a)). A manual job; free by default (no model call).

    python3 -m evals.host_conformance canary --af <af> [--host h [--bin <path>]]... [--with-c20 --budget-usd B]

For each host: the installed CLI's ``--version`` and binary sha256 against the last non-probe
measurement in ``assets/conformance.json``. ``drift``: ``none`` / ``version`` / ``binary`` /
``never_verified`` / ``not_installed``; ``action`` is the command that measures it again. rc 0 when
every installed host is ``none``, 1 otherwise. A canary never changes a grade (§33.1): drift is a
signal to re-measure.
"""

from __future__ import annotations

import datetime as _dt
import json
from pathlib import Path

ASSET = Path(__file__).resolve().parents[2] / "assets" / "conformance.json"
REMEASURE = {"claude": "python3 -m evals.host_conformance probe --af <af> --host claude --check C20 --n 3 "
                       "--budget-usd <B>",
             "codex": "python3 -m evals.host_conformance probe --af <af> --host codex --check C20 --n 3 "
                      "--mock-provider"}


def last_measurement(host: str) -> dict | None:
    doc = json.loads(ASSET.read_text(encoding="utf-8"))
    rows = [m for m in doc["hosts"].get(host, {}).get("measurements", []) if m.get("check") != "probe"]
    rows.sort(key=lambda m: m["date"])
    return rows[-1] if rows else None


def row(host: str, binary: Path | None, version_of, sha_of) -> dict:
    last = last_measurement(host)
    out = {"host": host, "installed": binary is not None, "host_version": None, "binary_sha256": None,
           "last_verified_version": last["host_version"] if last else None,
           "verified_binary_sha256": last["binary_sha256"] if last else None}
    if binary is None:
        out.update(drift="not_installed", action=None)
        return out
    out["host_version"] = version_of(binary)
    out["binary_sha256"] = sha_of(binary)
    if last is None:
        drift = "never_verified"
    elif out["host_version"] != last["host_version"]:
        drift = "version"
    elif out["binary_sha256"] != last["binary_sha256"]:
        drift = "binary"
    else:
        drift = "none"
    out["drift"] = drift
    out["action"] = None if drift == "none" else REMEASURE.get(host, "no measurable check for this host here")
    return out


def report(rows: list[dict]) -> tuple[dict, int]:
    body = {"canary": 1, "date": _dt.date.today().isoformat(), "hosts": rows}
    bad = any(r["drift"] not in ("none", "not_installed") for r in rows)
    return body, 1 if bad else 0
