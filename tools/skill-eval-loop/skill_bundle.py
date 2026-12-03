from __future__ import annotations

import hashlib
import re
from dataclasses import dataclass
from pathlib import Path
from typing import Any

HEADING_RE = re.compile(r"^(#{1,6})\s+(.+?)\s*$")
MD_LINK_RE = re.compile(r"\[[^\]]+\]\(([^)]+)\)")
REF_PATH_RE = re.compile(r"(?:^|[\s`\"'(])(references/[A-Za-z0-9._/\-]+)")
KEBAB_SLUG_RE = re.compile(r"^[a-z0-9][a-z0-9-]{1,63}$")


@dataclass(frozen=True)
class SkillBundle:
    skill_dir: Path
    skill_md_path: Path
    raw_text: str
    byte_size: int
    line_count: int
    frontmatter: dict[str, Any]
    body: str
    headings: tuple[tuple[int, str], ...]
    referenced_paths: tuple[str, ...]
    bundle_sha256: str
    parse_errors: tuple[str, ...]

    @property
    def name(self) -> str:
        val = self.frontmatter.get("name")
        return val.strip() if isinstance(val, str) else ""

    @property
    def description(self) -> str:
        val = self.frontmatter.get("description")
        return val.strip() if isinstance(val, str) else ""

    @property
    def version(self) -> str:
        meta = self.frontmatter.get("metadata")
        if isinstance(meta, dict):
            ver = meta.get("version")
            if isinstance(ver, str) and ver.strip():
                return ver.strip()
        ver = self.frontmatter.get("version")
        if isinstance(ver, str) and ver.strip():
            return ver.strip()
        return self.skill_dir.name

    @property
    def license_name(self) -> str:
        val = self.frontmatter.get("license")
        return val.strip() if isinstance(val, str) else ""


def _unquote_yaml_scalar(raw: str) -> str:
    value = raw.strip()
    if len(value) >= 2 and value[0] == value[-1] and value[0] in ("'", '"'):
        inner = value[1:-1]
        if value[0] == '"':
            inner = inner.replace('\\"', '"').replace("\\n", "\n").replace("\\\\", "\\")
        return inner
    return value


def parse_frontmatter(text: str) -> tuple[dict[str, Any], str, list[str]]:
    errors: list[str] = []
    normalized = text.replace("\r\n", "\n")
    lines = normalized.split("\n")
    if not lines or lines[0].strip() != "---":
        return ({}, normalized, ["missing_frontmatter_opening_delimiter"])

    closing_idx: int | None = None
    for idx in range(1, len(lines)):
        if lines[idx].strip() == "---":
            closing_idx = idx
            break

    if closing_idx is None:
        return ({}, normalized, ["missing_frontmatter_closing_delimiter"])

    fm_lines = lines[1:closing_idx]
    body = "\n".join(lines[closing_idx + 1 :]).lstrip("\n")
    data: dict[str, Any] = {}
    current_section: str | None = None
    idx = 0
    while idx < len(fm_lines):
        line = fm_lines[idx]
        if not line.strip():
            idx += 1
            continue
        indent = len(line) - len(line.lstrip(" "))
        stripped = line.strip()
        if ":" not in stripped:
            errors.append(f"malformed_frontmatter_line:{idx + 2}")
            idx += 1
            continue

        key, raw_val = stripped.split(":", 1)
        key = key.strip()
        raw_val = raw_val.strip()

        if indent == 0:
            if raw_val == "":
                data[key] = {}
                current_section = key
                idx += 1
                continue
            current_section = None
            if raw_val in ("|", ">", "|-", ">-"):
                block_lines: list[str] = []
                idx += 1
                while idx < len(fm_lines):
                    nxt = fm_lines[idx]
                    if nxt.strip() and (len(nxt) - len(nxt.lstrip(" "))) == 0:
                        break
                    block_lines.append(nxt.strip())
                    idx += 1
                joiner = "\n" if raw_val.startswith("|") else " "
                data[key] = joiner.join(item for item in block_lines if item).strip()
                continue
            data[key] = _unquote_yaml_scalar(raw_val)
            idx += 1
            continue

        if current_section is None or not isinstance(data.get(current_section), dict):
            errors.append(f"unexpected_indentation_line:{idx + 2}")
            idx += 1
            continue
        data[current_section][key] = _unquote_yaml_scalar(raw_val)
        idx += 1

    return (data, body, errors)


def extract_headings(body: str) -> tuple[tuple[int, str], ...]:
    headings: list[tuple[int, str]] = []
    in_fence = False
    for line in body.splitlines():
        stripped = line.strip()
        if stripped.startswith("```"):
            in_fence = not in_fence
            continue
        if in_fence:
            continue
        match = HEADING_RE.match(line)
        if match:
            headings.append((len(match.group(1)), match.group(2).strip()))
    return tuple(headings)


def extract_local_references(body: str) -> tuple[str, ...]:
    found: list[str] = []
    seen: set[str] = set()
    for match in MD_LINK_RE.finditer(body):
        target = match.group(1).strip().split("#", 1)[0]
        if not target or target.startswith(("http://", "https://", "mailto:", "/")):
            continue
        if target not in seen:
            seen.add(target)
            found.append(target)
    for match in REF_PATH_RE.finditer(body):
        target = match.group(1).strip().rstrip(".,:;)")
        if "*" in target or "<" in target or ">" in target:
            continue
        if target not in seen:
            seen.add(target)
            found.append(target)
    return tuple(found)


def compute_bundle_sha256(skill_dir: Path) -> str:
    hasher = hashlib.sha256()
    files = sorted(
        path
        for path in skill_dir.rglob("*")
        if path.is_file() and ".git" not in path.parts and "__pycache__" not in path.parts
    )
    for path in files:
        rel = path.relative_to(skill_dir).as_posix()
        file_digest = hashlib.sha256(path.read_bytes()).hexdigest()
        hasher.update(f"{rel}\0{file_digest}\n".encode("utf-8"))
    return hasher.hexdigest()


def resolve_skill_md_path(skill_path: Path) -> Path:
    resolved = skill_path.resolve()
    if resolved.is_dir():
        candidate = resolved / "SKILL.md"
        if not candidate.is_file():
            raise FileNotFoundError(f"SKILL.md not found in directory: {resolved}")
        return candidate
    if not resolved.is_file():
        raise FileNotFoundError(f"Skill file not found: {resolved}")
    return resolved


def load_skill_bundle(skill_path: Path) -> SkillBundle:
    skill_md_path = resolve_skill_md_path(skill_path)
    skill_dir = skill_md_path.parent
    raw_bytes = skill_md_path.read_bytes()
    raw_text = raw_bytes.decode("utf-8")
    frontmatter, body, parse_errors = parse_frontmatter(raw_text)
    headings = extract_headings(body)
    referenced_paths = extract_local_references(body)
    bundle_sha256 = compute_bundle_sha256(skill_dir)
    return SkillBundle(
        skill_dir=skill_dir,
        skill_md_path=skill_md_path,
        raw_text=raw_text,
        byte_size=len(raw_bytes),
        line_count=len(raw_text.splitlines()),
        frontmatter=frontmatter,
        body=body,
        headings=headings,
        referenced_paths=referenced_paths,
        bundle_sha256=bundle_sha256,
        parse_errors=tuple(parse_errors),
    )
