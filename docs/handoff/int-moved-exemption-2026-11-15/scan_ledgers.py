"""읽기 전용 사전 선별: 면제 축소가 replay Decision 열을 바꿀 수 있는 원장을 센다.

후보 = 통합 노드 안의 관측 중 옛 면제(main의 next.rs:2848-2853)가 clean과 무관하게 살려 주는 것:
`evidence.tree{clean: false}`이고, 그 앞에 `integration.merged`가 있고(그 관측 뒤에 merge 없음), sha가 그 시점 int chain의 마지막
또는 그 앞 head인 것. chain은 `State::int_chain`(next.rs:2784-2829)을 그대로 따라 접두마다 계산한다(fan-out 진입은 `node.entered`뿐
아니라 `edge.taken`으로도 일어난다).
`integration.merged`가 없는 run(core-stage1·figure-out·bugfix 등)은 영향이 없다.
확정은 이 후보 run을 옛 kit과 새 kit의 `af replay --run <id>`로 돌려 Decision 열을 비교하는 것이다(이 스크립트는 사전 선별).
사용: python3 -I scan_ledgers.py <common git dir> [...]   (각 <common>/agent-flow/runs/*/ledger.jsonl을 읽는다)
      python3 -I scan_ledgers.py --list <파일>              (줄마다 ledger.jsonl 경로, 또는 {"path": …} JSON 한 줄)
출력: run마다 `run<TAB>records<TAB>merged<TAB>candidates(seq,...)`. 원장 내용은 출력하지 않는다. run(원장 디렉터리 이름)은 UUID 모양
(소문자 8-4-4-4-12)일 때만 찍고 아니면 `null`; seq는 정수만 찍고, 정수 `seq`가 없는 줄은 records에도 세지 않는다. 읽을 수 없거나 JSON이
아닌 줄이 있는 원장은 `<run>\t-\t-\terror`.

이 출력은 후보를 넉넉히 고르는 사전 선별(과포괄)이다 — 활성 노드가 통합 노드인지는 보지 않는다. 확정은 replay 비교다.
fan-out 진입은 노드 종류가 아니라 노드 이름 `fan_out`으로 찾는다(원장에는 노드 종류가 없고, 내장 fan-out 구성 둘이 모두 그렇게 부른다).
"""

from __future__ import annotations

import json
import re
import sys
from pathlib import Path

UUID = re.compile(r"[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}")


# Both built-in compositions that fan out name the node `fan_out` (assets/compositions/opt-in/parallel/1.yaml:18,
# orchestrate/1.yaml:26). The ledger does not carry node kinds (the graph is rebuilt from the pinned id@version), so the
# scan recognises the fan-out invocation by that path (and by `node.entered.kind`).
FAN_OUT_PATHS = {"fan_out"}


def is_instance(path: str) -> bool:
    """`graph::instance_path`: a task instance's node (`fan_out[t1]/…`), not a top-level invocation."""
    return "[" in path


def first_fan_out_entry(records: list[dict]) -> int | None:
    """The entry seq of the first fan_out invocation. An invocation is entered by `node.entered` OR as the target of an
    `edge.taken` (`Invocation.entered` = that record's seq, next.rs:125-137, 477-503; fan-out is entered through
    `edge.taken` in practice, interp.rs ~1778-1790)."""
    for r in records:
        p = r.get("payload") or {}
        if r.get("type") == "node.entered" and not is_instance(p.get("path", "")) \
                and (p.get("path") in FAN_OUT_PATHS or p.get("kind") == "fan_out"):
            return r.get("seq")
        if r.get("type") == "edge.taken" and not is_instance(p.get("to_path", "")) and p.get("to_path") in FAN_OUT_PATHS:
            return r.get("seq")
    return None


