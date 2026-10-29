# acl

Role-based permission checks for the document store.

    from acl.policy import parse_policy
    from acl.checker import Checker
    checker = Checker(parse_policy(text))
    checker.can("alice", "write", "projects/apollo/docs/plan")

The policy format is described in `docs/POLICY.md`. Every decision the
checker makes is recorded in its `AuditLog` (`checker.audit.entries`).

Run the tests with `python -m pytest`.
