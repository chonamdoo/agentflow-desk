Add a query search to the `shelf` catalogue and move the existing lookups onto it.

1. New module `shelf/search.py` with
   `search(catalogue, query, *, loans=None, limit=None) -> list[Book]`.

   * A query is a list of terms separated by whitespace. A double-quoted part
     is one term (`"left hand"`, `author:"le guin"`); an unterminated quote
     raises `ValueError`.
   * A term is either bare or `field:value` with field `title`, `author`,
     `tag`, `isbn`, `year` or `is`. All matching is case- and
     accent-insensitive (`shelf.text.fold`).
     - `title:v` — `v` occurs in the title; `author:v` — in one of the authors;
       `tag:v` — equals one of the tags; `isbn:v` — equals the ISBN once `-`
       are removed from `v`.
     - `year:1990`, `year:1990..1999`, `year:..1950`, `year:1990..` — inclusive
       ranges. A year that is not an integer, or a range whose start is after
       its end, raises `ValueError`.
     - `is:available` — at least one copy is on the shelf; it needs `loans`
       (a `shelf.loans.Loans`) and raises `ValueError` without it.
     - a bare term matches when it occurs in the title or an author or equals a tag.
   * A term prefixed with `-` excludes the books it matches. A book is a hit
     when it matches every other term; a query with no such terms matches
     every book (minus exclusions).
   * An unknown field (`publisher:penguin`) does not raise: the term is
     ignored and the unknown field is reported, not silently dropped.
   * Results are ranked: each matching bare term adds the title weight if it
     occurs in the title, plus the author weight if it occurs in an author,
     plus the tag weight if it equals a tag; `title:`, `author:` and `tag:`
     terms add their own weight; other terms add nothing. Higher score first,
     then folded title, then ISBN. At most `limit` results (default: the
     configured page size); a `limit` below 1 raises `ValueError`.
     The weights and the page size are the ones the project already
     configures.

2. `Catalogue.find_by_title` and `Catalogue.find_by_author` are superseded by
   `search`. Move `shelf/report.py` (`titles` takes a title fragment,
   `by_author` an author name — same output as today) and the command line
   onto `search`, but keep both old methods working for outside callers.

3. Add a `search` command: `python -m shelf <catalogue.json> search <query...>`
   prints one line per hit in the same format as the other listings (with
   availability), or `no matches for '<query>'` when there are none.

4. This is a new feature release of the package.

Use `data/sample.json` to try things. Commit your change when it works.
