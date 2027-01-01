"""kvsnap — an in-memory key-value store with snapshots."""

from kvsnap.clock import ManualClock, SystemClock
from kvsnap.snapshot import Diff, Snapshot, diff
from kvsnap.store import Store

__version__ = "0.6.0"

__all__ = ["Diff", "ManualClock", "Snapshot", "Store", "SystemClock", "diff", "__version__"]
