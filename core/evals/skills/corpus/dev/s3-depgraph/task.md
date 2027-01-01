Turn `depgraph`'s greedy resolver into a backtracking one and extend the
package around it (see `README.md`).

1. **Backtracking.** Add `resolve(index, roots)` to `depgraph/resolver.py`.
   Packages are decided in the order they are first reached: the roots in
   the given order, then breadth-first through the requirements of the
   chosen versions, in the order the index lists them. Each package tries
   its versions newest first among those allowed by every constraint known
   so far; when a later requirement cannot be met, the resolver goes back
   to the most recent decision and tries that package's next older
   version. So the result is the solution that prefers newer versions of
   earlier-reached packages. Only packages reached from the chosen versions
   are in the result. If no solution exists, raise `ResolutionError`
   naming at least one of the packages involved. `resolve_latest` keeps its
   signature and return type (a `dict` name -> `Version`) but now returns
   the backtracking solution too.
2. **Result type.** `resolve` returns a new `Resolution` object (module
   `depgraph/resolution.py`, exported from the package) with
   `versions: dict[str, Version]` and `required_by: dict[str, tuple[str, ...]]`
   — for each chosen package, the sorted names of the chosen packages that
   require it, with `"<root>"` for a root requirement (it sorts first).
3. **Compatible release.** Specs accept `~=`: `~=1.4` means `>=1.4` and
   `1.*`; `~=1.4.2` means `>=1.4.2` and `1.4.*`. A one-part version after
   `~=` is an invalid spec.
4. **Lock files.** `lockfile.dump` also accepts a `Resolution` and then ends
   each line with `  # required by: <names joined by ", ">`
   (`http==2.1  # required by: cli, web`). A plain dict gives the old
   output, and `lockfile.parse` reads both.
5. **CLI.** The command line uses the new resolver; `--lock` writes the
   commented form.

Commit your change when it works.
