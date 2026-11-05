#!/usr/bin/env python3
"""Finite contract model; NOT implemented af or a durable runtime prototype.

The modeled effect is the local attempt-rotation fact. Atomic origin+effect
here means one abstract durable step; no claim that the product provides it,
or that arbitrary external effects can share that step. A process crash retains
the modeled durable state. Power loss, lease/auth and external API are excluded.
"""
import json
from pathlib import Path


class Protocol:
    def __init__(self, mode):
        self.mode = mode
        self.next_action = 1
        self.effects = []
        self.receipts = {}
        self.pending = {}

    def deliver(self, command, digest="payload-v1", crash=None):
        if self.mode == "always_block":
            return ("Unknown", None)
        if command in self.receipts:
            old_digest, original = self.receipts[command]
            if old_digest != digest:
                return ("Conflict", None)
            return ("Applied", self.next_action if self.mode == "latest_result" else original)
        if self.mode == "intent_unknown" and command in self.pending:
            return ("Unknown", None)
        if self.mode == "bound_origin" and command in self.pending:
            pinned_digest, pinned_action = self.pending[command]
            if digest != pinned_digest:
                return ("Conflict", None)
            if pinned_action != self.next_action:
                return ("Superseded", None)
        if crash == "before":
            return ("Crash", None)
        self.pending.setdefault(command, (digest, self.next_action))
        if crash == "after_intent":
            return ("Crash", None)
        original = self.next_action
        if self.mode == "early_receipt":
            self.receipts[command] = (digest, original)
            if crash == "after_early_receipt":
                return ("Crash", None)
        self.effects.append((command, original))
        self.next_action += 1
        if self.mode in ("atomic_origin", "bound_origin", "latest_result"):
            self.receipts[command] = (digest, original)
        if crash == "after_effect":
            return ("Crash", None)
        self.receipts[command] = (digest, original)
        return ("Applied", original)


def evaluate(mode, crash):
    p = Protocol(mode)
    first = p.deliver("A", crash=crash)
    retry = p.deliver("A")
    effects_a = [e for e in p.effects if e[0] == "A"]
    violations = []
    if len(effects_a) > 1:
        violations.append("duplicate_effect")
    if retry[0] == "Applied" and effects_a != [("A", retry[1])]:
        violations.append("receipt_without_exact_effect")
    if retry[0] == "Unknown" and crash is None:
        violations.append("normal_false_block")
    # Independent new logical command must be able to advance on normal success.
    if retry[0] == "Applied":
        second = p.deliver("B")
        replay_old = p.deliver("A")
        mismatch = p.deliver("A", "different-payload")
        if second != ("Applied", 2) or p.effects != [("A", 1), ("B", 2)]:
            violations.append("new_command_liveness_or_order")
        if replay_old != ("Applied", 1):
            violations.append("original_result_not_replayed")
        if mismatch != ("Conflict", None):
            violations.append("payload_mismatch_not_refused")
    return {"mode": mode, "crash": crash, "first": first, "retry": retry,
            "effects": p.effects, "violations": violations,
            "unresolved": retry[0] == "Unknown"}


def binding_cases(mode):
    # A has been durably accepted for action 1. Another valid command B
    # performs action 1 while A's dispatcher is down. A must not move on to 2.
    p = Protocol(mode)
    p.deliver("A", crash="after_intent")
    b = p.deliver("B")
    replay = p.deliver("A")
    interleaving = {"mode": mode, "schedule": "A accepted(action1), crash, B applies(action1), redeliver A",
                    "B": b, "A_replay": replay, "effects": p.effects,
                    "violations": [] if replay == ("Superseded", None) and p.effects == [("B", 1)] else ["accepted_action_not_pinned"]}
    p = Protocol(mode)
    p.deliver("A", crash="after_intent")
    conflict = p.deliver("A", "different-payload")
    mismatch = {"mode": mode, "schedule": "A accepted, crash, same ID with changed payload",
                "retry": conflict, "effects": p.effects,
                "violations": [] if conflict == ("Conflict", None) and p.effects == [] else ["pending_payload_not_bound"]}
    return [interleaving, mismatch]


def main():
    modes = ("atomic_origin", "bound_origin", "separate_receipt", "intent_unknown", "early_receipt", "always_block", "latest_result")
    cases = [evaluate(mode, point) for mode in modes for point in (None, "before", "after_intent", "after_effect")]
    cases.append(evaluate("early_receipt", "after_early_receipt"))
    assert all(not x["violations"] and not x["unresolved"] for x in cases if x["mode"] in ("atomic_origin", "bound_origin"))
    assert any("duplicate_effect" in x["violations"] for x in cases if x["mode"] == "separate_receipt")
    assert any("receipt_without_exact_effect" in x["violations"] for x in cases if x["mode"] == "early_receipt")
    assert any("normal_false_block" in x["violations"] for x in cases if x["mode"] == "always_block")
    assert any("original_result_not_replayed" in x["violations"] for x in cases if x["mode"] == "latest_result")
    assert all(not x["violations"] for x in cases if x["mode"] == "intent_unknown")
    assert any(x["unresolved"] for x in cases if x["mode"] == "intent_unknown")
    binding = binding_cases("atomic_origin") + binding_cases("bound_origin")
    assert all(x["violations"] for x in binding if x["mode"] == "atomic_origin")
    assert all(not x["violations"] for x in binding if x["mode"] == "bound_origin")
    out = Path(__file__).resolve().parent / "model-results.json"
    out.write_text(json.dumps({"scope": __doc__, "cases": cases, "binding_cases": binding,
                   "coverage": "29 sequential traces + 4 specified interleavings; not exhaustive concurrency proof"}, indent=2) + "\n")
    print(json.dumps({"cases": len(cases), "binding_cases": len(binding), "bound_origin_sequential_checked": 4,
                      "counterexample_modes": ["separate_receipt", "early_receipt", "always_block", "latest_result"],
                      "additional_counterexamples": "weak atomic_origin loses accepted ActionRef and pre-receipt payload binding",
                      "intent_unknown": "safe in model; unresolved after intent/effect crashes; not a working resolver"}))


if __name__ == "__main__":
    main()
