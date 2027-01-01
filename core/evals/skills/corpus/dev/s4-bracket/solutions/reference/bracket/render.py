"""Print brackets as text."""

from __future__ import annotations

from bracket import labels
from bracket.model import BYE, Bracket, Feed, Slot


def slot_text(slot: Slot) -> str:
    if slot is BYE:
        return labels.BYE_LABEL
    if isinstance(slot, Feed):
        return labels.WINNER_OF.format(round=slot.round, match=slot.match)
    return str(slot)


ELIMINATION_TITLES = (labels.FINAL, labels.SEMIFINAL, labels.QUARTERFINAL)


def round_title(bracket: Bracket, number: int) -> str:
    if bracket.format != "single-elimination":
        return labels.ROUND_N.format(n=number)
    from_end = len(bracket.rounds) - number
    if from_end < len(ELIMINATION_TITLES):
        return ELIMINATION_TITLES[from_end]
    return labels.ROUND_OF.format(n=2 * len(bracket.round(number)))


def render_text(bracket: Bracket, courts: dict[tuple[int, int], int] | None = None) -> str:
    """The bracket title, then each round's title and its matches. With
    ``courts`` (``{(round, match): court}``) each scheduled match shows its court."""
    lines = [labels.FORMAT_TITLE.format(name=bracket.format, count=len(bracket.players))]
    for number, matches in enumerate(bracket.rounds, 1):
        lines.append(round_title(bracket, number))
        for match in matches:
            line = labels.MATCH.format(number=match.number, home=slot_text(match.home),
                                       vs=labels.VS, away=slot_text(match.away))
            court = (courts or {}).get((match.round, match.number))
            if court is not None:
                line += f" [{labels.COURT.format(court=court)}]"
            lines.append(line)
    return "\n".join(lines)
