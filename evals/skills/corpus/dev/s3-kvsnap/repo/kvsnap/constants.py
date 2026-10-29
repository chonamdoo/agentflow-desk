"""Defaults of kvsnap."""

DEFAULT_MAX_SNAPSHOTS = 16
KEY_FORBIDDEN = {chr(c) for c in range(32)} | {chr(127)}
