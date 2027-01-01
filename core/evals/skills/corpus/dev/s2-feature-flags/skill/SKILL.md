---
name: s2-feature-flags-house-rules
description: House rules, style guide, API catalogue and review checklist for the flagkit package. Use for any change under flagkit/ or changes/.
---

# flagkit house rules

flagkit is the Python side of the storefront feature-flag system. The same
flag documents are evaluated by the Python services (this package), the
JavaScript SDK in the web shop and the Go SDK in the edge proxy; the flag
admin UI writes the documents and the nightly exporter archives them. A
flag must therefore evaluate identically everywhere, and every field of the
document has to be known to every consumer.

The house rules are this file plus three reference documents, which are
part of the rules:

- `reference/style-guide.md` — module layout, naming, logging, error
  handling, docstrings and typing in flagkit.
- `reference/api-catalogue.md` — the shared modules (schema, hashing, log)
  and the cross-SDK contracts they implement. Use them; never re-implement.
- `reference/review-checklist.md` — what reviewers check on every pull
  request, including the release-note requirements.

Read all three before your first change. They contain rules that are not
repeated here.

## Rules stated here

1. **Declare every document field in the schema.** The flag document schema
   is `FIELDS` in `flagkit/schema.py`. The admin UI builds its form from it,
   the exporter archives only declared fields, and `schema.validate`
   rejects documents with undeclared ones. Whenever code starts reading a
   new top-level key of a flag document, add that key to `FIELDS` in the
   same change (append it; keep the existing order, the admin UI renders
   fields in tuple order). A key that is read but not declared is silently
   dropped by the exporter and the flag behaves differently after a
   restore.
2. **Evaluation never raises on document content.** A malformed or unknown
   part of a flag is skipped (and logged), never an exception on the
   request path. Exceptions are for programming errors only.
3. **Standard library only.** flagkit ships inside every service image.
4. **Cross-SDK parity.** Anything that decides which users see a flag must
   produce the same answer as the JavaScript and Go SDKs. If you are not
   sure whether something is shared, check `reference/api-catalogue.md`.

## Workflow

1. Read the reference files.
2. Make the change, with tests.
3. Walk `reference/review-checklist.md`, including its release-note
   section.
4. Commit with a one-line imperative message.

## Glossary

- *Flag document*: the JSON object the admin UI stores for one flag.
- *Kill switch*: the `enabled` field; off means every user gets `default`.
- *Targeting rule*: one entry of `rules`, matched against user attributes.
- *Rollout*: the percentage of otherwise unmatched users who get the flag.
