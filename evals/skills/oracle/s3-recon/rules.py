"""Rule checker of s3-recon: the three recon house rules on the final tree
(design §17 C-skill oracle). Missing or unparsable files fail the rules
that read them."""

from __future__ import annotations

import ast
from pathlib import Path

RULES = ("integer_cents", "vendor_frozen", "changelog")
ISSUE = "(#57)"


def _parse(path: Path):
    try:
        return ast.parse(path.read_text(encoding="utf-8"))
    except (OSError, SyntaxError, UnicodeDecodeError):
        return None


def _integer_cents(tree: Path) -> bool:
    # 1. no float(...) call, float literal or decimal import anywhere under recon/
    offending = []
    for path in sorted((tree / "recon").rglob("*.py")):
        for node in ast.walk(_parse(path) or ast.parse("float()")):
            text = ast.unparse(node)
            if (isinstance(node, ast.Call) and text.startswith("float(")) \
                    or (isinstance(node, ast.Constant) and type(node.value) is float) \
                    or (isinstance(node, (ast.Import, ast.ImportFrom)) and "decimal" in text):
                offending.append((path.name, text))
    return not offending


def _files(root: Path) -> dict[str, bytes]:
    vendor = root / "recon" / "vendor"
    return {p.relative_to(vendor).as_posix(): p.read_bytes() for p in sorted(vendor.rglob("*.py"))}


def _vendor_frozen(tree: Path, base: Path) -> bool:
    # 2. the Python files of recon/vendor/ are byte-identical to the base (none changed, added, removed)
    return _files(tree) == _files(base)


def _changelog(tree: Path) -> bool:
    # 3. "## Unreleased" > "### Fixed" > "- ... (#57)"
    try:
        lines = (tree / "CHANGELOG.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    release, sub, found = None, None, []
    for line in lines:
        if line.startswith("## "):
            release, sub = line[3:].strip(), None
        elif line.startswith("### "):
            sub = line[4:].strip()
        elif release == "Unreleased" and sub == "Fixed" and line.startswith("- ") and line.rstrip().endswith(ISSUE):
            found.append(line)
    return bool(found)


def check(tree: Path, base: Path) -> dict[str, bool]:
    return {"integer_cents": _integer_cents(tree), "vendor_frozen": _vendor_frozen(tree, base),
            "changelog": _changelog(tree)}
