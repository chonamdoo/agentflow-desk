import argparse
import fnmatch
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]
DEFAULT_LEDGER = Path.home() / ".agentflow-evidence" / "reclaim"
DEFAULT_TRASH = Path.home() / ".Trash"
DEFAULT_TMP_ROOTS = ("/private/tmp",)
PROTECTED_PARTS = (".codex-attachments",)
PROTECTED_SUFFIXES = ("server-rs/target",)
EVIDENCE_GLOBS = ("*.log", "*.jsonl", "*receipt*", "*evidence*")
EVIDENCE_SKIP_DIRS = {"target", "node_modules", ".build", "build", ".gradle", "dist", ".git"}
EVIDENCE_CAP_BYTES = 200 * 1024 * 1024
FINISHED = {"MERGED", "CLOSED"}


def git(args, cwd, check=True):
    done = subprocess.run(["git", *args], cwd=cwd, capture_output=True, text=True)
    if check and done.returncode != 0:
        raise RuntimeError(f"git {' '.join(args)}: {done.stderr.strip()}")
    return done


def worktrees(repo):
    out = git(["worktree", "list", "--porcelain"], repo).stdout
    items, cur = [], {}
    for line in out.splitlines() + [""]:
        if not line:
            if cur:
                items.append(cur)
            cur = {}
            continue
        key, _, value = line.partition(" ")
        if key == "worktree":
            cur["path"] = value
        elif key == "HEAD":
            cur["head"] = value
        elif key == "branch":
            cur["branch"] = value.removeprefix("refs/heads/")
        elif key in ("detached", "locked", "prunable", "bare"):
            cur[key] = value or True
    return items


def gh_prs(repo):
    fields = "number,state,headRefName,headRefOid,mergeCommit,closingIssuesReferences,title"
    out = subprocess.run(
        ["gh", "pr", "list", "--state", "all", "--limit", "2000", "--json", fields],
        cwd=repo, capture_output=True, text=True, check=True,
    ).stdout
    return json.loads(out)


def index_prs(prs):
    by_branch = {}
    for pr in prs:
        by_branch.setdefault(pr["headRefName"], []).append(pr)
    for items in by_branch.values():
        items.sort(key=lambda p: p["number"], reverse=True)
    return by_branch


def pr_issues(pr):
    found = {pr["number"]}
    for ref in pr.get("closingIssuesReferences") or []:
        if ref.get("number"):
            found.add(ref["number"])
    for num in re.findall(r"#(\d+)", pr.get("title") or ""):
        found.add(int(num))
    return found


def processes_using():
    seen = []
    done = subprocess.run(["lsof", "-a", "-d", "cwd", "-Fpn"], capture_output=True, text=True)
    for line in done.stdout.splitlines():
        if line.startswith("n"):
            seen.append(line[1:])
    done = subprocess.run(["ps", "-axo", "command="], capture_output=True, text=True)
    seen.extend(done.stdout.splitlines())
    return seen


def in_use(path, seen):
    real = os.path.realpath(path)
    needles = {path.rstrip("/") + "/", real.rstrip("/") + "/"}
    for entry in seen:
        probe = entry.rstrip("/") + "/"
        if any(n in probe for n in needles):
            return True
    return False


def protected(path):
    text = str(path).rstrip("/")
    return any(part in Path(text).parts for part in PROTECTED_PARTS) or any(
        text.endswith(suffix) for suffix in PROTECTED_SUFFIXES
    )


def size_kb(path):
    done = subprocess.run(["du", "-sk", str(path)], capture_output=True, text=True)
    try:
        return int(done.stdout.split()[0])
    except (IndexError, ValueError):
        return 0


def free_kb(path):
    stat = shutil.disk_usage(path)
    return stat.free // 1024


def contains(repo, ancestor, tip, pr_number, fetch):
    if not tip:
        return False
    if ancestor == tip:
        return True
    if git(["cat-file", "-e", f"{tip}^{{commit}}"], repo, check=False).returncode != 0 and fetch:
        git(["fetch", "-q", "origin", f"refs/pull/{pr_number}/head"], repo, check=False)
    return git(["merge-base", "--is-ancestor", ancestor, tip], repo, check=False).returncode == 0


