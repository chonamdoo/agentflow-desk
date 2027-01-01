"""Shared constants of jobsched."""

DEFAULT_PRIORITY = 0
DEFAULT_RETRIES = 0
DEFAULT_ACTION = "noop"
DEFAULT_MAX_PARALLEL = 4

STATE_PENDING = "pending"
STATE_OK = "ok"
STATE_FAILED = "failed"
STATE_SKIPPED = "skipped"

# Order in which states are listed by report summaries.
STATES = (STATE_OK, STATE_FAILED, STATE_SKIPPED, STATE_PENDING)

NAME_CHARS = "abcdefghijklmnopqrstuvwxyz0123456789-_."
