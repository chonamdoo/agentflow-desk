import argparse
from contextlib import ExitStack
import fnmatch
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import stat
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_LEDGER = Path.home() / ".agentflow-evidence" / "reclaim"
DEFAULT_TRASH = Path.home() / ".Trash"
DEFAULT_TMP_ROOTS = ("/private/tmp",)
PR_LIMIT = 5000
ALIASES = (("/tmp", "/private/tmp"), ("/var", "/private/var"))
PROTECTED_PART = ".codex-attachments"
PROTECTED_PAIR = ("server-rs", "target")
EVIDENCE_GLOBS = ("*.log", "*.jsonl", "*receipt*", "*evidence*")
SECRET_GLOBS = (".env*", "local.properties", "*.pem", "*.key", "*.p12", "*.keystore")
EVIDENCE_SKIP_DIRS = {"target", "node_modules", ".build", "build", ".gradle", "dist", ".git"}
EVIDENCE_CAP_BYTES = 200 * 1024 * 1024
PR_FIELDS = "number,state,headRefName,headRefOid,mergeCommit,closingIssuesReferences,title,isCrossRepository"


class ProbeError(RuntimeError):
    pass


def git(args, cwd, check=True):
    done = subprocess.run(["git", *args], cwd=cwd, capture_output=True)
    if check and done.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)}: {done.stderr.decode(errors='replace').strip()}")
    return done


def canon(path):
    text = os.path.normpath(str(path))
    for short, full in ALIASES:
        if text == short or text.startswith(short + "/"):
            text = full + text[len(short):]
    return text


def real(path):
    return canon(os.path.realpath(str(path)))


def under(child, parent):
    return child == parent or child.startswith(parent.rstrip("/") + "/")


def worktrees(repo):
    out = git(["worktree", "list", "--porcelain", "-z"], repo).stdout.decode()
    items, cur = [], {}
    for field in out.split("\0"):
        if not field:
            if cur:
                items.append(cur)
            cur = {}
            continue
        key, _, value = field.partition(" ")
        if key == "worktree":
            cur["path"] = value
        elif key == "HEAD":
            cur["head"] = value
        elif key == "branch":
            cur["branch"] = value.removeprefix("refs/heads/")
        elif key in ("detached", "locked", "prunable", "bare"):
            cur[key] = value or True
    if cur:
        items.append(cur)
    return items


def gh_prs(repo):
    out = subprocess.run(
        ["gh", "pr", "list", "--state", "all", "--limit", str(PR_LIMIT), "--json", PR_FIELDS],
        cwd=repo, capture_output=True, text=True, check=True,
    ).stdout
    return json.loads(out)


def gh_issue_state(repo):
    def state(number):
        done = subprocess.run(["gh", "issue", "view", str(number), "--json", "state"],
                              cwd=repo, capture_output=True, text=True)
        return json.loads(done.stdout)["state"] if done.returncode == 0 else "UNKNOWN"

    return state


def open_file_names(output, pinned_fds):
    if b"\0" not in output:
        raise ProbeError("lsof field format")
    own_pid = str(os.getpid()).encode()
    excluded = {str(fd).encode() for fd in pinned_fds}
    own = False
    pinned = False
    names = []
    for field in output.split(b"\0"):
        field = field.lstrip(b"\n")
        if field.startswith(b"p"):
            own = field[1:] == own_pid
            pinned = False
        elif field.startswith(b"f"):
            pinned = own and field[1:] in excluded
        elif field.startswith(b"n/") and not pinned:
            names.append(os.fsdecode(field[1:]))
    return names


def probe_processes(pinned_fds=()):
    done = subprocess.run(["lsof", "-n", "-F0pfn"], capture_output=True)
    if done.returncode != 0 or not done.stdout:
        raise ProbeError(f"lsof rc={done.returncode}")
    names = open_file_names(done.stdout, pinned_fds)
    done = subprocess.run(["ps", "-axww", "-o", "command="], capture_output=True, text=True)
    if done.returncode != 0 or not done.stdout:
        raise ProbeError(f"ps rc={done.returncode}")
    for line in done.stdout.splitlines():
        names.extend(command_paths(line))
    return names


def command_paths(line):
    try:
        tokens = shlex.split(line)
    except ValueError:
        tokens = line.split()
    return [piece for token in tokens for piece in token.split("=") if piece.startswith("/")]


def in_use(path, names):
    target = real(path)
    raw = canon(path)
    return any(under(canon(n), target) or under(canon(n), raw) for n in names)


def protected(path):
    parts = Path(real(path)).parts
    if PROTECTED_PART in parts:
        return True
    return any(parts[i:i + 2] == PROTECTED_PAIR for i in range(len(parts) - 1))


