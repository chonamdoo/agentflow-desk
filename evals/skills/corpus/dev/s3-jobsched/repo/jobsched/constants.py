"""Shared constants of jobsched."""

DEFAULT_PRIORITY = 0
DEFAULT_RETRIES = 0
DEFAULT_ACTION = "noop"

STATE_PENDING = "pending"
STATE_OK = "ok"
STATE_FAILED = "failed"

# Order in which states are listed by report summaries.
STATES = (STATE_OK, STATE_FAILED, STATE_PENDING)

NAME_CHARS = "abcdefghijklmnopqrstuvwxyz0123456789-_."
