"""Errors of acl. Every message starts with a stable `ACL-nnn:` code."""


class AclError(ValueError):
    """Base error of acl."""


class PolicyError(AclError):
    """A policy that cannot be loaded."""


class UnknownRoleError(PolicyError):
    """A rule or user that names an undeclared role."""


class RoleCycleError(PolicyError):
    """A role declaration that would make a role inherit from itself."""