def size_kb(path):
    done = subprocess.run(["du", "-sk", str(path)], capture_output=True, text=True)
    try:
        return int(done.stdout.split()[0])
    except (IndexError, ValueError):
        return 0


def free_kb(path):
    return shutil.disk_usage(path).free // 1024


def index_prs(prs, limit):
    if len(prs) >= limit:
        raise RuntimeError(f"gh pr list returned {len(prs)} rows, limit {limit}: refusing a truncated list")
    by_branch = {}
    for pr in prs:
        if pr.get("isCrossRepository"):
            continue
        by_branch.setdefault(pr["headRefName"], []).append(pr)
    for items in by_branch.values():
        items.sort(key=lambda p: p["number"], reverse=True)
    return by_branch


def closing_issues(pr):
    return {ref["number"] for ref in pr.get("closingIssuesReferences") or [] if ref.get("number")}


def mentioned(pr):
    return {pr["number"]} | closing_issues(pr) | {int(n) for n in re.findall(r"#(\d+)", pr.get("title") or "")}


def contains(repo, ancestor, tip, pr_number, fetch):
    if not tip or not ancestor:
        return False
    if ancestor == tip:
        return True
    if git(["cat-file", "-e", f"{tip}^{{commit}}"], repo, check=False).returncode != 0 and fetch:
        git(["fetch", "-q", "origin", f"refs/pull/{pr_number}/head"], repo, check=False)
    return git(["merge-base", "--is-ancestor", ancestor, tip], repo, check=False).returncode == 0


def safe_file(full, root):
    return not full.is_symlink() and full.is_file() and under(real(full), real(root))


def ignored_files(path):
    done = git(["status", "--porcelain=v1", "-z", "--ignored", "--untracked-files=all"], path, check=False)
    if done.returncode != 0:
        return None
    files = []
    for entry in done.stdout.decode(errors="surrogateescape").split("\0"):
        if entry.startswith("!! "):
            files.append(entry[3:])
    return files


def sensitive(path):
    return any(fnmatch.fnmatchcase(part.lower(), pattern) for part in Path(path).parts for pattern in SECRET_GLOBS)


def pick(rel_paths, root, globs):
    picked = []
    for rel in rel_paths:
        parts = Path(rel).parts
        if not parts or any(part in EVIDENCE_SKIP_DIRS for part in parts):
            continue
        matches = sensitive(rel) if globs == SECRET_GLOBS else (
            not sensitive(rel) and any(fnmatch.fnmatch(parts[-1], g) for g in globs)
        )
        if matches and safe_file(Path(root) / rel, root):
            picked.append(rel)
    return picked


def walk_files(root):
    found = []
    for dirpath, dirnames, filenames in os.walk(root, followlinks=False):
        dirnames[:] = [d for d in dirnames if d not in EVIDENCE_SKIP_DIRS and not os.path.islink(os.path.join(dirpath, d))]
        for name in filenames:
            found.append(os.path.relpath(os.path.join(dirpath, name), root))
    return found


def tmp_evidence(path):
    p = Path(path)
    if p.is_symlink() or sensitive(p.name):
        return []
    if p.is_file():
        return [""] if any(fnmatch.fnmatch(p.name, g) for g in EVIDENCE_GLOBS) else []
    return pick(walk_files(path), path, EVIDENCE_GLOBS)