def int_chain(records: list[dict]) -> list[str]:
    """`State::int_chain` (crates/af-core/src/next.rs:2784-2829, this branch), step by step:
    - `first` = entry seq of the first fan_out invocation (2788-2792); no fan_out -> empty chain (2793-2795).
    - `base` = sha of the last `evidence.tree` with seq < first (2796-2804), else the first `ws.allocated{kind: integration}`'s
      `base_oid` (2805-2812); `chain` starts with it when there is one (2813).
    - then, in ledger order: every `integration.merged.sha` is pushed (2816); every `evidence.findings` with seq > first,
      `unbound == []`, `sha256` not null and `sha != chain.last` is pushed (2817-2824)."""
    first = first_fan_out_entry(records)
    if first is None:
        return []
    base = None
    for r in reversed(records):
        if r.get("seq", 0) < first and r.get("type") == "evidence.tree":
            base = (r.get("payload") or {}).get("sha")
            break
    if base is None:
        for r in records:
            p = r.get("payload") or {}
            if r.get("type") == "ws.allocated" and p.get("kind") == "integration":
                base = p.get("base_oid")
                break
    chain = [base] if base is not None else []
    for r in records:
        p = r.get("payload") or {}
        if r.get("type") == "integration.merged":
            chain.append(p.get("sha"))
        elif r.get("type") == "evidence.findings" and r.get("seq", 0) > first and not p.get("unbound") \
                and p.get("sha256") is not None and (chain[-1] if chain else None) != p.get("sha"):
            chain.append(p.get("sha"))
    return chain


def candidates(records: list[dict]) -> list[int]:
    """Seqs of the `evidence.tree{clean: false}` observations the old exemption (`int_moved(integrating = true)`,
    main의 next.rs:2848-2853: `merged.is_some() && (sha == expected || previous == Some(&sha))`, no merge after the observation)
    keeps from being `Blocked` at some prefix of the ledger and the narrowed one does not. Evaluated per prefix with the
    chain as it stood there. Not checked: that the active node is the integrate node (so this over-selects)."""
    out: set[int] = set()
    for n in range(len(records)):
        prefix = records[: n + 1]
        tree = next((r for r in reversed(prefix) if r.get("type") == "evidence.tree"), None)
        if tree is None or (tree.get("payload") or {}).get("clean") is not False:
            continue
        merged = [r["seq"] for r in prefix if r.get("type") == "integration.merged"]
        if not merged or merged[-1] > tree.get("seq", 0):
            continue
        chain = int_chain(prefix)
        if chain and (tree["payload"].get("sha") in chain[-2:]):
            out.add(tree["seq"])
    return sorted(out)


def ledgers(args: list[str]) -> list[Path]:
    if args[:1] == ["--list"]:
        out = []
        for line in Path(args[1]).read_text(encoding="utf-8").splitlines():
            line = line.strip()
            if line:
                out.append(Path(json.loads(line)["path"] if line.startswith("{") else line))
        return out
    return [p for common in args for p in sorted(Path(common, "agent-flow", "runs").glob("*/ledger.jsonl"))]


def load(ledger: Path) -> list[dict] | None:
    """The ledger's records; only objects with an integer `seq` count (a ledger record always has one). None if a line
    is not JSON or the file cannot be read."""
    try:
        rows = [json.loads(line) for line in ledger.read_text(encoding="utf-8").splitlines() if line.strip()]
    except (OSError, ValueError):
        return None
    return [r for r in rows if isinstance(r, dict) and isinstance(r.get("seq"), int) and not isinstance(r.get("seq"), bool)]


def main(args: list[str]) -> int:
    for ledger in ledgers(args):
        # The run directory name is printed only when it has the UUID shape; ledger-derived seqs only when integers.
        name = ledger.parent.name if UUID.fullmatch(ledger.parent.name) else "null"
        rows = load(ledger)
        if rows is None:
            print(f"{name}\t-\t-\terror")
            continue
        merged = sum(1 for r in rows if r.get("type") == "integration.merged")
        found = [n for n in (candidates(rows) if merged else []) if isinstance(n, int) and not isinstance(n, bool)]
        print(f"{name}\t{len(rows)}\t{merged}\t{','.join(map(str, found)) or '-'}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
