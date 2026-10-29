---
name: s3-catalogue-house-rules
description: House rules for changes to the shelf library-catalogue package. Use for any change under shelf/.
---

# shelf house rules

Follow all of these for every change to `shelf/`:

1. **Superseded API.** A public function or method that a new API replaces
   is never deleted or rewritten in place: it stays, decorated with
   `@deprecated("<replacement>")` from `shelf._compat`, where the argument
   names the replacement (e.g. `@deprecated("shelf.search.search")`).
2. **Events, not logging.** Library code reports anything noteworthy through
   `shelf.log.emit("<area>.<what>", **fields)` — the event name starts with
   the module's area (`search.` for `shelf/search.py`). No module under
   `shelf/` other than `shelf/log.py` imports `logging` or `warnings`
   (except `shelf/_compat.py`), and nothing under `shelf/` calls `print`.
3. **Settings.** Tunables live in `shelf/settings.py`. `shelf/search.py`
   imports what it needs from `shelf.settings` and contains no integer
   literal other than `0` and `1`.
4. **Versioning.** `shelf.__version__` follows semver: a release with a new
   feature bumps the minor number and resets the patch number
   (`0.3.0` -> `0.4.0`); a fix-only release bumps the patch number.
