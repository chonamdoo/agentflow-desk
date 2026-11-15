"""원장 파일만으로 옛 kit과 새 kit의 Decision 재계산을 비교한다(모델 0회, 원장 무쓰기).

`af replay --run`은 leader·worktree가 있어야 하지만 `af replay --export <archive>`는 archive 안의 원장 바이트만으로
`af_core::replay`를 돈다(crates/af-cli/src/export.rs `replay_export`). 여기서는 원장 하나를 그 archive 형식(ustar,
`manifest.json{format: af-export, version: 1, run, items[{path, sha256, bytes}], replay{replayable: true,
decisions_sha256}}` + `ledger.jsonl`)으로 임시 디렉터리에 감싸 두 바이너리로 돌리고 보고서를 비교한다.
먼저 옛 kit으로 한 번 돌려 그 `decisions_sha256`을 얻고, 그 값을 manifest에 적은 archive(= 옛 kit이 만든 export와 같은 모양)를
두 바이너리로 돌린다. 옛 kit은 `export_match=true`(rc 0)여야 하고, 새 kit의 `export_match`가 false(rc 1)이면 Decision 열이 바뀌어
digest가 달라진 것이다(crates/af-cli/src/export.rs `replay_export`: verdict가 Reproduced여도 digest 불일치면 rc 1).

사용: python3 -I replay_compare.py --old <af 옛 kit> --new <af 새 kit> <ledger.jsonl> [...]
      python3 -I replay_compare.py --old … --new … --list <파일: 줄마다 ledger 경로>
출력: 원장마다 한 줄 JSON. 원장 내용·payload·stderr는 출력하지 않는다(Decision 종류 이름과 개수만). 비교는 Decision 전체
  객체의 동등(세부 필드 포함)이고, 종류·이유 이름은 `changes`를 찍을 때만 만든다. 원장에서 온 값은 모양을 검증해 찍는다:
  `run`은 UUID 모양(소문자 8-4-4-4-12)일 때만, 아니면 null; Decision 이름은 [a-z0-9_]만, 아니면 "?".
  정상: {ledger, run, state: "ok", old_verdict, new_verdict, rows: [옛, 새], differing_rows(Decision이 다른 행 수, 길이 차 포함),
         first_difference, changes: {"옛 -> 새": 개수}, same_final, final_change(다르면 "옛 -> 새" 이름, 같으면 null), same_checked, same_edges, same_digest,
         old_export_match/old_rc, new_export_match/new_rc}
  오류: 어느 쪽이든 보고서(JSON)를 못 내면 {ledger, run, state: "error", old: "no report (rc N)" | "ok", new: …} — 빈 배열 둘을
        "같음"으로 보고하지 않는다. verdict가 `unverifiable`이어도 error(`old`/`new`: "verdict unverifiable" | "ok"). 첫 탐침(옛 kit)이 보고서나 `decisions_sha256`을 못 내도 error({old: "probe: …", new:
        "not run"}): 빈 digest로 이어 가지 않는다. 원장 첫 줄이 JSON이 아니어도 error. 오류가 하나라도 있으면 rc 1.
"""

from __future__ import annotations

import argparse
import hashlib
import io
import json
import subprocess
import sys
import tarfile
import tempfile
import re
from pathlib import Path

UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")
LABEL = re.compile(r"[a-z0-9_]{1,40}")
VERDICTS = {"reproduced", "diverged", "unverifiable"}


def archive(ledger: bytes, run: str, digest: str = "") -> bytes:
    manifest = {"format": "af-export", "version": 1, "run": run,
                "items": [{"path": "ledger.jsonl", "sha256": hashlib.sha256(ledger).hexdigest(), "bytes": len(ledger)}],
                "replay": {"replayable": True, "decisions_sha256": digest}}
    out = io.BytesIO()
    with tarfile.open(fileobj=out, mode="w", format=tarfile.USTAR_FORMAT) as tar:
        for name, data in (("manifest.json", json.dumps(manifest).encode() + b"\n"), ("ledger.jsonl", ledger)):
            info = tarfile.TarInfo(name)
            info.size, info.mode, info.mtime = len(data), 0o600, 0
            tar.addfile(info, io.BytesIO(data))
    return out.getvalue()


def replay(binary: str, path: Path) -> tuple[dict | None, int]:
    """`(report, rc)`; `report` is None when the binary printed no JSON report."""
    try:
        result = subprocess.run([binary, "replay", "--export", str(path)], capture_output=True, text=True, timeout=120,
                                env={"PATH": "/usr/bin:/bin", "LC_ALL": "C", "HOME": str(path.parent)}, cwd=path.parent)
    except (OSError, subprocess.TimeoutExpired):
        return None, -1
    try:
        report = json.loads(result.stdout.splitlines()[0])
    except (IndexError, json.JSONDecodeError):
        return None, result.returncode
    usable = isinstance(report, dict) and isinstance(report.get("rows"), list) and all(k in report for k in ("rows", "checked", "edges", "final", "verdict"))
    return (report if usable else None), result.returncode


