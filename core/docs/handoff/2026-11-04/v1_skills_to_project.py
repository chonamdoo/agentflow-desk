"""Copy v1 agent-flow skills (with their `requires:` closure) into a test repo's
v2 project tier `.agent-flow/project-skills/<name>/`, and write each skill's
v2 `manifest.yaml` with `requires_skills` taken from the v1 frontmatter.

The skill bytes are copied unchanged (SKILL.md keeps its v1 frontmatter).
Nothing is attached; attaching is a separate, explicit step.

usage: python3 v1_skills_to_project.py <v1 repo> <test repo> <seed skill>...
prints one JSON line: {"skills": [...], "closure_from": {...}, "bytes": {...}}
"""

from __future__ import annotations

import json
import re
import shutil
import sys
from pathlib import Path

FRONT = re.compile(r"^---\n(.*?)\n---\n", re.S)
REQUIRES = re.compile(r"^requires:\s*\[(.*?)\]\s*$", re.M)


def requires(skill_md: Path) -> list[str]:
    m = FRONT.match(skill_md.read_text(encoding="utf-8"))
    if not m:
        return []
    r = REQUIRES.search(m.group(1))
    return [x.strip() for x in r.group(1).split(",") if x.strip()] if r else []


def main(argv: list[str]) -> int:
    if len(argv) < 3:
        print(__doc__.strip().splitlines()[-2], file=sys.stderr)
        return 2
    v1, repo, seeds = Path(argv[0]) / "skills", Path(argv[1]), argv[2:]
    order: list[str] = []
    origin: dict[str, str] = {}
    queue = [(s, "seed") for s in seeds]
    while queue:
        name, why = queue.pop(0)
        if name in order:
            continue
        if not (v1 / name / "SKILL.md").is_file():
            print(f"missing v1 skill: {name} (required by {why})", file=sys.stderr)
            return 2
        order.append(name)
        origin[name] = why
        queue += [(r, name) for r in requires(v1 / name / "SKILL.md")]
    dest_root = repo / ".agent-flow" / "project-skills"
    sizes = {}
    for name in order:
        dest = dest_root / name
        if dest.exists():
            shutil.rmtree(dest)
        shutil.copytree(v1 / name, dest)
        req = requires(dest / "SKILL.md")
        (dest / "manifest.yaml").write_text(
            "name: " + name + "\n" + ("requires_skills: [" + ", ".join(req) + "]\n" if req else ""),
            encoding="utf-8")
        sizes[name] = {"skill_md": (dest / "SKILL.md").stat().st_size,
                       "tree": sum(p.stat().st_size for p in dest.rglob("*") if p.is_file())}
    print(json.dumps({"skills": order, "closure_from": origin, "bytes": sizes}, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))
