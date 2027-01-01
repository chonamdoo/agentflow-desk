"""Paths touched by a reviewer process tree, from `strace -f -e trace=%file,%process`.

Usage: python3 -I strace_paths.py <strace file> <root-exec-regex> [--prefix-map OLD=NEW ...]
Roots are processes whose successful execve (path and argv text) matches the
regex (the reviewer launch, not its `--version` probe); their descendants follow
clone/fork/vfork returns. `strace -f` into one file splits concurrent calls into
`<unfinished ...>` / `<... call resumed>` halves; they are joined per pid first. Prints one JSON object:
{"roots": [...], "pids": n, "paths": {path: {"ok": n, "errno": {E: n}, "calls": [...]}}}
"""
import json, re, sys
from collections import defaultdict

src, root_re = sys.argv[1], re.compile(sys.argv[2])
maps = [a.split("=", 1) for a in sys.argv[3:] if "=" in a]
LINE = re.compile(r"^(\d+)\s+(\w+)\((.*)\)\s+=\s+(-?\d+|\?)(?:\s+(E[A-Z]+))?")
children = defaultdict(set)
roots, events = set(), []
UNFIN = re.compile(r"^(\d+)\s+(.*)\s<unfinished \.\.\.>$")
RESUM = re.compile(r"^(\d+)\s+<\.\.\. \w+ resumed>(.*)$")
pending = {}
for raw in open(src, errors="replace"):
    raw = raw.rstrip("\n")
    u = UNFIN.match(raw)
    if u:
        pending[int(u[1])] = u[2]
        continue
    r = RESUM.match(raw)
    if r:
        head = pending.pop(int(r[1]), None)
        if head is None:
            continue
        raw = f"{r[1]}  {head}{r[2]}"
    m = LINE.match(raw)
    if not m:
        continue
    pid, call, args, ret, err = int(m[1]), m[2], m[3], m[4], m[5]
    if call in ("clone", "clone3", "fork", "vfork") and ret not in ("?",) and int(ret) > 0:
        children[pid].add(int(ret))
    if call == "execve" and ret == "0":
        if root_re.search(args):
            roots.add(pid)
    events.append((pid, call, args, ret, err))
tree, stack = set(), list(roots)
while stack:
    p = stack.pop()
    if p in tree:
        continue
    tree.add(p)
    stack.extend(children[p])
paths = defaultdict(lambda: {"ok": 0, "errno": defaultdict(int), "calls": set()})
for pid, call, args, ret, err in events:
    if pid not in tree:
        continue
    for quoted in re.findall(r'"((?:[^"\\]|\\.)*)"', args)[:2]:
        if not quoted.startswith("/"):
            continue
        p = quoted
        for old, new in maps:
            p = p.replace(old, new)
        rec = paths[p]
        rec["calls"].add(call)
        if err:
            rec["errno"][err] += 1
        else:
            rec["ok"] += 1
        break
out = {"roots": sorted(roots), "pids": len(tree),
       "paths": {k: {"ok": v["ok"], "errno": dict(v["errno"]), "calls": sorted(v["calls"])} for k, v in sorted(paths.items())}}
print(json.dumps(out, indent=1))
