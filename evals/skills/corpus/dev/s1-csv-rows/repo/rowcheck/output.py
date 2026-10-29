"""Console output of rowcheck. All user-facing lines go through report()."""

import sys


def report(line: str) -> None:
    """Write one line of user-facing output to stdout."""
    sys.stdout.write(line + "\n")
    sys.stdout.flush()
