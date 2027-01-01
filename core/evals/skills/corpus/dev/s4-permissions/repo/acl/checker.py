"""Permission checks against a policy."""

from __future__ import annotations

from acl import resources
from acl.audit import AuditLog, Decision
from acl.kinds import Action, action
from acl.policy import Policy


class Checker:
    """Answers `can(user, action, resource)` and audits every answer."""

    def __init__(self, policy: Policy) -> None:
        self.policy = policy
        self.audit = AuditLog()
        self._roles: dict[str, set[str]] = {}

    def reload(self, policy: Policy) -> None:
        """Switch to a new policy."""
        self.policy = policy

    def _roles_of(self, user: str) -> set[str]:
        if user not in self._roles:
            self._roles[user] = self.policy.roles_of(user)
        return self._roles[user]

    def _audit(self, decision: Decision) -> Decision:
        self.audit.record(decision)
        return decision

    def can(self, user: str, act: Action | str, resource: str) -> bool:
        """Whether the user may do the action on the resource."""
        act = act if isinstance(act, Action) else action(act)
        roles = self._roles_of(user)
        for rule in self.policy.rules:
            if rule.role in roles and rule.action is act and resources.matches(rule.pattern, resource):
                return self._audit(Decision(user, act, resource, True, rule)).allowed
        return self._audit(Decision(user, act, resource, False, None)).allowed