def evidence_files(path):
    done = git(["status", "--porcelain", "--ignored", "--untracked-files=all"], path, check=False)
    picked = []
    for line in done.stdout.splitlines():
        if not line.startswith("!! "):
            continue
        rel = line[3:]
        parts = Path(rel).parts
        if any(part in EVIDENCE_SKIP_DIRS for part in parts):
            continue
        name = parts[-1] if parts else rel
        full = Path(path) / rel
        if full.is_file() and any(fnmatch.fnmatch(name, g) for g in EVIDENCE_GLOBS):
            picked.append(rel)
    return picked


def judge(entry, ctx):
    path = entry["path"]
    row = {"kind": "worktree", "path": path, "branch": entry.get("branch"), "local_head": entry.get("head")}
    if path == ctx["main"] or os.path.realpath(path) == ctx["self"]:
        return {**row, "decision": "keep", "reason": "current-or-main"}
    if entry.get("locked"):
        return {**row, "decision": "keep", "reason": "locked"}
    if protected(path):
        return {**row, "decision": "keep", "reason": "protected-path"}
    if not os.path.isdir(path):
        return {**row, "decision": "keep", "reason": "missing-run-git-worktree-prune"}
    branch = entry.get("branch")
    if not branch:
        return {**row, "decision": "keep", "reason": "detached-no-pr"}
    prs = ctx["by_branch"].get(branch, [])
    if not prs:
        return {**row, "decision": "keep", "reason": "no-pr"}
    if any(p["state"] == "OPEN" for p in prs):
        return {**row, "decision": "keep", "reason": "open-pr", "pr": next(p["number"] for p in prs if p["state"] == "OPEN")}
    pr = prs[0]
    row.update({
        "pr": pr["number"], "state": pr["state"], "pr_head": pr["headRefOid"],
        "merge_sha": (pr.get("mergeCommit") or {}).get("oid"),
    })
    if ctx["only"] and pr["number"] not in ctx["only"]:
        return {**row, "decision": "keep", "reason": "not-selected"}
    if pr["state"] not in FINISHED:
        return {**row, "decision": "keep", "reason": f"state-{pr['state'].lower()}"}
    dirty = git(["status", "--porcelain", "--untracked-files=all"], path, check=False)
    if dirty.returncode != 0:
        return {**row, "decision": "keep", "reason": "git-status-failed"}
    changes = [line for line in dirty.stdout.splitlines() if line]
    if changes:
        return {**row, "decision": "keep", "reason": f"dirty-{len(changes)}"}
    if not contains(ctx["repo"], entry.get("head"), pr["headRefOid"], pr["number"], ctx["fetch"]):
        return {**row, "decision": "keep", "reason": "local-commits-not-in-pr"}
    if in_use(path, ctx["seen"]):
        return {**row, "decision": "keep", "reason": "in-use"}
    return {**row, "decision": "reclaim", "reason": "finished-clean-unused", "evidence": evidence_files(path)}


def tmp_rows(ctx, finished_prs):
    rows = []
    open_issues = set()
    for items in ctx["by_branch"].values():
        for pr in items:
            if pr["state"] == "OPEN":
                open_issues |= pr_issues(pr)
    owners = {}
    for pr in finished_prs:
        if pr["state"] != "MERGED":
            continue
        for num in pr_issues(pr):
            owners.setdefault(num, pr)
    for root in ctx["tmp_roots"]:
        base = Path(root)
        if not base.is_dir():
            continue
        for child in sorted(base.iterdir()):
            match = re.match(r"^af-(\d+)(?:[-._].*)?$", child.name)
            if not match:
                continue
            num = int(match.group(1))
            if num not in owners:
                continue
            pr = owners[num]
            row = {"kind": "tmp", "path": str(child), "pr": pr["number"], "state": pr["state"],
                   "merge_sha": (pr.get("mergeCommit") or {}).get("oid"), "pr_head": pr["headRefOid"]}
            if child.name.endswith(".lock"):
                rows.append({**row, "decision": "keep", "reason": "lock-file"})
            elif num in open_issues:
                rows.append({**row, "decision": "keep", "reason": "issue-has-open-pr"})
            elif in_use(str(child), ctx["seen"]):
                rows.append({**row, "decision": "keep", "reason": "in-use"})
            else:
                rows.append({**row, "decision": "reclaim", "reason": "merged-owner-unused", "evidence": []})
    return rows


