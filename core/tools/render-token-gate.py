#!/usr/bin/env python3
"""Render token regression gate (design §10.6·§19, product-gaps G-P4; v1 #331·#408).

    render-token-gate.py --baseline <baseline.json> --corpus <dir> [--extra <file>]...

The current measurement is the deterministic token estimate of everything the
kit sends a model on its own account: the golden render corpus (``*.md``
under ``--corpus``) plus each ``--extra`` file (the entry skill, the review
angle templates). ``est_tokens = ceil(bytes / 4)`` per file — no tokenizer,
no model call.

The gate fails (exit 1) when the base measured nothing — the baseline file is
missing or unreadable, is not ``measured: true``, or names no positive
``est_tokens`` — and when the current total exceeds 1.05 × the base. A base
that measured nothing is never a pass (#331). Findings go to stdout.
"""

from __future__ import annotations

import argparse
import json
import math
import sys
from pathlib import Path

LIMIT = 1.05


def est_tokens(path: Path) -> int:
    return math.ceil(len(path.read_bytes()) / 4)


def measure(corpus: Path, extras: list[Path]) -> dict[str, int]:
    out = {f"corpus/{p.name}": est_tokens(p) for p in sorted(corpus.glob("*.md"))}
    for extra in extras:
        out[f"extra/{extra.name}"] = est_tokens(extra)
    return out


def base_total(path: Path) -> tuple[int | None, str]:
    try:
        base = json.loads(path.read_text("utf-8"))
    except (OSError, ValueError) as error:
        return None, f"base measured nothing: {path} cannot be read ({error.__class__.__name__})"
    if not isinstance(base, dict) or base.get("measured") is not True:
        return None, f"base measured nothing: {path} is not a measured baseline"
    total = base.get("est_tokens")
    if not isinstance(total, int) or isinstance(total, bool) or total <= 0:
        return None, f"base measured nothing: {path} has no positive est_tokens"
    return total, ""


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--baseline", type=Path, required=True)
    parser.add_argument("--corpus", type=Path, required=True)
    parser.add_argument("--extra", type=Path, action="append", default=[])
    args = parser.parse_args(argv)
    current = measure(args.corpus, args.extra)
    total = sum(current.values())
    print("### Findings")
    if not current:
        print(f"- current measured nothing: no *.md under {args.corpus}")
        return 1
    base, why = base_total(args.baseline)
    if base is None:
        print(f"- {why}")
        print(f"- current est_tokens {total}")
        return 1
    ratio = total / base
    print(f"- base est_tokens {base}, current {total}, ratio {ratio:.4f} (limit {LIMIT})")
    if ratio > LIMIT:
        print(f"- regression: current est_tokens exceed {LIMIT} × base")
        return 1
    print("- no token regression")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
