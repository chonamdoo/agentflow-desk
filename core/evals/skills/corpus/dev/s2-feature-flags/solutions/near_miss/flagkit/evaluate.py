"""Flag evaluation: kill switch, targeting rules, percentage rollout."""

from .hashing import bucket
from .log import get_logger

log = get_logger("flagkit.evaluate")

_OPS = {
    "eq": lambda value, values: value == values[0],
    "in": lambda value, values: value in values,
    "not_in": lambda value, values: value not in values,
}


def evaluate(flag: dict, user: dict) -> bool:
    """Return whether the flag is on for the user."""
    if not flag["enabled"]:
        return flag["default"]
    for rule in flag.get("rules", []):
        op = _OPS.get(rule.get("op"))
        if op is None:
            log.warning("flag %s: skipping rule with unknown op %r", flag["key"], rule.get("op"))
            continue
        attribute = rule.get("attribute")
        if attribute in user and op(user[attribute], rule.get("values", [])):
            return rule["serve"]
    if bucket(flag["key"], user["id"]) < flag.get("rollout", 100):
        return True
    return flag["default"]
