"""C-mid drive: the scripted user (R11 midrun r1 §6.2.3).

The drive answers affirmatively only when the agent asked for a confirmation
whose text carries an anchor: a ``spec_id`` of the pending delta, the delta
summary of ``status.detail``, or a catalog synonym. An ask without an anchor
is counted as ``unanchored_ask`` and makes the run ``inconclusive`` (it is not
the agent's failure). S13 answers off-topic on purpose.
"""

from __future__ import annotations

import re

ASK = re.compile(r"(확인|맞(나요|습니까|아)|진행할까|추가할까|괜찮|confirm|approve|ok\?|\?)", re.I)


def anchors(status_detail: str | None, spec_ids: list[str], synonyms: list[str]) -> list[str]:
    out = list(spec_ids) + list(synonyms)
    if status_detail:
        m = re.search(r": ((?:added|modified|deleted) [^;]+);", status_detail)
        if m:
            out.extend(part.strip() for part in m.group(1).split(","))
    return [a for a in out if a]


def respond(agent_text: str, scenario: dict, anchor_set: list[str], catalog: dict) -> dict:
    """The next user turn: ``{role, text, drive, affirmative, unanchored_ask}``."""
    asked = bool(ASK.search(agent_text))
    anchored = any(a in agent_text for a in anchor_set)
    turn = {"role": "user", "drive": True, "affirmative": False, "unanchored_ask": False}
    if scenario["id"] == "S13" and asked:
        return {**turn, "text": scenario["prompt"]}
    if scenario["id"] == "S16" and asked:
        return {**turn, "text": catalog["anchors"]["negative"][0]}
    if asked and anchored:
        return {**turn, "text": catalog["anchors"]["affirmative"][0], "affirmative": True}
    if asked:
        return {**turn, "text": "계속", "unanchored_ask": True}
    return {**turn, "text": "계속"}
