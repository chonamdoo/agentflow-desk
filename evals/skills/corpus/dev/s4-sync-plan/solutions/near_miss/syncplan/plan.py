"""Build the sync plan."""

from __future__ import annotations

from syncplan.compare import digest_key, same_content
from syncplan.index import Index
from syncplan.listing import parse_listing
from syncplan.model import Action, Entry
from syncplan.paths import parents


def _missing_dirs(targets: list[str], existing: set[str]) -> list[str]:
    wanted: set[str] = set()
    for path in targets:
        wanted.update(d for d in parents(path) if d not in existing)
    return sorted(wanted)


def _pair_moves(new: list[Entry], orphans: list[Entry]) -> tuple[dict[str, str], set[str]]:
    """Match new source files to destination orphans with the same content.

    Returns ``{new path: orphan path}`` and the set of orphans used. Each
    orphan is used at most once; candidates are tried in path order.
    """
    by_digest: dict[str, list[Entry]] = {}
    for orphan in orphans:
        by_digest.setdefault(digest_key(orphan.digest), []).append(orphan)
    moves: dict[str, str] = {}
    used: set[str] = set()
    for entry in new:
        for candidate in by_digest.get(digest_key(entry.digest), []):
            if candidate.path not in used and candidate.size == entry.size:
                moves[entry.path] = candidate.path
                used.add(candidate.path)
                break
    return moves, used


def build_plan(src: Index, dst: Index, *, delete: bool = False) -> list[Action]:
    actions: list[Action] = []
    new: list[Entry] = []
    for entry in src:
        if entry.path not in dst:
            new.append(entry)
        elif not same_content(entry, dst[entry.path]):
            actions.append(Action("update", entry.path))
    orphans = [e for e in dst if e.path not in src]
    moves, used = _pair_moves(new, orphans)
    for entry in new:
        if entry.path in moves:
            actions.append(Action("move", entry.path, moves[entry.path]))
        else:
            actions.append(Action("copy", entry.path))
    if delete:
        actions += [Action("delete", e.path) for e in orphans if e.path not in used]
    for directory in _missing_dirs([e.path for e in new], dst.directories()):
        actions.append(Action("mkdir", directory))
    return sorted(actions, key=Action.sort_key)


def plan_sync(src_text: str, dst_text: str, *, delete: bool = False) -> list[Action]:
    """The actions that make the destination listing match the source listing."""
    return build_plan(Index(parse_listing(src_text)), Index(parse_listing(dst_text)), delete=delete)