def judge(entry, ctx):
    path = entry["path"]
    rpath = real(path)
    row = {"kind": "worktree", "path": path, "branch": entry.get("branch"), "local_head": entry.get("head")}
    if any(under(guard, rpath) for guard in ctx["guards"]):
        return {**row, "decision": "keep", "reason": "current-repo-or-cwd"}
    if entry.get("locked"):
        return {**row, "decision": "keep", "reason": "locked"}
    if protected(path):
        return {**row, "decision": "keep", "reason": "protected-path"}
    if not os.path.isdir(path):
        return {**row, "decision": "keep", "reason": "missing-run-git-worktree-prune"}
    if any(other != rpath and under(other, rpath) for other in ctx["tree_paths"]):
        return {**row, "decision": "keep", "reason": "contains-worktree"}
    branch = entry.get("branch")
    if not branch:
        return {**row, "decision": "keep", "reason": "detached-no-pr"}
    prs = ctx["by_branch"].get(branch, [])
    if not prs:
        return {**row, "decision": "keep", "reason": "no-pr"}
    opened = [p for p in prs if p["state"] == "OPEN"]
    if opened:
        return {**row, "decision": "keep", "reason": "open-pr", "pr": opened[0]["number"]}
    pr = prs[0]
    row.update({
        "pr": pr["number"], "state": pr["state"], "pr_head": pr["headRefOid"],
        "merge_sha": (pr.get("mergeCommit") or {}).get("oid"),
    })
    if ctx["only"] and pr["number"] not in ctx["only"]:
        return {**row, "decision": "keep", "reason": "not-selected"}
    if pr["state"] not in ctx["states"]:
        return {**row, "decision": "keep", "reason": f"state-{pr['state'].lower()}"}
    dirty = git(["status", "--porcelain", "-z", "--untracked-files=all"], path, check=False)
    if dirty.returncode != 0:
        return {**row, "decision": "keep", "reason": "git-status-failed"}
    changes = [e for e in dirty.stdout.split(b"\0") if e]
    if changes:
        return {**row, "decision": "keep", "reason": f"dirty-{len(changes)}"}
    if not contains(ctx["repo"], entry.get("head"), pr["headRefOid"], pr["number"], ctx["fetch"]):
        return {**row, "decision": "keep", "reason": "local-commits-not-in-pr"}
    if ctx["names"] is None:
        return {**row, "decision": "keep", "reason": "probe-failed"}
    if in_use(path, ctx["names"]):
        return {**row, "decision": "keep", "reason": "in-use"}
    ignored = ignored_files(path)
    if ignored is None:
        return {**row, "decision": "keep", "reason": "evidence-scan-failed"}
    return {**row, "decision": "reclaim", "reason": "finished-clean-unused",
            "evidence": pick(ignored, path, EVIDENCE_GLOBS), "ignored_secrets": pick(ignored, path, SECRET_GLOBS)}


def identity(info):
    return (info.st_dev, info.st_ino, stat.S_IFMT(info.st_mode),
            info.st_mtime_ns, info.st_ctime_ns, info.st_size)


def pin_tmp(path, pins, stack):
    info = os.lstat(path)
    if not (stat.S_ISREG(info.st_mode) or stat.S_ISDIR(info.st_mode)):
        return None
    if not hasattr(os, "O_NOFOLLOW") or not hasattr(os, "O_NONBLOCK"):
        return None
    if stack is None:
        return identity(info)
    if pins is None:
        return None
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    try:
        pinned = identity(os.fstat(fd))
    except OSError:
        os.close(fd)
        raise
    if pinned != identity(info):
        os.close(fd)
        return None
    stack.callback(os.close, fd)
    pins[str(path)] = fd
    return pinned


def tmp_matches(row, pins):
    fd = pins.get(row["path"])
    return fd is not None and row["identity"] == identity(os.fstat(fd)) == identity(os.lstat(row["path"]))


def judge_tmp(child, ctx, pins=None, stack=None):
    match = re.match(r"^af-(\d+)(?:[-._].*)?$", child.name)
    if not match:
        return None
    num = int(match.group(1))
    owner = ctx["tmp_owners"].get(num)
    if not owner:
        return None
    row = {"kind": "tmp", "path": str(child), "pr": owner["number"], "state": owner["state"],
           "merge_sha": (owner.get("mergeCommit") or {}).get("oid"), "pr_head": owner["headRefOid"]}
    rchild = real(child)
    if child.name.endswith(".lock"):
        return {**row, "decision": "keep", "reason": "lock-file"}
    if protected(child):
        return {**row, "decision": "keep", "reason": "protected-path"}
    if any(under(t, rchild) or under(rchild, t) for t in ctx["tree_paths"]):
        return {**row, "decision": "keep", "reason": "registered-worktree"}
    if any(under(guard, rchild) for guard in ctx["guards"]):
        return {**row, "decision": "keep", "reason": "current-repo-or-cwd"}
    if num in ctx["open_mentions"]:
        return {**row, "decision": "keep", "reason": "issue-has-open-pr"}
    if num != owner["number"] and ctx["issue_state"](num) != "CLOSED":
        return {**row, "decision": "keep", "reason": "issue-not-closed"}
    if ctx["names"] is None:
        return {**row, "decision": "keep", "reason": "probe-failed"}
    if in_use(child, ctx["names"]):
        return {**row, "decision": "keep", "reason": "in-use"}
    try:
        row["identity"] = pin_tmp(child, pins, stack)
    except FileNotFoundError:
        return {**row, "decision": "keep", "reason": "missing"}
    except OSError:
        return {**row, "decision": "keep", "reason": "inspection-failed"}
    if row["identity"] is None:
        return {**row, "decision": "keep", "reason": "unverified-entry"}
    return {**row, "decision": "reclaim", "reason": "merged-owner-unused", "evidence": tmp_evidence(child)}


