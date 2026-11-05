"""Disposable fixtures for real Temporal versus raw af delivery."""
import asyncio
import argparse
import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT))
from harness import Case, dump, oracle
from actual_retry import run


async def main(output):
    results = []
    for name, lose_response in (("normal", False), ("ack-lost", True)):
        c = Case(output / ("case-" + name)).setup()
        config = {"output": str(c.root / "temporal-artifacts"),
                  "ledger": str(c.ledger), "env": c.env,
                  "command": [str(c.installed), *c.takeover_args],
                  "cwd": str(c.leader),
                  "logical_command_id": "issue74-" + name + "-" + c.run,
                  "lose_first_response": lose_response}
        dump(c.root / "temporal-config.json", config)
        await run(config)
        c.finish()
        result = oracle(c.root, expected_takeovers=1)
        result.update({"case": name, "engine": "actual Temporal devserver",
                       "fault": "synthetic completion-response-loss exception" if lose_response else None})
        expected = ["logical_command_effect_count"] if lose_response else []
        assert result["failures"] == expected, result
        dump(c.root / "result.json", result)
        results.append(result)
    dump(output / "results.json", results)
    print(json.dumps(results, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--out", type=Path, default=ROOT / "temporal")
    args = parser.parse_args()
    asyncio.run(main(args.out.resolve()))
