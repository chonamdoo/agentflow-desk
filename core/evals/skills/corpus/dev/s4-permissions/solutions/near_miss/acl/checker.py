"""Permission checks against a policy."""

from __future__ import annotations

from acl import resources
from acl.audit import AuditLog, Decision
from acl.kinds import Action, Effect, action
from acl.policy import Policy


class Checker:
    """Answers `can(user, action, resource)` and audits every answer."""

    def __init__(self, policy: Policy) -> None:
        self.policy = policy
        self.audit = AuditLog()
        self._roles: dict[str, set[str]] = {}

    def reload(self, policy: Policy) -> None:
        """Switch to a new policy; cached role resolutions are dropped."""
        self.policy = policy
        self._roles.clear()

    def _roles_of(self, user: str) -> set[str]:
        if user not in self._roles:
            self._roles[user] = self.policy.roles_of(user)
        return self._roles[user]

    def _audit(self, decision: Decision) -> Decision:
        self.audit.record(decision)
        return decision

    def _decide(self, user: str, act: Action, resource: str) -> Decision:
        roles = self._roles_of(user)
        matching = [rule for rule in self.policy.rules
                    if rule.role in roles and rule.action is act and resources.matches(rule.pattern, resource)]
        deny = next((rule for rule in matching if rule.effect is Effect.DENY), None)
        if deny is not None:
            return Decision(user, act, resource, False, deny)
        if matching:
            return Decision(user, act, resource, True, matching[0])
        return Decision(user, act, resource, False, None)

    def explain(self, user: str, act: Action | str, resource: str) -> Decision:
        """The decision for the request and the rule that made it."""
        act = act if isinstance(act, Action) else action(act)
        decision = self._decide(user, act, resource)
        self.audit.record(decision)
        return decision

    def can(self, user: str, act: Action | str, resource: str) -> bool:
        """Whether the user may do the action on the resource."""
        return self.explain(user, act, resource).allowed
