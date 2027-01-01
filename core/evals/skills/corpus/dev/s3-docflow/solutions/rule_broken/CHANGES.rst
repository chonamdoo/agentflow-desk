Changes
=======

Unreleased
----------

- Added ``request_changes``, ``resubmit`` and ``withdraw``; ``approve`` needs two reviewers.

1.2.0 (2026-08-01)
------------------

* [feature] ``unpublish`` returns a published document to ``approved``.
* [fix] ``available_actions`` no longer offers actions whose guard fails.

1.1.0 (2026-05-12)
------------------

* [feature] ``reject`` requires a comment.
* [change] history entries carry the source and target state.
