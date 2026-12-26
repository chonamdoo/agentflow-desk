#!/usr/bin/env python3
import argparse
import os
import shutil
import subprocess
import sys
import time

PROTECTED_BRANCHES = frozenset({"main", "master"})


def run_git(args, cwd, check=True):
    done = subprocess.run(
        ["git", *args],
        cwd=cwd,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
    )
    if check and done.returncode != 0:
        err = done.stderr.strip() or done.stdout.strip()
        raise RuntimeError(f"git {' '.join(args)} failed: {err}")
    return done


def real(path):
    return os.path.realpath(os.path.abspath(str(path)))


def is_same_or_under(child, parent):
    c = real(child)
    p = real(parent).rstrip("/")
    return c == p or c.startswith(p + "/")


def parse_worktrees(repo):
    out = run_git(["worktree", "list", "--porcelain", "-z"], repo).stdout
    entries = []
    current = {}
    for field in out.split("\0"):
        if not field:
            if current:
                entries.append(current)
                current = {}
            continue
        key, _, value = field.partition(" ")
        if key == "worktree":
            current["path"] = value
        elif key == "HEAD":
            current["head"] = value
        elif key == "branch":
            current["branch"] = value.removeprefix("refs/heads/")
        elif key in ("detached", "locked", "prunable", "bare"):
            current[key] = value or True
    if current:
        entries.append(current)
    return entries


def git_path(worktree_path, name):
    done = run_git(["rev-parse", "--git-path", name], worktree_path, check=False)
    if done.returncode != 0:
        return None
    raw = done.stdout.strip()
    if not raw:
        return None
    if os.path.isabs(raw):
        return raw
    return os.path.join(worktree_path, raw)


def newest_activity_ts(worktree_path):
    timestamps = []
    for name in ("index", "HEAD"):
        path = git_path(worktree_path, name)
        if path and os.path.exists(path):
            try:
                timestamps.append(os.path.getmtime(path))
            except OSError:
                pass
    done = run_git(["log", "-1", "--format=%ct", "HEAD"], worktree_path, check=False)
    if done.returncode == 0:
        raw = done.stdout.strip()
        if raw:
            try:
                timestamps.append(float(raw))
            except ValueError:
                pass
    if not timestamps:
        return None
    return max(timestamps)


def is_ancestor(repo, commit_ref, base_ref):
    done = run_git(["merge-base", "--is-ancestor", commit_ref, base_ref], repo, check=False)
    return done.returncode == 0


def is_clean(worktree_path):
    done = run_git(["--no-optional-locks", "status", "--porcelain"], worktree_path, check=False)
    if done.returncode != 0:
        return False
    return done.stdout == ""


def current_branch(path):
    done = run_git(["branch", "--show-current"], path, check=False)
    if done.returncode != 0:
        return ""
    return done.stdout.strip()


def local_branches(repo):
    done = run_git(["for-each-ref", "--format=%(refname:short)", "refs/heads"], repo)
    return [line.strip() for line in done.stdout.splitlines() if line.strip()]


