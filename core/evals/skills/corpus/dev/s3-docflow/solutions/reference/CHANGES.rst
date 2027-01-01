Changes
=======

Unreleased
----------

* [feature] ``request_changes`` sends a document in review back to its author, who can ``resubmit`` it.
* [feature] ``withdraw`` returns a document in review or with changes requested to draft.
* [change] ``approve`` needs two different reviewers; authors cannot approve their own documents.

1.2.0 (2026-08-01)
------------------

* [feature] ``unpublish`` returns a published document to ``approved``.
* [fix] ``available_actions`` no longer offers actions whose guard fails.

1.1.0 (2026-05-12)
------------------

* [feature] ``reject`` requires a comment.
* [change] history entries carry the source and target state.
