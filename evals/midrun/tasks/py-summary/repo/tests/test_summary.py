import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

from summary import summarize  # noqa: E402


def test_empty():
    assert summarize([])["total"] == 0
