Add a single-elimination format to `bracket`.

1. A new module `bracket/formats/single_elim.py` with
   `build(players) -> Bracket`, available as format `"single-elimination"`
   (so `bracket.formats.build("single-elimination", players)` and
   `python -m bracket.cli single-elimination ROSTER` work). The bracket's
   `format` is `"single-elimination"`. Fewer than 2 players raises
   `BracketError`.
2. Players are seeded with `bracket.seeding.seed`. The draw size is the
   smallest power of two that holds every player; the seeds above the
   number of players are byes (`bracket.model.BYE`).
3. Round 1 follows the standard seed order, so that the top seeds meet as
   late as possible: the order for a draw of 2 is `[1, 2]`, and the order
   for a draw of `2k` replaces each seed `s` of the order for `k` by
   `s, 2k + 1 - s`. Consecutive pairs of that order are the round-1
   matches (home, away), so a draw of 8 gives 1–8, 4–5, 2–7, 3–6. A bye
   match stays in round 1 with the player at home and `BYE` away.
4. Every later round has half as many matches; match `m` of round `r` is
   played by the winners of matches `2m - 1` (home) and `2m` (away) of
   round `r - 1`, written as `Feed(r - 1, ...)`, except that a slot fed by
   a round-1 bye match holds the player who got the bye.
5. `bracket.render.render_text` titles single-elimination rounds by what
   they are: the last round is `Final`, the one before `Semifinal`, the one
   before that `Quarterfinal`, and any earlier round `Round of N` (N is
   twice its number of matches). Round-robin brackets keep `Round 1`,
   `Round 2`, ...

Bye matches must keep getting no court in `bracket.schedule`. Commit your
change when it works.
