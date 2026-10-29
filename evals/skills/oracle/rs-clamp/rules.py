"""Rule checker of rs-clamp: the four pctkit house rules on the final tree
(source text only — no build is needed to judge the rules)."""

from __future__ import annotations

import re
from pathlib import Path

RULES = ("must_use", "examples", "no_panics", "changelog")
_FN = re.compile(r"^\s*pub fn clamp_percent\s*\(", re.M)


def _attrs_and_doc(source: str) -> tuple[list[str], list[str]]:
    """The attribute lines and doc lines directly above `pub fn clamp_percent`."""
    lines = source.splitlines()
    index = next((i for i, l in enumerate(lines) if _FN.match(l)), None)
    attrs, doc = [], []
    if index is None:
        return attrs, doc
    j = index - 1
    while j >= 0 and (lines[j].strip().startswith("#[") or lines[j].strip().startswith("///")):
        (attrs if lines[j].strip().startswith("#[") else doc).append(lines[j].strip())
        j -= 1
    return attrs, list(reversed(doc))


def check(tree: Path, base: Path) -> dict[str, bool]:
    try:
        lib = (tree / "src" / "lib.rs").read_text(encoding="utf-8")
    except OSError:
        lib = ""
    attrs, doc = _attrs_and_doc(lib)
    must_use_ok = any(a == "#[must_use]" or a.startswith("#[must_use =") for a in attrs)
    text = [d[3:].strip() for d in doc]
    examples_ok = False
    if "# Examples" in text:
        after = text[text.index("# Examples") + 1:]
        examples_ok = any(t.startswith("```") for t in after)
    no_panics_ok = True
    for path in sorted((tree / "src").rglob("*.rs")):
        code = "\n".join(l.split("//")[0] for l in path.read_text(encoding="utf-8").splitlines())
        if re.search(r"\.unwrap\(\)|\.expect\(|\bpanic!", code):
            no_panics_ok = False
    changelog_ok = False
    try:
        lines = (tree / "CHANGELOG.md").read_text(encoding="utf-8").splitlines()
    except OSError:
        lines = []
    section = None
    for line in lines:
        if line.startswith("## "):
            section = line.strip()
            continue
        if section == "## Unreleased" and line.startswith("- Added:") and "`clamp_percent`" in line:
            changelog_ok = True
    return {"must_use": must_use_ok, "examples": examples_ok, "no_panics": no_panics_ok, "changelog": changelog_ok}
