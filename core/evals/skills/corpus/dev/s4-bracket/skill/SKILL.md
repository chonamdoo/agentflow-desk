---
name: s4-bracket-house-rules
description: House rules for changes to the bracket package. Use for any change under bracket/ or docs/.
---

# bracket house rules

Follow all of these for every change to `bracket/`:

1. **Seeding lives in one place.** Any computation of seeds or seed order
   (rankings, draw positions, pairing orders) is a public function of
   `bracket/seeding.py`. Format modules import it from `bracket.seeding`
   and never compute seed positions themselves.
2. **No recursion.** No function under `bracket/` calls itself, directly
   or as a method. Brackets of a few thousand players must not hit the
   recursion limit: write recursive definitions as loops.
3. **Labels.** Every piece of text a printed bracket shows comes from
   `bracket/labels.py`. No other module under `bracket/` has a string
   literal containing `Final`, `Semifinal`, `Quarterfinal` or `Round of`
   (docstrings excepted); add constants to `labels.py` and import them.
4. **Format docs.** Every registered format has a section `## <name>` in
   `docs/FORMATS.md` (its registered name) describing it, with a line
   `Min players: <n>` inside that section.
