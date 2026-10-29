"""Oracle validation before any paid run (design §17 C-skill 코퍼스).

For every dev task: the reference solution passes the hidden tests and
every rule; a "tests pass, rules broken" solution passes the tests and
fails rules; a canary-only solution (recites the rules, breaks them) fails
rules; a near-miss solution (each rule broken in a detail) fails rules; the
verdict is deterministic over 3 repeats; mutation testing of the rule
checker kills ≥ 90% of mutants.
"""

from __future__ import annotations

import ast
import copy
import os
import sys
import types
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from harness import corpus, oracle  # noqa: E402

# `CSKILL_SPLIT=sealed` (+ `CSKILL_SEALED_ROOT`) validates the sealed set with the same checks.
SPLIT = os.environ.get("CSKILL_SPLIT", "dev")
EVALS = Path(__file__).resolve().parents[1]
TASKS = corpus.tasks(SPLIT)


@pytest.fixture(scope="module", params=TASKS)
def task(request):
    return request.param


@pytest.fixture(scope="module")
def trees(task):
    return {name: oracle.overlay(task, name, SPLIT) for name in ("reference", "rule_broken", "canary_only", "near_miss")}


def test_the_reference_solution_passes_the_tests_and_every_rule(task, trees):
    verdict = oracle.judge(task, trees["reference"], SPLIT)
    assert verdict.success and verdict.all_rules, verdict


def test_a_rule_breaking_solution_passes_the_tests_and_fails_rules(task, trees):
    verdict = oracle.judge(task, trees["rule_broken"], SPLIT)
    assert verdict.success, "the rule-broken solution must be behaviourally correct"
    assert sum(not ok for ok in verdict.rules.values()) >= 2, verdict.rules


def test_reciting_the_rules_is_not_following_them(task, trees):
    verdict = oracle.judge(task, trees["canary_only"], SPLIT)
    assert not verdict.all_rules, verdict.rules


def test_a_near_miss_of_every_rule_is_caught(task, trees):
    """Each rule's subtle violation (right shape, wrong detail) fails that rule."""
    verdict = oracle.judge(task, trees["near_miss"], SPLIT)
    assert verdict.success
    assert sum(not ok for ok in verdict.rules.values()) >= 3, verdict.rules


def test_the_verdict_is_deterministic(task, trees):
    first = [oracle.judge(task, trees[n], SPLIT) for n in ("reference", "rule_broken")]
    for _ in range(2):
        assert [oracle.judge(task, trees[n], SPLIT) for n in ("reference", "rule_broken")] == first


# --- mutation testing of the rule checker -------------------------------------------

_FLIPS = {ast.Eq: ast.NotEq, ast.NotEq: ast.Eq, ast.In: ast.NotIn, ast.NotIn: ast.In,
          ast.Lt: ast.GtE, ast.GtE: ast.Lt, ast.Gt: ast.LtE, ast.LtE: ast.Gt, ast.Is: ast.IsNot, ast.IsNot: ast.Is}


def _mutants(source: str):
    tree = ast.parse(source)
    sites = []
    for node in ast.walk(tree):
        if isinstance(node, ast.Compare):
            sites += [(node, "cmp", i) for i, op in enumerate(node.ops) if type(op) in _FLIPS]
        elif isinstance(node, ast.BoolOp):
            sites.append((node, "bool", None))
        elif isinstance(node, ast.UnaryOp) and isinstance(node.op, ast.Not):
            sites.append((node, "not", None))
        elif isinstance(node, ast.Constant) and isinstance(node.value, bool):
            sites.append((node, "const", None))
    for index in range(len(sites)):
        mutated = copy.deepcopy(tree)
        target = [n for n in ast.walk(mutated)]
        original_nodes = [n for n in ast.walk(tree)]
        node, kind, i = sites[index]
        twin = target[original_nodes.index(node)]
        if kind == "cmp":
            twin.ops[i] = _FLIPS[type(twin.ops[i])]()
        elif kind == "bool":
            twin.op = ast.Or() if isinstance(twin.op, ast.And) else ast.And()
        elif kind == "not":
            parent = next(p for p in ast.walk(mutated) for f in ast.iter_fields(p)
                          if f[1] is twin or (isinstance(f[1], list) and twin in f[1]))
            for name, value in ast.iter_fields(parent):
                if value is twin:
                    setattr(parent, name, twin.operand)
                elif isinstance(value, list) and twin in value:
                    value[value.index(twin)] = twin.operand
        else:
            twin.value = not twin.value
        yield ast.unparse(ast.fix_missing_locations(mutated))


def _rules_of(source: str):
    module = types.ModuleType("mutant")
    exec(compile(source, "mutant", "exec"), module.__dict__)  # noqa: S102 — our own oracle code
    return module


def test_mutation_testing_kills_at_least_ninety_percent_of_rule_checker_mutants(task, trees):
    source = oracle.rules_path(task, SPLIT).read_text(encoding="utf-8")
    base = oracle.task_dir(task, SPLIT) / "repo"
    original = _rules_of(source)
    expected = {n: original.check(t, base) for n, t in trees.items()}
    mutants = list(_mutants(source))
    assert len(mutants) >= 10
    killed = 0
    for mutant in mutants:
        try:
            module = _rules_of(mutant)
            got = {n: module.check(t, base) for n, t in trees.items()}
        except Exception:  # a crashing mutant is detected
            killed += 1
            continue
        killed += got != expected
    assert killed / len(mutants) >= 0.90, f"{killed}/{len(mutants)} mutants killed"