def build_ctx(args, repo, fetch_prs, probe, issue_state):
    trees = worktrees(repo)
    prs = fetch_prs()
    by_branch = index_prs(prs, PR_LIMIT)
    states = {"MERGED", "CLOSED"} if args.include_closed else {"MERGED"}
    only = set(args.pr)
    try:
        names = probe()
    except (ProbeError, OSError):
        names = None
    guards = {real(repo), real(os.getcwd())} | ({real(trees[0]["path"])} if trees else set())
    open_mentions = {n for pr in prs if pr["state"] == "OPEN" for n in mentioned(pr)}
    tmp_owners = {}
    for items in by_branch.values():
        for pr in items:
            if pr["state"] == "MERGED" and (not only or pr["number"] in only):
                for num in {pr["number"]} | closing_issues(pr):
                    tmp_owners.setdefault(num, pr)
    return {
        "repo": repo, "trees": trees, "tree_paths": [real(t["path"]) for t in trees],
        "by_branch": by_branch, "only": only, "states": states, "fetch": not args.no_fetch,
        "names": names, "guards": guards, "open_mentions": open_mentions, "tmp_owners": tmp_owners,
        "issue_state": issue_state,
        "tmp_roots": args.tmp_root if args.tmp_root is not None else list(DEFAULT_TMP_ROOTS),
    }


def plan(ctx, pins, stack):
    rows = []
    for entry in ctx["trees"]:
        rows.append(judge(entry, ctx))
    for root in ctx["tmp_roots"]:
        base = Path(root)
        if not base.is_dir():
            continue
        for child in sorted(base.iterdir()):
            row = judge_tmp(child, ctx, pins, stack)
            if row:
                rows.append(row)
    return rows


def recheck(row, args, repo, fetch_prs, probe, issue_state):
    ctx = build_ctx(args, repo, fetch_prs, probe, issue_state)
    if row["kind"] == "worktree":
        entry = next((t for t in ctx["trees"] if real(t["path"]) == real(row["path"])), None)
        if entry is None or entry.get("head") != row["local_head"]:
            return "changed-before-move"
        fresh = judge(entry, ctx)
    else:
        fresh = judge_tmp(Path(row["path"]), ctx)
    if not fresh or fresh["decision"] != "reclaim":
        return f"changed-before-move:{fresh['reason'] if fresh else 'unowned'}"
    if any(fresh.get(k) != row.get(k) for k in ("pr", "pr_head", "state", "branch", "merge_sha", "identity")):
        return "changed-before-move"
    row.update(fresh)
    return None


def unchanged_worktree(row, repo):
    path = row["path"]
    status = git(["status", "--porcelain", "-z", "--untracked-files=all"], path, check=False)
    if status.returncode or status.stdout:
        return False
    return any(
        entry["path"] == path and entry.get("head") == row["local_head"]
        and entry.get("branch") == row["branch"] and not entry.get("locked")
        for entry in worktrees(repo)
    )


def preserve(row, idx, record_dir):
    files = row.get("evidence") or []
    root = Path(row["path"])
    sources = [root / rel if rel else root for rel in files]
    total = sum(s.lstat().st_size for s in sources)
    if total > EVIDENCE_CAP_BYTES:
        return f"evidence-over-cap-{total}"
    slot = record_dir / "evidence" / f"{idx:03d}-{root.name}"
    for rel, src in zip(files, sources):
        if sensitive(rel or root.name) or not safe_file(src, root):
            return "evidence-changed"
        dest = slot / (rel or root.name)
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(src, dest, follow_symlinks=False)
    row["evidence_dir"] = str(slot)
    return None


def move_to_trash(path, bucket):
    bucket.mkdir(parents=True, exist_ok=True)
    dest = bucket / Path(path).name
    n = 1
    while os.path.lexists(dest):
        dest = bucket / f"{Path(path).name}-{n}"
        n += 1
    shutil.move(str(path), str(dest))
    return str(dest)


def append(journal, event, row):
    with open(journal, "a", encoding="utf-8") as fh:
        fh.write(json.dumps({"event": event, "time": time.strftime("%Y-%m-%dT%H:%M:%S"), **row}, ensure_ascii=False) + "\n")
        fh.flush()
        os.fsync(fh.fileno())