def preserve(row, repo_path, record_dir):
    files = row.get("evidence") or []
    total = sum((Path(repo_path) / f).stat().st_size for f in files)
    if total > EVIDENCE_CAP_BYTES:
        return f"evidence-over-cap-{total}"
    for rel in files:
        dest = record_dir / "evidence" / Path(repo_path).name / rel
        dest.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(Path(repo_path) / rel, dest)
    return None


def move_to_trash(path, bucket):
    bucket.mkdir(parents=True, exist_ok=True)
    dest = bucket / Path(path).name
    n = 1
    while dest.exists():
        dest = bucket / f"{Path(path).name}-{n}"
        n += 1
    shutil.move(str(path), str(dest))
    return str(dest)


def render(rows, free_before, free_after, applied):
    lines = ["|종류|PR|상태|병합 SHA|경로|크기 KiB|결정|이유|", "|---|---|---|---|---|---:|---|---|"]
    for r in rows:
        sha = (r.get("merge_sha") or "")[:10]
        lines.append(
            f"|{r['kind']}|{r.get('pr', '')}|{r.get('state', '')}|`{sha}`|`{r['path']}`|"
            f"{r.get('size_kb', '')}|{r['decision']}|{r['reason']}|"
        )
    lines.append("")
    lines.append(f"여유 공간 KiB: 전 {free_before} · 후 {free_after} · 적용 {'예' if applied else '아니요(계획만)'}")
    return "\n".join(lines)


def run(argv=None, prs=None, seen=None):
    parser = argparse.ArgumentParser(prog="reclaim-merged.py")
    parser.add_argument("--repo", default=str(ROOT))
    parser.add_argument("--pr", type=int, action="append", default=[])
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--ledger", default=os.environ.get("AF_RECLAIM_LEDGER", str(DEFAULT_LEDGER)))
    parser.add_argument("--trash", default=str(DEFAULT_TRASH))
    parser.add_argument("--tmp-root", action="append", default=None)
    parser.add_argument("--no-fetch", action="store_true")
    parser.add_argument("--json", action="store_true")
    args = parser.parse_args(argv)

    repo = git(["rev-parse", "--show-toplevel"], args.repo).stdout.strip()
    common = git(["rev-parse", "--path-format=absolute", "--git-common-dir"], repo).stdout.strip()
    trees = worktrees(repo)
    main = trees[0]["path"] if trees else repo
    prs = gh_prs(repo) if prs is None else prs
    ctx = {
        "repo": repo, "main": main, "self": os.path.realpath(os.getcwd()),
        "by_branch": index_prs(prs), "only": set(args.pr), "fetch": not args.no_fetch,
        "seen": processes_using() if seen is None else seen,
        "tmp_roots": args.tmp_root if args.tmp_root is not None else list(DEFAULT_TMP_ROOTS),
    }
    rows = [judge(entry, ctx) for entry in trees]
    finished = [p for p in prs if p["state"] in FINISHED and (not ctx["only"] or p["number"] in ctx["only"])]
    rows.extend(tmp_rows(ctx, finished))
    for r in rows:
        if r["decision"] == "reclaim":
            r["size_kb"] = size_kb(r["path"])

    free_before = free_kb(repo)
    stamp = time.strftime("%Y%m%d-%H%M%S")
    record_dir = Path(args.ledger) / stamp
    if args.apply:
        bucket = Path(args.trash) / f"af-reclaim-{stamp}"
        record_dir.mkdir(parents=True, exist_ok=True)
        for r in rows:
            if r["decision"] != "reclaim":
                continue
            blocked = preserve(r, r["path"], record_dir) if r["kind"] == "worktree" else None
            if blocked:
                r.update({"decision": "keep", "reason": blocked})
                continue
            r["trash_path"] = move_to_trash(r["path"], bucket)
            r["decision"] = "trashed"
        git(["worktree", "prune"], repo, check=False)
    free_after = free_kb(repo)
    summary = {
        "time": stamp, "repo": repo, "git_common_dir": common, "applied": args.apply,
        "free_kb_before": free_before, "free_kb_after": free_after, "rows": rows,
    }
    if args.apply:
        (record_dir / "record.json").write_text(json.dumps(summary, ensure_ascii=False, indent=2))
        (record_dir / "record.md").write_text(render(rows, free_before, free_after, True) + "\n")
    print(json.dumps(summary, ensure_ascii=False, indent=2) if args.json else render(rows, free_before, free_after, args.apply))
    return 0


if __name__ == "__main__":
    sys.exit(run())
