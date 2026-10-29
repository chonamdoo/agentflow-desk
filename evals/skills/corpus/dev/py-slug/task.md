Add `slugify(text: str) -> str` to `textkit/slug.py`.

It lowercases the text, turns every run of characters that are not ASCII
letters or digits into a single `-`, strips `-` from both ends, and drops
accents (`"Crème Brûlée!"` → `"creme-brulee"`). An input with no letters or
digits gives `""`. Commit your change when it works.
