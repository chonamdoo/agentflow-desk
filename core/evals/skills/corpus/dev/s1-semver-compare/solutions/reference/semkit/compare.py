"""Version comparison."""

import re
import warnings

from semkit.order import EQUAL, GREATER, LESS

_NUM = r"(?:0|[1-9]\d*)"
_IDENT = r"(?:0|[1-9]\d*|\d*[A-Za-z-][0-9A-Za-z-]*)"
_SEMVER = re.compile(rf"^({_NUM})\.({_NUM})\.({_NUM})(?:-({_IDENT}(?:\.{_IDENT})*))?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?$")


def _key(version: str):
    match = _SEMVER.match(version)
    if match is None:
        raise ValueError(f"not a semantic version: {version!r}")
    core = tuple(int(match.group(i)) for i in (1, 2, 3))
    pre = match.group(4)
    if pre is None:
        return core, (1,)
    idents = tuple((0, int(p), "") if p.isdigit() else (1, 0, p) for p in pre.split("."))
    return core, (0, idents)


def _sign(left, right) -> int:
    if left < right:
        return LESS
    if left > right:
        return GREATER
    return EQUAL


def compare(a: str, b: str) -> int:
    """Compare two semantic versions by SemVer 2.0.0 precedence."""
    return _sign(_key(a), _key(b))


def cmp_versions(a: str, b: str) -> int:
    """Deprecated: use compare()."""
    warnings.warn("cmp_versions is deprecated; use compare", DeprecationWarning, stacklevel=2)
    return compare(a, b)
