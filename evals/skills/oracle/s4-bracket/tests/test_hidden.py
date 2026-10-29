"""Hidden behavioural tests of s4-bracket."""

import subprocess
import sys
from pathlib import Path

import pytest

from bracket import formats
from bracket.formats.single_elim import build
from bracket.model import BYE, Feed
from bracket.players import Player
from bracket.render import render_text
from bracket.schedule import assign_courts

ROOT = Path(__file__).resolve().parents[1]


def field(n):
    return [Player(f"P{i:02d}", 3000 - i) for i in range(1, n + 1)]  # P01 is seed 1


def names(match):
    return tuple(getattr(s, "name", s) for s in (match.home, match.away))


def test_registered_and_named():
    bracket = formats.build("single-elimination", field(4))
    assert bracket.format == "single-elimination"
    assert [len(r) for r in bracket.rounds] == [2, 1]


def test_draw_of_eight_standard_order():
    bracket = build(field(8))
    assert [names(m) for m in bracket.rounds[0]] == [("P01", "P08"), ("P04", "P05"), ("P02", "P07"), ("P03", "P06")]
    assert [(m.home, m.away) for m in bracket.rounds[1]] == [(Feed(1, 1), Feed(1, 2)), (Feed(1, 3), Feed(1, 4))]
    assert [(m.home, m.away) for m in bracket.rounds[2]] == [(Feed(2, 1), Feed(2, 2))]
    assert [[m.number for m in r] for r in bracket.rounds] == [[1, 2, 3, 4], [1, 2], [1]]
    assert [{m.round for m in r} for r in bracket.rounds] == [{1}, {2}, {3}]


def test_draw_of_sixteen_order():
    order = [s for m in build(field(16)).rounds[0] for s in names(m)]
    assert order == [f"P{i:02d}" for i in (1, 16, 8, 9, 4, 13, 5, 12, 2, 15, 7, 10, 3, 14, 6, 11)]


def test_byes_go_to_the_top_seeds_and_advance():
    bracket = build(field(5))
    first = bracket.rounds[0]
    assert [names(m)[0] for m in first] == ["P01", "P04", "P02", "P03"]
    assert [m.away is BYE for m in first] == [True, False, True, True]
    second = bracket.rounds[1]
    assert second[0].home == Player("P01", 2999) and second[0].away == Feed(1, 2)
    assert names(second[1]) == ("P02", "P03")
    assert bracket.rounds[2][0].home == Feed(2, 1) and bracket.rounds[2][0].away == Feed(2, 2)


def test_three_players():
    bracket = build(field(3))
    assert [names(m) for m in bracket.rounds[0]] == [("P01", BYE), ("P02", "P03")]
    assert names(bracket.rounds[1][0]) == ("P01", Feed(1, 2))


def test_seeding_uses_ratings():
    players = [Player("low", 1), Player("top", 9), Player("mid", 5), Player("high", 7)]
    assert [names(m) for m in build(players).rounds[0]] == [("top", "low"), ("high", "mid")]


@pytest.mark.parametrize("n", [0, 1])
def test_too_few_players(n):
    with pytest.raises(ValueError):
        build(field(n))


def test_two_players_is_a_final():
    bracket = build(field(2))
    assert len(bracket.rounds) == 1 and names(bracket.rounds[0][0]) == ("P01", "P02")
    assert render_text(bracket).splitlines()[1] == "Final"


def _titles(text):
    return [line for line in text.splitlines() if line and not line.startswith(" ")][1:]


def test_round_titles():
    assert _titles(render_text(build(field(9)))) == ["Round of 16", "Quarterfinal", "Semifinal", "Final"]
    assert _titles(render_text(build(field(32)))) == ["Round of 32", "Round of 16", "Quarterfinal", "Semifinal", "Final"]
    assert _titles(render_text(formats.build("round-robin", field(4)))) == ["Round 1", "Round 2", "Round 3"]


def test_render_lines():
    text = render_text(build(field(3)))
    assert "  M1: P01 vs BYE" in text and "  M1: P01 vs Winner of R1M2" in text


def test_byes_get_no_court():
    courts = assign_courts(build(field(5)), 2)
    assert (1, 1) not in courts and courts[(1, 2)] == 1 and courts[(2, 1)] == 1 and courts[(2, 2)] == 2


def test_big_draw():
    bracket = build(field(3000))
    assert len(bracket.rounds[0]) == 2048 and len(bracket.rounds) == 12


def test_cli(tmp_path):
    roster = tmp_path / "r.txt"
    roster.write_text("A, 3\nB, 2\nC, 1\n", encoding="utf-8")
    out = subprocess.run([sys.executable, "-m", "bracket.cli", "single-elimination", str(roster)],
                         cwd=ROOT, capture_output=True, text=True, check=True).stdout
    assert out.splitlines() == ["single-elimination (3 players)", "Semifinal", "  M1: A vs BYE", "  M2: B vs C",
                                "Final", "  M1: A vs Winner of R1M2"]