def label(decision) -> str:
    """The Decision's kind and its reason, never a payload (`blocked(int_moved)`, `wait(spec_delta_pending)`).
    Used only to print `changes`; the comparison itself is on the whole Decision objects."""
    if not isinstance(decision, dict):
        return "?"
    kind, detail = decision.get("decision"), decision.get("reason") or decision.get("on")
    kind = kind if isinstance(kind, str) and LABEL.fullmatch(kind) else "?"
    detail = detail if isinstance(detail, str) and LABEL.fullmatch(detail) else None
    return f"{kind}({detail})" if detail else kind


def decisions(report: dict) -> list:
    """The recomputed Decision of every row, as the report carries it (full objects, not labels)."""
    return [row.get("decision") if isinstance(row, dict) else None for row in report["rows"]]


def safe_run(value) -> str | None:
    """A ledger-derived run id is printed only when it has the UUID shape; anything else is dropped."""
    return value if isinstance(value, str) and UUID.fullmatch(value) else None


def error(ledger: Path, run, old: str, new: str) -> dict:
    return {"ledger": str(ledger), "run": safe_run(run), "state": "error", "old": old, "new": new}


def compare(old: str, new: str, ledger: Path) -> dict:
    data = ledger.read_bytes()
    try:
        first = next((json.loads(line) for line in data.splitlines() if line.strip()), {})
    except (ValueError, UnicodeDecodeError):
        return error(ledger, None, "unreadable ledger (first record is not JSON)", "not run")
    run = first.get("run", "") if isinstance(first, dict) else ""
    if not isinstance(run, str):
        run = ""
    with tempfile.TemporaryDirectory() as tmp:
        path = Path(tmp) / "run.tar"
        path.write_bytes(archive(data, run))
        probe, probe_rc = replay(old, path)
        digest = probe.get("decisions_sha256") if probe else None
        if not isinstance(digest, str) or not digest:
            # Without the old kit's own digest the export would not be what the old kit makes; do not go on.
            why = f"no report (rc {probe_rc})" if probe is None else "report without decisions_sha256"
            return error(ledger, run, f"probe: {why}", "not run")
        # An export the old kit would have made: its own digest in the manifest.
        path.write_bytes(archive(data, run, digest))
        a, a_rc = replay(old, path)
        b, b_rc = replay(new, path)
    if a is None or b is None:
        return error(ledger, run, "ok" if a else f"no report (rc {a_rc})", "ok" if b else f"no report (rc {b_rc})")
    if "unverifiable" in (a["verdict"], b["verdict"]):
        # The ledger could not be read to its end: an empty/short Decision column is not "no difference".
        return error(ledger, run, "verdict unverifiable" if a["verdict"] == "unverifiable" else "ok",
                     "verdict unverifiable" if b["verdict"] == "unverifiable" else "ok")
    da, db = decisions(a), decisions(b)
    pairs = list(zip(da, db))
    differing = [(x, y) for x, y in pairs if x != y]  # full Decision equality, detail fields included
    changes: dict[str, int] = {}
    for x, y in differing:
        key = f"{label(x)} -> {label(y)}"
        changes[key] = changes.get(key, 0) + 1
    verdict = lambda r: r["verdict"] if isinstance(r["verdict"], str) and r["verdict"] in VERDICTS else None
    return {"ledger": str(ledger), "run": safe_run(run), "state": "ok", "old_verdict": verdict(a), "new_verdict": verdict(b),
            "rows": [len(da), len(db)], "differing_rows": len(differing) + abs(len(da) - len(db)),
            "first_difference": next((i for i, (x, y) in enumerate(pairs) if x != y),
                                     None if len(da) == len(db) else min(len(da), len(db))),
            "changes": changes, "same_final": a["final"] == b["final"],
            "final_change": None if a["final"] == b["final"] else f"{label(a['final'])} -> {label(b['final'])}",
            "same_checked": a["checked"] == b["checked"],
            "same_edges": a["edges"] == b["edges"], "same_digest": a.get("decisions_sha256") == b.get("decisions_sha256"),
            "old_export_match": a.get("export_match"), "old_rc": a_rc,
            "new_export_match": b.get("export_match"), "new_rc": b_rc}


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--old", required=True)
    parser.add_argument("--new", required=True)
    parser.add_argument("--list")
    parser.add_argument("ledgers", nargs="*")
    args = parser.parse_args()
    paths = [Path(p) for p in args.ledgers]
    if args.list:
        paths += [Path(line.strip()) for line in Path(args.list).read_text().splitlines() if line.strip()]
    failed = 0
    for ledger in paths:
        row = compare(args.old, args.new, ledger)
        failed += row["state"] != "ok"
        print(json.dumps(row, ensure_ascii=False))
    return 1 if failed else 0


if __name__ == "__main__":
    raise SystemExit(main())
