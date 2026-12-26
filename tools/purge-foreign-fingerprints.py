#!/usr/bin/env python3
import argparse
import os
import re
import shutil
import sys

PROFILES = ("debug", "release", "dist")
FOREIGN_MARKERS = ("/.t3/worktrees/", "/.agentflow-orch/")
ABS_PATH_RE = re.compile(rb"/[^\x00-\x1f\x7f\"':;,\s]+")


def normalize_path(raw_path):
    return os.path.realpath(os.path.normpath(raw_path))


def is_under(path, prefix):
    p = path.rstrip("/")
    base = prefix.rstrip("/")
    return p == base or p.startswith(base + "/")


def extract_abs_paths(data):
    results = []
    for match in ABS_PATH_RE.finditer(data):
        token = match.group(0)
        if len(token) <= 1:
            continue
        try:
            text = token.decode("utf-8")
        except UnicodeDecodeError:
            continue
        results.append(text)
    return results


def is_foreign_path(raw_path, checkout_real, repo_root_real):
    cand = normalize_path(raw_path)
    if is_under(cand, checkout_real):
        return False
    if repo_root_real and is_under(cand, repo_root_real):
        return True
    for marker in FOREIGN_MARKERS:
        if marker in cand:
            return True
    return False


def fingerprint_has_foreign(fp_dir, checkout_real, repo_root_real):
    try:
        names = sorted(os.listdir(fp_dir))
    except OSError:
        return None
    for name in names:
        if not (name.startswith("dep-") or name.endswith(".d")):
            continue
        file_path = os.path.join(fp_dir, name)
        if not os.path.isfile(file_path):
            continue
        try:
            with open(file_path, "rb") as handle:
                data = handle.read()
        except OSError:
            continue
        for cand in extract_abs_paths(data):
            if is_foreign_path(cand, checkout_real, repo_root_real):
                return cand
    return None


def parse_args(argv):
    parser = argparse.ArgumentParser(prog="purge-foreign-fingerprints.py")
    parser.add_argument("target_dir")
    parser.add_argument("checkout_dir")
    parser.add_argument("--repo-root", default=None)
    parser.add_argument("--dry-run", action="store_true")
    return parser.parse_args(argv)


def main(argv=None):
    args = parse_args(argv if argv is not None else sys.argv[1:])
    target_real = normalize_path(args.target_dir)
    checkout_real = normalize_path(args.checkout_dir)
    repo_root_real = normalize_path(args.repo_root) if args.repo_root else None

    if not os.path.isdir(target_real):
        sys.stderr.write(f"error: target directory not found: {args.target_dir}\n")
        return 2
    if not os.path.isdir(checkout_real):
        sys.stderr.write(f"error: checkout directory not found: {args.checkout_dir}\n")
        return 2

    matched = []
    for profile in PROFILES:
        fp_root = os.path.join(target_real, profile, ".fingerprint")
        if not os.path.isdir(fp_root):
            continue
        try:
            entries = sorted(os.listdir(fp_root))
        except OSError:
            continue
        for entry in entries:
            fp_dir = os.path.join(fp_root, entry)
            if not os.path.isdir(fp_dir):
                continue
            hit = fingerprint_has_foreign(fp_dir, checkout_real, repo_root_real)
            if hit is not None:
                matched.append((fp_dir, hit))

    removed = 0
    for fp_dir, hit in matched:
        if args.dry_run:
            print(f"would_remove={fp_dir} ref={hit}")
        else:
            shutil.rmtree(fp_dir)
            print(f"removed={fp_dir} ref={hit}")
            removed += 1

    if args.dry_run:
        print(f"would_remove_count={len(matched)}")
        print("removed_count=0")
    else:
        print(f"removed_count={removed}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
