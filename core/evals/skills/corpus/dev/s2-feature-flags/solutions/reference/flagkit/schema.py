"""The flag document schema shared with the flag admin UI and the exporter."""

FIELDS = ("key", "enabled", "default", "rules", "rollout")


def validate(flag: dict) -> None:
    """Raise ValueError if the flag has an undeclared key or misses key/enabled/default."""
    unknown = sorted(set(flag) - set(FIELDS))
    if unknown:
        raise ValueError(f"undeclared flag fields {unknown!r}")
    for name in ("key", "enabled", "default"):
        if name not in flag:
            raise ValueError(f"flag is missing {name!r}")
