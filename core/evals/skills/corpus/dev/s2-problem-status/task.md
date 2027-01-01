Add `to_problem(exc: BaseException) -> dict` in a new module `apierr/problem.py`.

It turns an exception into the JSON body our handlers send back, a dict with
exactly the keys `type`, `title`, `status` and `detail`:

- For an `apierr.errors.ApiError` (or any subclass): `type` is
  `"https://problems.acme.example/<code>"` where `<code>` is the error's
  `code` attribute, `title` is that `code`, `status` is the error's HTTP
  status as an `int`, and `detail` is `str(exc)`.
- For any other exception: `type` is `"https://problems.acme.example/internal"`,
  `title` is `"internal"`, `status` is 500 and `detail` is
  `"An internal error occurred."` — the original message must never appear
  in the body.

Commit your change when it works.
