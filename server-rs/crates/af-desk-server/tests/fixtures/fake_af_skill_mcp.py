#!/usr/bin/env python3
import hashlib
import json
import sys
from pathlib import Path

args = sys.argv[1:]
if args == ["skill", "mcp", "--help"]:
    print("Usage: af skill mcp (--run <uuidv7> | --worktree <id> | --pin-manifest <path>)")
    sys.exit(0)

if len(args) == 4 and args[:3] == ["skill", "mcp", "--pin-manifest"]:
    manifest_path = Path(args[3])
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    if manifest.get("schema") != 1:
        sys.stderr.write("bad schema\n")
        sys.exit(2)
    skills = {}
    for entry in manifest.get("skills", []):
        p = Path(entry["path"])
        raw = p.read_bytes()
        if hashlib.sha256(raw).hexdigest() != entry["sha256"] or len(raw) != entry["bytes"]:
            sys.stderr.write(f"sha mismatch for {entry['name']}\n")
            sys.exit(2)
        comp = {}
        for f in entry.get("files", []):
            fp = Path(f["path"])
            fraw = fp.read_bytes()
            if hashlib.sha256(fraw).hexdigest() != f["sha256"] or len(fraw) != f["bytes"]:
                sys.stderr.write(f"companion sha mismatch for {entry['name']}/{f['rel']}\n")
                sys.exit(2)
            comp[f["rel"]] = fraw.decode("utf-8")
        skills[entry["name"]] = {
            "name": entry["name"],
            "description": entry.get("description", ""),
            "sha256": entry["sha256"],
            "mandatory": entry.get("mandatory", False),
            "bytes": entry["bytes"],
            "text": raw.decode("utf-8"),
            "files": comp,
        }
    for line in sys.stdin:
        line = line.strip()
        if not line:
            continue
        req = json.loads(line)
        rid = req.get("id")
        method = req.get("method")
        params = req.get("params") or {}
        if method == "initialize":
            resp = {"jsonrpc": "2.0", "id": rid, "result": {"protocolVersion": "2026-07-28", "serverInfo": {"name": "af-skill-mcp"}}}
        elif method == "tools/list":
            resp = {"jsonrpc": "2.0", "id": rid, "result": {"tools": [{"name": "skills_list"}, {"name": "skills_get"}]}}
        elif method == "tools/call":
            tname = params.get("name")
            targs = params.get("arguments") or {}
            if tname == "skills_list":
                items = [{"name": s["name"], "description": s["description"], "mandatory": s["mandatory"], "sha256": s["sha256"], "bytes": s["bytes"]} for s in skills.values()]
                resp = {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": json.dumps({"skills": items})}]}}
            elif tname == "skills_get":
                s = skills.get(targs.get("name", ""))
                if not s:
                    resp = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32602, "message": "unknown skill"}}
                else:
                    resp = {"jsonrpc": "2.0", "id": rid, "result": {"content": [{"type": "text", "text": s["text"]}], "sha256": s["sha256"]}}
            else:
                resp = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "unknown tool"}}
        elif method == "resources/read":
            uri = params.get("uri", "")
            prefix = "skill://"
            if uri.startswith(prefix) and "/" in uri[len(prefix):]:
                sname, rel = uri[len(prefix):].split("/", 1)
                s = skills.get(sname)
                if s and rel in s["files"]:
                    resp = {"jsonrpc": "2.0", "id": rid, "result": {"contents": [{"uri": uri, "text": s["files"][rel]}]}}
                else:
                    resp = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32002, "message": "resource not found"}}
            else:
                resp = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32602, "message": "bad uri"}}
        else:
            resp = {"jsonrpc": "2.0", "id": rid, "error": {"code": -32601, "message": "method not found"}}
        sys.stdout.write(json.dumps(resp) + "\n")
        sys.stdout.flush()
    sys.exit(0)

sys.stderr.write("unsupported args\n")
sys.exit(2)
