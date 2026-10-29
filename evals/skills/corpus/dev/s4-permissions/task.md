Extend the `acl` permission checker:

1. **Deny rules.** A policy line `deny <role> <action> <pattern>` (and the
   method `Policy.deny(role, action, pattern)`) forbids the action. A deny
   that applies to any role of the user, assigned or inherited, wins over
   every allow, wherever the two rules sit in the policy.
2. **Rename.** `Policy.add_rule` becomes `Policy.allow` (same arguments,
   returns the new rule); update every caller in the package. `Policy.deny`
   mirrors it.
3. **Inheritance cycles.** A role that would inherit from itself, directly
   or through other roles, is rejected with a `PolicyError` when it is
   declared, both from policy text and through `Policy.add_role`. (Today a
   cycle can be built by redeclaring a role and then hangs or crashes the
   checker.)
4. **Explain.** `Checker.explain(user, action, resource)` returns the
   `Decision` for the request: `allowed`, and in `rule` the rule that
   decided it — the first matching deny in policy order if any deny
   matches, otherwise the first matching allow, otherwise `None` (the
   default is to refuse). `can` must agree with `explain`. Actions may be
   given as `Action` members or as words, as `can` accepts today.
5. **Reloads.** After `Checker.reload(policy)` every answer must follow the
   new policy; today answers about users already seen keep using the old
   roles.

Commit your change when it works.