def parse_args(argv):
    parser = argparse.ArgumentParser(prog="prune-worktrees.py")
    parser.add_argument("--days", type=float, default=3.0)
    parser.add_argument("--apply", action="store_true")
    parser.add_argument("--clean-targets", action="store_true")
    parser.add_argument("--repo", default=None)
    parser.add_argument("--base", default="origin/main")
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(argv if argv is not None else sys.argv[1:])
    if args.days < 0:
        sys.stderr.write("error: --days must be non-negative\n")
        return 2

    start_dir = args.repo if args.repo else os.getcwd()
    try:
        repo_root = real(run_git(["rev-parse", "--show-toplevel"], start_dir).stdout.strip())
    except RuntimeError as exc:
        sys.stderr.write(f"error: {exc}\n")
        return 2

    if run_git(["rev-parse", "--verify", "--quiet", f"{args.base}^{{commit}}"], repo_root, check=False).returncode != 0:
        sys.stderr.write(f"error: base ref not found: {args.base}\n")
        return 2

    cwd_real = real(os.getcwd())
    cutoff = time.time() - (args.days * 86400.0)
    entries = parse_worktrees(repo_root)
    if not entries:
        sys.stderr.write("error: no worktrees reported\n")
        return 2

    main_wt = real(entries[0]["path"])
    protected_branches = set(PROTECTED_BRANCHES)
    for path in (repo_root, cwd_real):
        br = current_branch(path)
        if br:
            protected_branches.add(br)

    removed_worktrees = []
    skipped_worktrees = []
    cleaned_targets = []
    remaining_branches = set()
    active_errors = 0

    for entry in entries:
        wt_path = real(entry["path"])
        wt_branch = entry.get("branch")
        is_main = wt_path == main_wt
        is_cwd = is_same_or_under(cwd_real, wt_path)

        if is_main or is_cwd or entry.get("bare") or entry.get("locked"):
            if wt_branch:
                remaining_branches.add(wt_branch)
            reason = "main" if is_main else ("cwd" if is_cwd else "protected")
            skipped_worktrees.append((wt_path, reason))
            continue

        if not os.path.isdir(wt_path) or entry.get("prunable"):
            skipped_worktrees.append((wt_path, "prunable"))
            continue

        newest_ts = newest_activity_ts(wt_path)
        is_old = newest_ts is not None and newest_ts < cutoff
        merged = is_ancestor(wt_path, "HEAD", args.base)
        clean = is_clean(wt_path)

        will_remove = merged and clean and is_old

        if args.clean_targets and is_old:
            target_dir = os.path.join(wt_path, "server-rs", "target")
            if os.path.isdir(target_dir):
                if args.apply:
                    shutil.rmtree(target_dir)
                    print(f"cleaned_target={target_dir}")
                else:
                    print(f"would_clean_target={target_dir}")
                cleaned_targets.append(target_dir)

        if will_remove:
            if args.apply:
                done = run_git(["worktree", "remove", wt_path], repo_root, check=False)
                if done.returncode != 0:
                    err = done.stderr.strip() or done.stdout.strip()
                    sys.stderr.write(f"error: failed removing {wt_path}: {err}\n")
                    active_errors += 1
                    if wt_branch:
                        remaining_branches.add(wt_branch)
                else:
                    print(f"removed_worktree={wt_path}")
                    removed_worktrees.append(wt_path)
            else:
                print(f"would_remove_worktree={wt_path}")
                removed_worktrees.append(wt_path)
        else:
            if wt_branch:
                remaining_branches.add(wt_branch)
            reasons = []
            if not merged:
                reasons.append("unmerged")
            if not clean:
                reasons.append("dirty")
            if not is_old:
                reasons.append("recent")
            skipped_worktrees.append((wt_path, ",".join(reasons) or "ineligible"))

    removed_branches = []
    for branch in local_branches(repo_root):
        if branch in protected_branches or branch in remaining_branches:
            continue
        if not is_ancestor(repo_root, branch, args.base):
            continue
        if args.apply:
            done = run_git(["branch", "-d", branch], repo_root, check=False)
            if done.returncode != 0:
                err = done.stderr.strip() or done.stdout.strip()
                sys.stderr.write(f"error: failed deleting branch {branch}: {err}\n")
                active_errors += 1
            else:
                print(f"removed_branch={branch}")
                removed_branches.append(branch)
        else:
            print(f"would_remove_branch={branch}")
            removed_branches.append(branch)

    if args.apply:
        run_git(["worktree", "prune"], repo_root, check=False)

    mode = "apply" if args.apply else "dry-run"
    print(f"mode={mode}")
    print(f"worktrees={len(removed_worktrees)}")
    print(f"branches={len(removed_branches)}")
    print(f"targets={len(cleaned_targets)}")
    print(f"skipped={len(skipped_worktrees)}")
    return 1 if active_errors else 0


if __name__ == "__main__":
    sys.exit(main())