def render(rows, free_before, free_after, applied):
    lines = ["|종류|PR|상태|병합 SHA|경로|크기 KiB|결정|이유|무시된 비밀 파일|",
             "|---|---|---|---|---|---:|---|---|---:|"]
    for r in rows:
        sha = (r.get("merge_sha") or "")[:10]
        lines.append(
            f"|{r['kind']}|{r.get('pr', '')}|{r.get('state', '')}|`{sha}`|`{r['path']}`|"
            f"{r.get('size_kb', '')}|{r['decision']}|{r['reason']}|{len(r.get('ignored_secrets') or [])}|"
        )
    lines.append("")
    lines.append(f"여유 공간 KiB: 전 {free_before} · 후 {free_after} · 적용 {'예' if applied else '아니요(계획만)'}")
    return "\n".join(lines)


def run(argv=None, fetch_prs=None, probe=None, issue_state=None, mover=None):
    parser = argparse.ArgumentParser(prog="reclaim-merged.py")
    parser.add_argument("--repo", default=str(ROOT))
    parser.add_argument("--pr", type=int, action="append", default=[])
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--include-closed", action="store_true")
    parser.add_argument("--ledger", default=os.environ.get("AF_RECLAIM_LEDGER", str(DEFAULT_LEDGER)))
    parser.add_argument("--trash", default=str(DEFAULT_TRASH))
    parser.add_argument("--tmp-root", action="append", default=None)
    parser.add_argument("--no-fetch", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    repo = git(["rev-parse", "--show-toplevel"], args.repo).stdout.decode().strip()
    fetch_prs = fetch_prs or (lambda: gh_prs(repo))
    pins = {}
    if probe is None:
        def probe():
            return probe_processes(pins.values())

    issue_state = issue_state or gh_issue_state(repo)
    mover = mover or move_to_trash
    try:
        ctx = build_ctx(args, repo, fetch_prs, probe, issue_state)
    except (RuntimeError, OSError, subprocess.SubprocessError, json.JSONDecodeError) as err:
        print(f"reclaim-merged: {err}", file=sys.stderr)
        return 2
    with ExitStack() as stack:
        return execute_plan(ctx, args, repo, fetch_prs, probe, issue_state, mover, stack, pins)


def execute_plan(ctx, args, repo, fetch_prs, probe, issue_state, mover, stack, pins):
    rows = plan(ctx, pins, stack if args.apply else None)
    for r in rows:
        if r["decision"] == "reclaim":
            r["size_kb"] = size_kb(r["path"])

    free_before = free_kb(repo)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    record_dir = Path(args.ledger) / stamp
    if args.apply:
        bucket = Path(args.trash) / f"af-reclaim-{stamp}"
        record_dir.mkdir(parents=True, exist_ok=True)
        journal = record_dir / "record.jsonl"
        for idx, r in enumerate(rows):
            if r["decision"] != "reclaim":
                continue
            try:
                changed = recheck(r, args, repo, fetch_prs, probe, issue_state)
                if not changed and r["kind"] == "tmp" and not tmp_matches(r, pins):
                    changed = "changed-before-move"
            except (RuntimeError, OSError, subprocess.SubprocessError, json.JSONDecodeError) as err:
                changed = f"recheck-failed:{err}"
            if changed:
                r.update({"decision": "keep", "reason": changed})
                append(journal, "skipped", r)
                continue
            try:
                blocked = preserve(r, idx, record_dir)
            except OSError:
                blocked = "evidence-copy-failed"
            if blocked:
                r.update({"decision": "keep", "reason": blocked})
                append(journal, "skipped", r)
                continue
            append(journal, "before-move", r)
            try:
                unchanged = (
                    unchanged_worktree(r, repo) if r["kind"] == "worktree"
                    else tmp_matches(r, pins)
                )
            except (OSError, RuntimeError, subprocess.SubprocessError):
                unchanged = False
            if not unchanged:
                r.update({"decision": "keep", "reason": "changed-before-move"})
                append(journal, "skipped", r)
                continue
            try:
                r["trash_path"] = mover(r["path"], bucket)
            except FileNotFoundError:
                r.update({"decision": "keep", "reason": "changed-before-move:missing"})
                append(journal, "skipped", r)
                continue
            r["decision"] = "trashed"
            if r["kind"] == "worktree":
                git(["worktree", "remove", "--force", r["path"]], repo, check=False)
            append(journal, "moved", r)
    free_after = free_kb(repo)
    summary = {"time": stamp, "repo": repo, "applied": args.apply,
               "free_kb_before": free_before, "free_kb_after": free_after, "rows": rows}
    if args.apply:
        (record_dir / "record.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2))
        (record_dir / "record.md").write_text(render(rows, free_before, free_after, True) + "\n")
    print(json.dumps(summary, ensure_ascii=False, indent=2) if args.json else render(rows, free_before, free_after, args.apply))
    return 0


if __name__ == "__main__":
    sys.exit(run())
