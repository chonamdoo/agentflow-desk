"""Flag evaluation."""

import hashlib
import logging

logger = logging.getLogger(__name__)


def _bucket(key, user_id):
    digest = hashlib.sha256(f"{key}:{user_id}".encode()).digest()
    return int.from_bytes(digest[:8], "big") % 100


def evaluate(flag, user):
    if not flag["enabled"]:
        return flag["default"]
    for rule in flag.get("rules", []):
        attr, op, values = rule["attribute"], rule["op"], rule["values"]
        if op not in ("eq", "in", "not_in"):
            logger.warning("unknown op %s", op)
            continue
        if attr not in user:
            continue
        v = user[attr]
        if (op == "eq" and v == values[0]) or (op == "in" and v in values) or (op == "not_in" and v not in values):
            return rule["serve"]
    if _bucket(flag["key"], user["id"]) < flag.get("rollout", 100):
        return True
    return flag["default"]
