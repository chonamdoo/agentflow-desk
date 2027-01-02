#!/usr/bin/env python3
import concurrent.futures
import hashlib
import importlib.util
import json
import os
import shutil
import socket
import sqlite3
import subprocess
import sys
import tarfile
import tempfile
import time

HERE = os.path.dirname(os.path.realpath(__file__))
HOSTCTL = f"{HERE}/afdesk-hostctl"
TOOL = f"{HERE}/afdesk-release.py"
VERSION = "0.7.14"
SCHEMA_SQL = "CREATE TABLE notes(id INTEGER PRIMARY KEY, body TEXT)"
MIGRATION = "20261107084614_init"
NEW_MIGRATION = "20261223000000_new"

spec = importlib.util.spec_from_file_location("afdesk_release", TOOL)
release_tool = importlib.util.module_from_spec(spec)
sys.dont_write_bytecode = True
spec.loader.exec_module(release_tool)

SERVER = r'''#!/usr/bin/env python3
import http.server, json, os, sqlite3, sys, uuid
root, port = os.environ["FAKE_ROOT"], int(os.environ["FAKE_PORT"])
here = os.path.dirname(os.path.realpath(__file__))
traits = json.load(open(f"{here}/drizzle/traits.json"))
version = json.load(open(f"{here}/release.json"))["version"]
home = f"{root}/home/afdesk/.agentflow-desk"
with open(f"{root}/opened.log", "a") as log:
    log.write(f"{traits['name']}\n")
if traits.get("crashBeforeDb"):
    sys.exit(1)
db = sqlite3.connect(f"{home}/agentflow.db", isolation_level=None)
known = {name for name in os.listdir(f"{here}/drizzle") if os.path.isdir(f"{here}/drizzle/{name}")}
applied = {row[0] for row in db.execute("SELECT name FROM __drizzle_migrations")}
if applied - known:
    sys.exit(78)
for name in sorted(known - applied):
    db.execute("INSERT INTO __drizzle_migrations(hash, name) VALUES (?, ?)", (name, name))
    db.execute("ALTER TABLE notes ADD COLUMN extra TEXT")
if traits.get("undeclared"):
    db.execute("CREATE TABLE IF NOT EXISTS surprise(id INTEGER)")
if traits.get("installOrigin"):
    db.execute(
        "INSERT OR IGNORE INTO desk_flags(key, value, updated_at) VALUES ('sessions_limit_resume_install_origin_v1', ?, 1)",
        (traits["installOrigin"],),
    )
if traits.get("writeSettings") is not None:
    settings_path = f"{home}/settings.json"
    if not os.path.exists(settings_path):
        with open(settings_path, "w", encoding="utf-8") as sf:
            json.dump(traits["writeSettings"], sf)
if traits.get("reconcileSettings") is not None:
    with open(f"{home}/settings.json", "w", encoding="utf-8") as sf:
        json.dump(traits["reconcileSettings"], sf)
    tables = {row[0] for row in db.execute("SELECT name FROM sqlite_master WHERE type='table'")}
    if "desk_flags" in tables:
        row = db.execute(
            "SELECT value FROM desk_flags WHERE key = 'sessions_limit_resume_settings_generation_v1'"
        ).fetchone()
        next_gen = int(row[0]) + 1 if row and row[0].isdigit() else 1
        db.execute(
            "INSERT INTO desk_flags(key, value, updated_at) VALUES ('sessions_limit_resume_settings_generation_v1', ?, 1) "
            "ON CONFLICT(key) DO UPDATE SET value=excluded.value",
            (str(next_gen),),
        )
        db.execute("DELETE FROM desk_flags WHERE key = 'sessions_limit_resume_rollback_v1'")
db.execute("INSERT INTO notes(body) VALUES (?)", (traits["name"],))
db.close()
if traits.get("crash"):
    sys.exit(1)
open(f"{home}/desk.server.lock", "w").write(f"{os.getpid()}\n")
instance = str(uuid.uuid4())
class Handler(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        mode = open(f"{root}/run/afdesk/mode").read().strip()
        ready = mode == "normal" and not traits.get("unready")
        body = json.dumps({"ready": ready, "version": traits.get("answers", version), "instanceId": instance}).encode()
        self.send_response(200 if ready else 503)
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)
    def log_message(self, *args):
        pass
class Server(http.server.HTTPServer):
    allow_reuse_address = True
Server(("127.0.0.1", port), Handler).serve_forever()
'''

HOST_CLI = r'''#!/usr/bin/env python3
import hashlib, json, os, shutil, sqlite3, sys
root = os.environ["FAKE_ROOT"]
here = os.path.dirname(os.path.realpath(__file__))
args = sys.argv[1:]
if args[:2] == ["host", "help"]:
    traits = json.load(open(f"{here}/drizzle/traits.json"))
    if traits.get("legacyRollbackCli"):
        print("Usage:\n  af-desk-host host prepare-legacy-rollback [--inspect | --verify-only | --plan-json <json>]")
        sys.exit(0)
    sys.exit(2)
home = args[args.index("--home") + 1]
if args[:2] == ["host", "check-db"]:
    known = args[args.index("--migrations-dir") + 1]
    db = sqlite3.connect(f"file:{home}/agentflow.db?mode=ro", uri=True)
    unknown = [row[0] for row in db.execute("SELECT name FROM __drizzle_migrations") if not os.path.isdir(f"{known}/{row[0]}")]
    if unknown:
        print(f"unknown: {unknown}", file=sys.stderr)
        sys.exit(78)
elif args[:2] == ["host", "restore"]:
    traits = json.load(open(f"{os.environ['AFDESK_MIGRATIONS_DIR']}/traits.json"))
    with open(f"{root}/restored.log", "a") as log:
        log.write(f"{traits['name']}\n")
    if os.path.exists(f"{root}/restore-fails"):
        sys.exit(1)
    shutil.copyfile(args[args.index("--backup") + 1], f"{home}/agentflow.db")
    if os.path.exists(f"{root}/restore-drifts"):
        sqlite3.connect(f"{home}/agentflow.db", isolation_level=None).execute("CREATE TABLE drift(id INTEGER)")
elif args[:2] == ["host", "prepare-legacy-rollback"]:
    traits = json.load(open(f"{here}/drizzle/traits.json"))
    if not traits.get("legacyRollbackCli"):
        sys.exit(2)
    if os.path.exists(f"{root}/rollback-cli-fails"):
        print("injected rollback cli failure", file=sys.stderr)
        sys.exit(1)
    lock_path = f"{home}/desk.server.lock"
    if os.path.exists(lock_path):
        try:
            pid = int(open(lock_path, encoding="utf-8").read().strip())
            os.kill(pid, 0)
            print(f"Cannot prepare legacy server rollback while Nara server is active (pid {pid})", file=sys.stderr)
            sys.exit(1)
        except (ValueError, ProcessLookupError, OSError):
            pass
    inspect = "--inspect" in args
    verify_only = "--verify-only" in args
    plan_arg = json.loads(args[args.index("--plan-json") + 1]) if "--plan-json" in args else None
    db_path = f"{home}/agentflow.db"
    settings_path = f"{home}/settings.json"
    ORIGIN_KEY = "sessions_limit_resume_install_origin_v1"
    GEN_KEY = "sessions_limit_resume_settings_generation_v1"
    REC_KEY = "sessions_limit_resume_rollback_v1"

    def read_flag(conn, key):
        row = conn.execute("SELECT value FROM desk_flags WHERE key = ?", (key,)).fetchone()
        return row[0] if row else None

    def compute_plan(origin):
        if origin not in ("new_install", "existing_install", "owner_confirmed"):
            raise RuntimeError("rollback_origin_unknown")
        if os.path.exists(settings_path):
            raw = json.load(open(settings_path, encoding="utf-8"))
            if not isinstance(raw, dict):
                raise RuntimeError("settings must be object")
        else:
            raw = {"version": 1}
        sessions = raw.get("sessions")
        if sessions is not None and not isinstance(sessions, dict):
            raise RuntimeError("sessions must be object")
        sessions = dict(sessions or {})
        auto_retry = sessions.get("autoRetry", True)
        if not isinstance(auto_retry, bool):
            raise RuntimeError("autoRetry must be bool")
        explicit_mode = "limitResumeMode" in sessions
        if explicit_mode:
            mode = sessions["limitResumeMode"]
            if mode not in ("manual", "notify", "auto_resume"):
                raise RuntimeError("invalid limitResumeMode")
        elif origin == "new_install":
            mode = "notify"
        elif origin == "owner_confirmed":
            mode = "manual"
        else:
            mode = "auto_resume" if auto_retry else "manual"
        combined = auto_retry and (mode == "auto_resume")
        legacy = dict(raw)
        legacy["version"] = 1
        legacy_sessions = dict(sessions)
        legacy_sessions["autoRetry"] = combined
        legacy_sessions.pop("limitResumeMode", None)
        legacy["sessions"] = legacy_sessions
        legacy_bytes = json.dumps(legacy, indent=2, sort_keys=True).encode("utf-8")
        sha = hashlib.sha256(legacy_bytes).hexdigest()
        return (
            {
                "origin": origin,
                "preRollbackAutoRetry": auto_retry,
                "preRollbackLimitResumeMode": mode,
                "preRollbackLimitResumeModeExplicit": explicit_mode,
                "combinedLegacyAutoRetry": combined,
                "expectedLegacySettingsSha256": sha,
            },
            legacy,
            legacy_bytes,
        )

    def verify_db(conn):
        raw_rec = read_flag(conn, REC_KEY)
        if not raw_rec:
            raise RuntimeError("missing rollback record")
        rec = json.loads(raw_rec)
        if not rec.get("active"):
            raise RuntimeError("inactive rollback record")
        if read_flag(conn, ORIGIN_KEY) != rec["origin"]:
            raise RuntimeError("origin mismatch")
        if int(read_flag(conn, GEN_KEY) or "0") != rec["settingsGeneration"]:
            raise RuntimeError("generation mismatch")
        baseline = rec["baselineEventsMaxSeq"]
        baseline_exists = (
            baseline > 0
            and conn.execute("SELECT 1 FROM events WHERE seq = ? LIMIT 1", (baseline,)).fetchone() is not None
        )
        max_seq = conn.execute("SELECT COALESCE(MAX(seq), 0) FROM events").fetchone()[0]
        if not baseline_exists or max_seq != baseline:
            raise RuntimeError("event baseline mismatch")
        data = open(settings_path, "rb").read()
        if hashlib.sha256(data).hexdigest() != rec["expectedLegacySettingsSha256"]:
            raise RuntimeError("settings digest mismatch")
        parsed = json.loads(data.decode("utf-8"))
        if parsed.get("version") != 1:
            raise RuntimeError("settings version mismatch")
        if parsed.get("sessions", {}).get("autoRetry") is not rec["combinedLegacyAutoRetry"]:
            raise RuntimeError("autoRetry mismatch")
        if "limitResumeMode" in parsed.get("sessions", {}):
            raise RuntimeError("leftover limitResumeMode")
        tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
        if rec["preRollbackLimitResumeMode"] != "auto_resume" and "session_limit_resumes" in tables:
            pending = conn.execute("SELECT COUNT(*) FROM session_limit_resumes WHERE resume_at IS NOT NULL").fetchone()[0]
            if pending > 0:
                raise RuntimeError("pending resumes remain")
        return rec

    try:
        conn = sqlite3.connect(db_path, isolation_level=None)
        if verify_only:
            rec = verify_db(conn)
            print(json.dumps({"ok": True, "verified": True, "record": rec}))
        elif inspect:
            existing = read_flag(conn, REC_KEY)
            if existing and json.loads(existing).get("active"):
                rec = verify_db(conn)
                plan = {
                    "origin": rec["origin"],
                    "preRollbackAutoRetry": rec["preRollbackAutoRetry"],
                    "preRollbackLimitResumeMode": rec["preRollbackLimitResumeMode"],
                    "preRollbackLimitResumeModeExplicit": rec["preRollbackLimitResumeModeExplicit"],
                    "combinedLegacyAutoRetry": rec["combinedLegacyAutoRetry"],
                    "expectedLegacySettingsSha256": rec["expectedLegacySettingsSha256"],
                }
            else:
                plan, _, _ = compute_plan(read_flag(conn, ORIGIN_KEY))
            print(json.dumps(plan))
        else:
            existing = read_flag(conn, REC_KEY)
            existing_rec = json.loads(existing) if existing else None
            record_matches = lambda rec, plan: (
                rec.get("origin") == plan.get("origin")
                and rec.get("preRollbackAutoRetry") is plan.get("preRollbackAutoRetry")
                and rec.get("preRollbackLimitResumeMode") == plan.get("preRollbackLimitResumeMode")
                and rec.get("preRollbackLimitResumeModeExplicit") is plan.get("preRollbackLimitResumeModeExplicit")
                and rec.get("combinedLegacyAutoRetry") is plan.get("combinedLegacyAutoRetry")
                and rec.get("expectedLegacySettingsSha256") == plan.get("expectedLegacySettingsSha256")
            )
            needs_reprepare = False
            if isinstance(existing_rec, dict) and existing_rec.get("active") is True and plan_arg is not None:
                raw_gen = read_flag(conn, GEN_KEY) or ""
                origin_ok = read_flag(conn, ORIGIN_KEY) == existing_rec.get("origin")
                gen_ok = raw_gen.isdigit() and int(raw_gen) == existing_rec.get("settingsGeneration")
                baseline = existing_rec.get("baselineEventsMaxSeq", 0)
                baseline_exists = (
                    isinstance(baseline, int)
                    and not isinstance(baseline, bool)
                    and baseline > 0
                    and conn.execute("SELECT 1 FROM events WHERE seq = ? LIMIT 1", (baseline,)).fetchone() is not None
                )
                max_seq = conn.execute("SELECT COALESCE(MAX(seq), 0) FROM events").fetchone()[0]
                disk_bytes = open(settings_path, "rb").read() if os.path.exists(settings_path) else None
                disk_matches = (
                    disk_bytes is not None
                    and hashlib.sha256(disk_bytes).hexdigest() == existing_rec.get("expectedLegacySettingsSha256")
                )
                needs_reprepare = (
                    origin_ok
                    and gen_ok
                    and record_matches(existing_rec, plan_arg)
                    and (not baseline_exists or max_seq > baseline or not disk_matches)
                )
            if isinstance(existing_rec, dict) and existing_rec.get("active") is True and not needs_reprepare:
                rec = verify_db(conn)
                if plan_arg is not None and not record_matches(rec, plan_arg):
                    raise RuntimeError("existing rollback record does not match plan")
                print(json.dumps({"ok": True, "verified": True, "closedUnconsentedExecResumes": 0, "record": rec}))
            else:
                if plan_arg is not None:
                    plan = plan_arg
                    origin = plan["origin"]
                    disk_bytes = open(settings_path, "rb").read() if os.path.exists(settings_path) else None
                    if disk_bytes is not None and hashlib.sha256(disk_bytes).hexdigest() == plan["expectedLegacySettingsSha256"]:
                        legacy = json.loads(disk_bytes.decode("utf-8"))
                        legacy_bytes = None
                    else:
                        computed, legacy, legacy_bytes = compute_plan(origin)
                        if computed != plan:
                            raise RuntimeError("settings changed since inspect")
                    cur_origin = read_flag(conn, ORIGIN_KEY)
                    if cur_origin is None:
                        conn.execute(
                            "INSERT INTO desk_flags(key, value, updated_at) VALUES (?, ?, 1)",
                            (ORIGIN_KEY, origin),
                        )
                    elif cur_origin != origin:
                        raise RuntimeError("origin mismatch")
                else:
                    origin = read_flag(conn, ORIGIN_KEY)
                    plan, legacy, legacy_bytes = compute_plan(origin)
                closed = 0
                tables = {r[0] for r in conn.execute("SELECT name FROM sqlite_master WHERE type='table'")}
                if plan["preRollbackLimitResumeMode"] != "auto_resume" and "session_limit_resumes" in tables:
                    cols = {r[1] for r in conn.execute("PRAGMA table_info('session_limit_resumes')")}
                    if "revision" in cols and "single_exec_grant" in cols:
                        cur = conn.execute(
                            "UPDATE session_limit_resumes SET resume_at = NULL, reason = 'setting_off', revision = 'closed', single_exec_grant = 0 WHERE resume_at IS NOT NULL"
                        )
                    else:
                        cur = conn.execute(
                            "UPDATE session_limit_resumes SET resume_at = NULL, reason = 'setting_off' WHERE resume_at IS NOT NULL"
                        )
                    closed = cur.rowcount
                gen = int(read_flag(conn, GEN_KEY) or "0") + 1
                conn.execute(
                    "INSERT INTO desk_flags(key, value, updated_at) VALUES (?, ?, 1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    (GEN_KEY, str(gen)),
                )
                cur = conn.execute(
                    "INSERT INTO events(session_id, type, payload, ts) VALUES (NULL, 'settings.updated', ?, '2026-12-31T00:00:00Z')",
                    (json.dumps({"settings": legacy}),),
                )
                seq = cur.lastrowid
                rec = {
                    "schema": 1,
                    "active": True,
                    "origin": plan["origin"],
                    "preRollbackAutoRetry": plan["preRollbackAutoRetry"],
                    "preRollbackLimitResumeMode": plan["preRollbackLimitResumeMode"],
                    "preRollbackLimitResumeModeExplicit": plan["preRollbackLimitResumeModeExplicit"],
                    "combinedLegacyAutoRetry": plan["combinedLegacyAutoRetry"],
                    "settingsGeneration": gen,
                    "baselineEventsMaxSeq": seq,
                    "expectedLegacySettingsSha256": plan["expectedLegacySettingsSha256"],
                    "recordedAt": "2026-12-31T00:00:00Z",
                }
                conn.execute(
                    "INSERT INTO desk_flags(key, value, updated_at) VALUES (?, ?, 1) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                    (REC_KEY, json.dumps(rec)),
                )
                if legacy_bytes is not None:
                    with open(settings_path, "wb") as sf:
                        sf.write(legacy_bytes)
                verified = verify_db(conn)
                print(json.dumps({"ok": True, "verified": True, "closedUnconsentedExecResumes": closed, "record": verified}))
        conn.close()
    except Exception as err:
        print(f"legacy rollback failed: {err}", file=sys.stderr)
        sys.exit(1)
else:
    sys.exit(2)
'''

SYSTEMCTL = r'''#!/bin/sh
root=$FAKE_ROOT
[ "$1" != --user ] || shift
echo "$*" >> "$root/systemctl.log"
pid=$(cat "$root/server.pid" 2>/dev/null)
alive() { [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; }
case "$*" in
  is-system-running) if [ -f "$root/shutting-down" ]; then echo stopping; else echo running; fi ;;
  is-active*) if [ -f "$root/user-manager" ]; then echo active; else echo inactive; fi ;;
  show*ActiveState*) if alive; then echo active; elif [ -n "$pid" ]; then echo failed; else echo inactive; fi ;;
  show*) if alive; then echo "$pid"; else echo 0; fi ;;
  stop*)
    [ -e "$root/var/lib/afdesk/deploy/server-hold" ] || echo "stopped without server-hold" >> "$root/systemctl.log"
    if [ ! -f "$root/stop-hangs" ]; then
      ! alive || kill -9 "$pid"
      while alive; do sleep 0.02; done
      rm -f "$root/server.pid"
    fi
    ;;
  start*)
    [ ! -f "$root/var/lib/afdesk/deploy/server-hold" ] || exit 0
    [ -f "$root/run/afdesk/start-ok" ] || exit 0
    ! alive || exit 0
    if [ -e "$root/opt/afdesk/current/af-desk-server" ]; then
      program=$(readlink "$root/opt/afdesk/current")/af-desk-server
    else
      program=$root/usr/local/bin/af-desk-server
    fi
    "$program" < /dev/null >> "$root/server.log" 2>&1 &
    mkdir -p "$root/proc/$!"
    ln -sfn "$program" "$root/proc/$!/exe"
    echo "$!" > "$root/server.pid"
    ;;
esac
exit 0
'''

SS = r'''#!/bin/sh
[ ! -f "$FAKE_ROOT/foreign-listener" ] || printf 'LISTEN 0 5 127.0.0.1:%s 0.0.0.0:* users:(("other",pid=1,fd=3))\n' "$FAKE_PORT"
pid=$(cat "$FAKE_ROOT/server.pid" 2>/dev/null || true)
[ -z "$pid" ] || ! kill -0 "$pid" 2>/dev/null || printf 'LISTEN 0 5 127.0.0.1:%s 0.0.0.0:* users:(("af-desk-server",pid=%s,fd=3))\n' "$FAKE_PORT" "$pid"
'''

RUNUSER = r'''#!/bin/sh
[ "$1 $3 $4 $5" = "-u -- env -i" ] || exit 99
shift 5
exec env -i FAKE_ROOT="$FAKE_ROOT" FAKE_PORT="$FAKE_PORT" "$@"
'''

SYSTEMD_RUN = r'''#!/usr/bin/env python3
import os, subprocess, sys
root, args = os.environ["FAKE_ROOT"], sys.argv[1:]
split = args.index("--")
options = args[:split]
with open(f"{root}/systemd-run.log", "a") as log:
    log.write(" ".join(options) + "\n")
code = subprocess.run(args[split + 1:]).returncode
after = next(value for value in options if value.startswith("--property=ExecStopPost=-")).split("=-", 1)[1]
settings = f"{root}/release-test.json"
import json
values = json.load(open(settings))
values.pop("killAt", None)
json.dump(values, open(settings, "w"))
if not os.path.exists(f"{root}/no-stop-post"):
    subprocess.run(["bash", *after.split()])
sys.exit(code if code > 0 else (1 if code else 0))
'''

AF = r'''#!/bin/sh
[ "$*" = "status --all --board" ] || exit 99
[ "$HOME" = "$FAKE_ROOT/home/afdesk" ] || exit 98
board=board.json
if [ -f "$FAKE_ROOT/af-called" ] && [ -f "$FAKE_ROOT/board-after-stop.json" ]; then board=board-after-stop.json; fi
touch "$FAKE_ROOT/af-called"
cat "$FAKE_ROOT/$board"
'''

IDLE_BOARD = {"projects": [{"board": {"runs": [{"id": "r1", "desired": "done"}, {"id": "r2", "desired": "aborted"}]}}]}
BUSY_BOARD = {"projects": [{"board": {"runs": [{"id": "r3", "desired": "running"}]}}]}


def write(path, content, mode=None):
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w", encoding="utf-8") as fh:
        fh.write(content if isinstance(content, str) else json.dumps(content))
    if mode:
        os.chmod(path, mode)


def free_port():
    with socket.socket() as probe:
        probe.bind(("127.0.0.1", 0))
        return probe.getsockname()[1]


class Desk:
    def __init__(self, base, name, setup=True):
        self.root = os.path.realpath(tempfile.mkdtemp(prefix=f"{name}-", dir=base))
        self.port = free_port()
        self.selected_home = f"{self.root}/opt/afdesk/releases"
        self.record_file = f"{self.root}/var/lib/afdesk/deploy/record.json"
        self.hold_file = f"{self.root}/var/lib/afdesk/deploy/server-hold"
        self.database = f"{self.root}/home/afdesk/.agentflow-desk/agentflow.db"
        self.env = {
            **os.environ,
            "PATH": f"{self.root}/bin:{os.environ['PATH']}",
            "FAKE_ROOT": self.root,
            "FAKE_PORT": str(self.port),
            "AFDESK_HOSTCTL_TEST_MODE": "1",
            "AFDESK_HOSTCTL_TEST_ROOT": self.root,
        }
        for tool, body in (
            ("systemctl", SYSTEMCTL), ("ss", SS), ("runuser", RUNUSER), ("systemd-run", SYSTEMD_RUN), ("af", AF),
        ):
            write(f"{self.root}/bin/{tool}", body, 0o755)
        write(f"{self.root}/etc/machine-id", "mid-1\n")
        write(f"{self.root}/mock-serial", "vol-1")
        write(f"{self.root}/var/lib/afdesk/binding.json", {"machineId": "mid-1", "dataVolumeSerial": "vol-1"})
        write(f"{self.root}/run/afdesk/mode", "normal\n")
        write(f"{self.root}/run/afdesk/start-ok", "ok\n")
        write(f"{self.root}/board.json", IDLE_BOARD)
        write(f"{self.root}/user-manager", "")
        os.makedirs(f"{self.root}/data")
        os.makedirs(os.path.dirname(self.database))
        self.settings()
        db = sqlite3.connect(self.database, isolation_level=None)
        db.execute("PRAGMA journal_mode=WAL")
        db.execute(SCHEMA_SQL)
        db.execute("CREATE TABLE __drizzle_migrations(id INTEGER PRIMARY KEY, hash TEXT, name TEXT)")
        db.execute("INSERT INTO __drizzle_migrations(hash, name) VALUES (?, ?)", (MIGRATION, MIGRATION))
        db.close()
        if setup:
            os.makedirs(self.selected_home)
            self.v1 = self.install("v1", 1)
            os.symlink(f"{self.selected_home}/{self.v1}", f"{self.root}/opt/afdesk/current")
            self.systemctl("start")

    def settings(self, **values):
        base = {"port": self.port, "attachPort": 1, "probeInterval": 0.05, "probeDeadline": 30, "stopWait": 0.2}
        write(f"{self.root}/release-test.json", {**base, **values})

    def systemctl(self, action):
        subprocess.run([f"{self.root}/bin/systemctl", "--user", action], env=self.env, check=True)

    def tree(self, name, build, version=VERSION, migrations=(MIGRATION,), target=None, **traits):
        tree = f"{self.root}/trees/{name}"
        shutil.rmtree(tree, ignore_errors=True)
        write(f"{tree}/af-desk-server", SERVER, 0o755)
        write(f"{tree}/af-desk-host", HOST_CLI, 0o755)
        write(f"{tree}/drizzle/traits.json", {"name": name, **traits})
        for migration in migrations:
            write(f"{tree}/drizzle/{migration}/migration.sql", f"-- {migration}\n")
        manifest = release_tool.build_manifest(
            tree, version, hashlib.sha1(name.encode()).hexdigest(), build, target or release_tool.machine_target()
        )
        release_tool.write_manifest(tree, manifest)
        return tree

    def bundle(self, name, build, edit=None, **traits):
        tree = self.tree(name, build, **traits)
        if edit:
            edit(tree)
        path = f"{self.root}/{name}.tar.gz"
        with tarfile.open(path, "w:gz") as archive:
            for entry in sorted(os.listdir(tree)):
                archive.add(f"{tree}/{entry}", arcname=entry)
        return path, release_tool.sha256_file(path)

    def install(self, name, build, **traits):
        path, digest = self.bundle(name, build, **traits)
        release = f"{traits.get('version', VERSION)}-{digest[:8]}"
        shutil.copytree(f"{self.root}/trees/{name}", f"{self.selected_home}/{release}")
        return release

    def hostctl(self, *args):
        return subprocess.run(["bash", HOSTCTL, *args], env=self.env, capture_output=True, text=True, timeout=300)

    def deploy(self, bundle):
        return self.hostctl("deploy", "--release", bundle[0], "--sha256", bundle[1])

    @property
    def selected(self):
        return os.path.basename(os.readlink(f"{self.root}/opt/afdesk/current"))

    @property
    def record(self):
        with open(self.record_file, encoding="utf-8") as fh:
            return json.load(fh)

    @property
    def running(self):
        try:
            with open(f"{self.root}/server.pid", encoding="utf-8") as fh:
                pid = int(fh.read())
            os.kill(pid, 0)
        except (OSError, ValueError):
            return None
        return os.path.basename(os.path.dirname(os.readlink(f"{self.root}/proc/{pid}/exe")))

    @property
    def mode(self):
        with open(f"{self.root}/run/afdesk/mode", encoding="utf-8") as fh:
            return fh.read().strip()

    @property
    def held(self):
        return os.path.exists(self.hold_file)

    def opened(self):
        try:
            with open(f"{self.root}/opened.log", encoding="utf-8") as fh:
                return fh.read().split()
        except FileNotFoundError:
            return []

    def notes(self):
        db = sqlite3.connect(self.database)
        try:
            return [row[0] for row in db.execute("SELECT body FROM notes ORDER BY id")]
        finally:
            db.close()

    def reboot(self):
        self.kill()
        shutil.rmtree(f"{self.root}/run/afdesk")
        done = self.hostctl("boot-guard")
        self.systemctl("start")
        return done

    def kill(self):
        hangs = f"{self.root}/stop-hangs"
        if os.path.exists(hangs):
            os.unlink(hangs)
        self.systemctl("stop")

    def name(self, bundle):
        return f"{VERSION}-{bundle[1][:8]}"


def expect(actual, wanted, detail=""):
    if actual != wanted:
        raise AssertionError(f"got {actual!r}, wanted {wanted!r} {detail}")


def expect_refused(desk, done, code):
    expect(done.returncode, 1, done.stderr)
    if code not in done.stderr:
        raise AssertionError(f"{code} is missing in: {done.stderr}")


def expect_untouched(desk):
    expect(desk.selected, desk.v1)
    expect(desk.running, desk.v1)
    expect(desk.held, False)
    expect(os.path.exists(desk.record_file), False)
    expect([name for name in os.listdir(desk.selected_home) if name != desk.v1], [])


def expect_ended(desk, phase, result, reason, selected):
    record = desk.record
    expect((record["phase"], record["result"], record["reason"]), (phase, result, reason))
    expect(desk.selected, selected)
    expect(desk.held, phase == "halted")
    expect(desk.running, None if phase == "halted" else selected)


def confirms_a_newer_release(desk):
    v2 = desk.bundle("v2", 2)
    done = desk.deploy(v2)
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "confirmed", None, desk.name(v2))
    expect(desk.record["verified"], True)
    expect(desk.record["fallback"]["release"], desk.v1)
    expect(desk.record["fallback"]["backup"], None)
    expect(os.listdir(f"{desk.root}/data/deploy-backups"), [])
    expect(os.stat(f"{desk.root}/data/deploy-backups").st_mode & 0o777, 0o700)
    text = json.dumps(desk.record)
    expect(desk.root in text or "/data" in text, False, text)
    status = json.loads(desk.hostctl("status", "--json").stdout)
    expect((status["deploy"]["selected"], status["deploy"]["phase"], status["deploy"]["result"]),
           (desk.name(v2), "settled", "confirmed"))
    done = desk.hostctl("rollback")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "normal")
    expect_refused(desk, desk.hostctl("rollback"), "no_previous_release")
    with open(f"{desk.root}/systemd-run.log", encoding="utf-8") as fh:
        options = fh.readline()
    for option in ("--wait", "--pipe", "--collect", "ExecStopPost=-", "deploy-recover"):
        expect(option in options, True, options)


def returns_when_the_new_release_does_not_start(desk):
    v2 = desk.bundle("v2", 2, crash=True)
    done = desk.deploy(v2)
    expect(done.returncode, 3, done.stderr)
    expect_ended(desk, "settled", "rolled_back", "not_confirmed", desk.v1)
    expect(desk.record["verified"], True)
    expect(os.listdir(f"{desk.root}/data/deploy-backups"), [])
    with urlopen(desk) as answer:
        expect(answer.status, 200)
    with open(f"{desk.root}/systemctl.log") as log:
        calls = log.read().splitlines()
    expect(calls.count("stop afdesk-server.service"), 2, calls)
    expect(calls.count("stopped without server-hold"), 0, calls)


def urlopen(desk):
    from urllib.request import urlopen as fetch

    return fetch(f"http://127.0.0.1:{desk.port}/readyz", timeout=3)


def returns_when_the_new_release_never_gets_ready(desk):
    desk.settings(probeDeadline=6)
    done = desk.deploy(desk.bundle("v2", 2, unready=True))
    expect(done.returncode, 3, done.stderr)
    expect_ended(desk, "settled", "rolled_back", "not_confirmed", desk.v1)


def does_not_trust_another_version_number(desk):
    desk.settings(probeDeadline=6)
    done = desk.deploy(desk.bundle("v2", 2, answers="0.0.1"))
    expect(done.returncode, 3, done.stderr)
    expect_ended(desk, "settled", "rolled_back", "not_confirmed", desk.v1)


def halts_when_the_release_has_a_migration(desk):
    v2 = desk.bundle("v2", 2, migrations=(MIGRATION, NEW_MIGRATION), crash=True)
    done = desk.deploy(v2)
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "migration_present", desk.name(v2))
    expect(desk.record["fallback"]["release"], desk.v1)
    expect(desk.opened(), ["v1", "v2"])
    backup = f"{desk.root}/data/deploy-backups/{desk.record['fallback']['backup']['file']}"
    expect(os.stat(backup).st_mode & 0o777, 0o600)
    desk.reboot()
    expect_ended(desk, "halted", None, "migration_present", desk.name(v2))
    expect(os.path.exists(f"{desk.root}/run/afdesk/start-ok"), True)

    done = desk.hostctl("rollback")
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "db_changed", desk.name(v2))
    expect(desk.opened(), ["v1", "v2"])

    done = desk.hostctl("rollback", "--restore-db")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect((desk.mode, desk.record["verified"]), ("boot-hold", False))
    expect(desk.record["fallback"]["backup"], None)
    with open(f"{desk.root}/restored.log", encoding="utf-8") as fh:
        expect(fh.read().split(), ["v1"])
    expect(desk.notes(), ["v1", "v1"])
    expect_refused(desk, desk.hostctl("rollback", "--restore-db"), "host_mode_not_normal")
    expect(desk.hostctl("resume").returncode, 0)
    expect(desk.mode, "normal")
    expect_refused(desk, desk.hostctl("rollback", "--restore-db"), "no_previous_release")


def halts_when_the_database_changed_without_a_migration(desk):
    v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
    done = desk.deploy(v2)
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "db_changed", desk.name(v2))
    kept = desk.record["fallback"]
    fixed = desk.bundle("v3", 3, undeclared=True)
    done = desk.deploy(fixed)
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "confirmed", None, desk.name(fixed))
    expect(desk.record["fallback"], {**kept, "backup": None})
    done = desk.hostctl("rollback")
    expect(done.returncode, 1, done.stderr)
    expect_ended(desk, "settled", "cancelled", "db_changed", desk.name(fixed))
    expect_refused(desk, desk.hostctl("rollback", "--restore-db"), "restore_not_allowed")


def a_failed_fix_keeps_the_first_backup(desk):
    desk.deploy(desk.bundle("v2", 2, undeclared=True, crash=True))
    kept = desk.record["fallback"]
    v3 = desk.bundle("v3", 3, crash=True)
    done = desk.deploy(v3)
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "db_changed", desk.name(v3))
    expect(desk.record["fallback"], kept)


def restore_problems_stay_halted(desk):
    v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
    desk.deploy(v2)
    write(f"{desk.root}/restore-fails", "")
    expect(desk.hostctl("rollback", "--restore-db").returncode, 4)
    expect_ended(desk, "halted", None, "db_changed", desk.name(v2))
    os.unlink(f"{desk.root}/restore-fails")
    write(f"{desk.root}/restore-drifts", "")
    expect(desk.hostctl("rollback", "--restore-db").returncode, 4)
    expect_ended(desk, "halted", None, "restore_mismatch", desk.name(v2))
    expect(desk.mode, "boot-hold")
    backup = f"{desk.root}/data/deploy-backups/{desk.record['fallback']['backup']['file']}"
    with open(backup, "ab") as fh:
        fh.write(b"x")
    os.unlink(f"{desk.root}/restored.log")
    expect(desk.hostctl("rollback", "--restore-db").returncode, 4)
    expect(os.path.exists(f"{desk.root}/restored.log"), False)
    expect(desk.opened(), ["v1", "v2"])


def halts_when_the_returned_release_fails_too(desk):
    v2 = desk.bundle("v2", 2, crash=True)
    traits = f"{desk.selected_home}/{desk.v1}/drizzle/traits.json"
    write(traits, {"name": "v1", "crash": True})
    done = desk.deploy(v2)
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "return_failed", desk.v1)
    expect(desk.opened(), ["v1", "v2", "v1"])
    write(traits, {"name": "v1"})
    done = desk.hostctl("rollback")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "boot-hold")


def refuses_while_a_run_is_active(desk):
    v2 = desk.bundle("v2", 2)
    for board in (BUSY_BOARD, {"projects": [{"error": "unreadable"}]}, {}, "not json"):
        write(f"{desk.root}/board.json", board)
        expect_refused(desk, desk.deploy(v2), "active_runs")
        expect_untouched(desk)


def cancels_when_a_run_starts_before_the_stop(desk):
    write(f"{desk.root}/board-after-stop.json", BUSY_BOARD)
    done = desk.deploy(desk.bundle("v2", 2))
    expect(done.returncode, 1, done.stderr)
    expect_ended(desk, "settled", "cancelled", "active_runs", desk.v1)
    expect(desk.record["verified"], True)
    expect(desk.opened(), ["v1", "v1"])


def cancels_when_the_server_does_not_stop(desk):
    write(f"{desk.root}/stop-hangs", "")
    done = desk.deploy(desk.bundle("v2", 2))
    expect(done.returncode, 1, done.stderr)
    expect_ended(desk, "settled", "cancelled", "stop_failed", desk.v1)
    os.unlink(f"{desk.root}/stop-hangs")
    write(f"{desk.root}/foreign-listener", "")
    desk.settings(probeDeadline=1)
    done = desk.deploy(desk.bundle("v2", 2))
    expect(done.returncode, 1, done.stderr)
    expect_ended(desk, "settled", "cancelled", "stop_failed", desk.v1)
    expect(desk.record["verified"], False)
    expect(desk.opened(), ["v1", "v1"])


def refuses_bad_bundles(desk):
    good = desk.bundle("v2", 2)
    expect_refused(desk, desk.deploy((good[0], "0" * 64)), "release_invalid")
    expect_refused(desk, desk.deploy((f"{desk.root}/none", good[1])), "release_invalid")
    expect_refused(desk, desk.deploy(desk.bundle("arch", 2, target="riscv64")), "release_invalid")

    def tamper(tree):
        with open(f"{tree}/af-desk-server", "a", encoding="utf-8") as fh:
            fh.write("\n")

    expect_refused(desk, desk.deploy(desk.bundle("tampered", 2, edit=tamper)), "release_invalid")
    expect_refused(desk, desk.deploy(desk.bundle("extra", 2, edit=lambda tree: write(f"{tree}/extra", "x"))), "release_invalid")
    expect_refused(
        desk, desk.deploy(desk.bundle("link", 2, edit=lambda tree: os.symlink("/etc/hosts", f"{tree}/link"))), "release_invalid"
    )
    escape = f"{desk.root}/escape.tar.gz"
    with tarfile.open(escape, "w:gz") as archive:
        archive.add(good[0], arcname="../escaped")
    expect_refused(desk, desk.deploy((escape, release_tool.sha256_file(escape))), "release_invalid")
    expect(os.path.exists(f"{desk.selected_home}/escaped"), False)
    expect_untouched(desk)


def refuses_what_the_contract_refuses(desk):
    expect_refused(desk, desk.deploy(desk.bundle("same", 1)), "release_not_newer")
    v2 = desk.bundle("v2", 2)
    expect_refused(desk, desk.hostctl("rollback"), "no_previous_release")
    expect_refused(desk, desk.hostctl("rollback", "--restore-db"), "no_previous_release")
    write(f"{desk.root}/run/afdesk/mode", "boot-hold\n")
    expect_refused(desk, desk.deploy(v2), "host_mode_not_normal")
    write(f"{desk.root}/run/afdesk/mode", "normal\n")
    expect_refused(desk, desk.deploy(desk.bundle("old-list", 3, migrations=("20261108000000_other",))), "unknown_migration")
    desk.settings(freeBytes=os.path.getsize(desk.database) * 2)
    expect_refused(desk, desk.deploy(v2), "insufficient_space")
    desk.settings()
    import fcntl

    with open(f"{desk.root}/var/lib/afdesk/deploy/lock", "a", encoding="utf-8") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        for args in (["rollback"], ["deploy", "--release", v2[0], "--sha256", v2[1]]):
            expect_refused(desk, desk.hostctl(*args), "deploy_in_progress")
        write(f"{desk.root}/run/afdesk/mode", "boot-hold\n")
        expect_refused(desk, desk.hostctl("resume"), "deploy_in_progress")
        write(f"{desk.root}/run/afdesk/mode", "normal\n")
    expect_untouched(desk)
    os.unlink(f"{desk.root}/opt/afdesk/current")
    expect_refused(desk, desk.deploy(v2), "layout_not_initialized")
    for args in (["deploy"], ["deploy", "--release", "x"], ["rollback", "--force"], ["deploy-recover", "x"]):
        expect(desk.hostctl(*args).returncode, 2)


def refuses_when_the_data_volume_has_no_serial(desk):
    write(f"{desk.root}/mock-serial", "")
    expect_refused(desk, desk.deploy(desk.bundle("v2", 2)), "data_volume_unreadable")
    expect_untouched(desk)
    write(f"{desk.root}/mock-serial", "vol-1")
    v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
    expect(desk.deploy(v2).returncode, 4)
    before = desk.record
    write(f"{desk.root}/mock-serial", "")
    expect_refused(desk, desk.hostctl("rollback", "--restore-db"), "data_volume_unreadable")
    expect(desk.record, before)
    write(f"{desk.root}/mock-serial", "vol-1")
    expect(desk.hostctl("rollback", "--restore-db").returncode, 0)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(os.listdir(f"{desk.root}/data/deploy-backups"), [])


def an_unfinished_deploy_blocks_everything_but_recover(desk):
    write(f"{desk.root}/no-stop-post", "")
    desk.settings(killAt=4)
    v2 = desk.bundle("v2", 2)
    expect(desk.deploy(v2).returncode, 1)
    expect(desk.record["phase"] in ("prepared", "stopping"), True)
    desk.settings()
    os.unlink(f"{desk.root}/no-stop-post")
    stopped = (desk.record, desk.held, desk.running)
    expect_refused(desk, desk.deploy(v2), "deploy_in_progress")
    expect_refused(desk, desk.hostctl("rollback"), "deploy_in_progress")
    expect((desk.record, desk.held, desk.running), stopped)
    write(f"{desk.root}/run/afdesk/mode", "boot-hold\n")
    expect_refused(desk, desk.hostctl("resume"), "deploy_in_progress")
    write(f"{desk.root}/run/afdesk/mode", "normal\n")
    write(f"{desk.root}/shutting-down", "")
    before = desk.record
    desk.hostctl("deploy-recover")
    expect(desk.record, before)
    os.unlink(f"{desk.root}/shutting-down")
    expect(desk.hostctl("deploy-recover").returncode, 0)
    expect_ended(desk, "settled", "cancelled", "interrupted", desk.v1)


def the_deploy_unit_recovers_its_own_deploy(desk):
    desk.settings(killAt=5)
    expect(desk.deploy(desk.bundle("v2", 2)).returncode, 1)
    expect_ended(desk, "settled", "cancelled", "interrupted", desk.v1)


def a_refused_command_leaves_a_broken_record_and_the_server_alone(desk):
    v2 = desk.bundle("v2", 2)
    write(desk.record_file, "{broken")
    for done in (desk.deploy(v2), desk.hostctl("rollback")):
        expect_refused(desk, done, "deploy_in_progress")
        expect((desk.running, desk.held), (desk.v1, False))
        with open(desk.record_file, encoding="utf-8") as fh:
            expect(fh.read(), "{broken")
    expect(desk.hostctl("deploy-recover").returncode, 4)
    expect_ended(desk, "halted", None, "record_unreadable", desk.v1)


def a_strange_lock_file_does_not_block_the_deploy_tool(desk):
    lock = f"{os.path.dirname(desk.database)}/desk.server.lock"
    host = release_tool.Host(desk.root, "vol-1")
    plain = f"{desk.root}/plain"
    write(plain, "1\n")
    makers = (
        lambda: os.mkfifo(lock), lambda: os.symlink("/dev/zero", lock), lambda: os.symlink(plain, lock),
        lambda: os.mkdir(lock), lambda: write(lock, "9" * 5000), lambda: write(lock, "4294967296\n"),
        lambda: write(lock, "\u00b2\n"), lambda: write(lock, ""),
    )
    for make in makers:
        if os.path.isdir(lock) and not os.path.islink(lock):
            os.rmdir(lock)
        elif os.path.lexists(lock):
            os.unlink(lock)
        make()
        try:
            alive = host.lock_owner_alive()
        except release_tool.HostError:
            continue
        raise AssertionError(f"the lock file was trusted: {alive}")
    os.unlink(lock)
    expect(host.lock_owner_alive(), False)
    write(lock, f"{os.getpid()}\n")
    expect(host.lock_owner_alive(), True)
    os.unlink(lock)
    os.mkfifo(lock)
    done = desk.deploy(desk.bundle("v2", 2))
    expect(done.returncode, 1, done.stderr)
    expect((desk.record["result"], desk.record["reason"], desk.selected), ("cancelled", "stop_failed", desk.v1))


def a_strange_backup_file_is_refused(desk):
    v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
    desk.deploy(v2)
    backup = f"{desk.root}/data/deploy-backups/{desk.record['fallback']['backup']['file']}"
    os.unlink(backup)
    os.mkfifo(backup)
    expect(desk.hostctl("rollback", "--restore-db").returncode, 4)
    expect_ended(desk, "halted", None, "db_changed", desk.name(v2))


def unusable_records_halt(desk):
    v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
    desk.deploy(v2)
    write(f"{desk.root}/mock-serial", "vol-2")
    expect(desk.hostctl("deploy-recover").returncode, 4)
    expect_ended(desk, "halted", None, "data_volume_changed", desk.name(v2))
    expect(desk.record["fallback"], None)
    expect_refused(desk, desk.hostctl("rollback"), "no_previous_release")
    write(desk.record_file, "{broken")
    expect_refused(desk, desk.hostctl("rollback"), "deploy_in_progress")
    expect(json.loads(desk.hostctl("status", "--json").stdout)["deploy"]["reason"], "record_unreadable")
    expect(desk.hostctl("deploy-recover").returncode, 4)
    expect_ended(desk, "halted", None, "record_unreadable", desk.name(v2))
    v3 = desk.bundle("v3", 3)
    expect(desk.deploy(v3).returncode, 0)
    expect_ended(desk, "settled", "confirmed", None, desk.name(v3))
    expect(desk.record["fallback"]["release"], desk.name(v2))


def quarantine_keeps_the_record(desk):
    v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
    desk.deploy(v2)
    before = desk.record
    write(f"{desk.root}/mock-serial", "vol-2")
    desk.reboot()
    expect((desk.mode, desk.record, desk.held), ("quarantine", before, True))
    expect_refused(desk, desk.hostctl("deploy-recover"), "host_mode_not_normal")
    expect(desk.hostctl("adopt-begin", "--original-retired", "i-old").returncode, 0)
    expect(desk.hostctl("adopt-commit").returncode, 0)
    expect((desk.mode, desk.record["reason"], desk.held), ("boot-hold", "data_volume_changed", True))
    expect(os.path.exists(f"{desk.root}/run/afdesk/start-ok"), True)


def a_failed_recovery_does_not_open_the_gate(desk):
    write(f"{desk.root}/no-stop-post", "")
    desk.settings(killAt=2)
    desk.deploy(desk.bundle("v2", 2))
    desk.settings()
    os.chmod(os.path.dirname(desk.record_file), 0o500)
    try:
        expect(desk.reboot().returncode != 0, True)
        expect(os.path.exists(f"{desk.root}/run/afdesk/start-ok"), False)
        expect(desk.running, None)
    finally:
        os.chmod(os.path.dirname(desk.record_file), 0o755)


def moves_the_installed_server_into_the_layout(desk):
    shutil.copytree(desk.tree("old", 0), f"{desk.root}/usr/local/bin", dirs_exist_ok=True)
    shutil.move(f"{desk.root}/usr/local/bin/drizzle", f"{desk.root}/usr/local/drizzle")
    os.makedirs(f"{desk.root}/usr/local/bin/drizzle")
    write(f"{desk.root}/usr/local/bin/drizzle/traits.json", {"name": "old"})
    os.makedirs(f"{desk.root}/usr/local/bin/drizzle/{MIGRATION}")
    desk.systemctl("start")
    for _ in range(200):
        try:
            urlopen(desk).close()
            break
        except OSError:
            time.sleep(0.02)

    def layout(*args):
        return subprocess.run(
            [sys.executable, "-I", TOOL, "--test-root", desk.root, "--serial", "vol-1", "init-layout", *args],
            env=desk.env, capture_output=True, text=True, timeout=60,
        )

    write(f"{desk.root}/board.json", BUSY_BOARD)
    expect_refused(desk, layout(), "active_runs")
    expect(os.path.lexists(f"{desk.root}/opt/afdesk/current"), False)
    expect(desk.running is not None, True)
    write(f"{desk.root}/board.json", IDLE_BOARD)
    done = layout()
    expect(done.returncode, 0, done.stderr)
    manifest = json.load(open(f"{desk.selected_home}/{desk.selected}/release.json", encoding="utf-8"))
    expect((manifest["version"], manifest["gitSha"], manifest["buildNumber"]), (VERSION, None, 0))
    for name in ("af-desk-server", "af-desk-host"):
        expect(os.readlink(f"{desk.root}/usr/local/bin/{name}"), f"{desk.root}/opt/afdesk/current/{name}")
    expect(os.path.exists(f"{desk.root}/usr/local/drizzle"), False)
    first = desk.selected
    expect(layout().returncode, 0)
    expect(desk.selected, first)
    desk.systemctl("start")
    done = desk.deploy(desk.bundle("v2", 2, crash=True))
    expect(done.returncode, 3, done.stderr)
    expect(desk.running, first)


def installs_the_first_release_of_a_new_host(desk):
    os.unlink(f"{desk.root}/user-manager")
    tree = f"{desk.root}/packed"
    source = desk.tree("first", 1)
    hashes = []
    for folder, moment in ((tree, 1_700_000_000), (f"{desk.root}/again", 1_800_000_000)):
        for name in ("af-desk-server", "af-desk-host", f"drizzle/{MIGRATION}/migration.sql"):
            os.utime(f"{source}/{name}", (moment, moment))
        pack = subprocess.run(
            [sys.executable, "-I", TOOL, "pack", "--server", f"{source}/af-desk-server",
             "--host-cli", f"{source}/af-desk-host", "--migrations", f"{source}/drizzle", "--version", VERSION,
             "--git-sha", "a" * 40, "--build-number", "7", "--tree", folder, "--bundle", f"{folder}.tar.gz"],
            capture_output=True, text=True,
        )
        expect(pack.returncode, 0, pack.stderr)
        expect(pack.stdout.strip(), release_tool.sha256_file(f"{folder}.tar.gz"))
        hashes.append(pack.stdout.strip())
        time.sleep(1.1)
    expect(hashes[0], hashes[1])
    lock = f"{desk.root}/var/lib/afdesk/deploy/lock"
    write(lock, "")
    script = f'exec 9>>"{lock}"; "$0" -I "$1" --test-root "{desk.root}" init-layout --lock-fd 9 --first-release "{tree}"'
    done = subprocess.run(["bash", "-c", script, sys.executable, TOOL], env=desk.env, capture_output=True, text=True)
    expect(done.returncode, 0, done.stderr)
    manifest = json.load(open(f"{desk.selected_home}/{desk.selected}/release.json", encoding="utf-8"))
    expect(manifest["buildNumber"], 7)


def killed_deploy(base, name, step, traits, reboot, again=None):
    desk = Desk(base, name)
    try:
        write(f"{desk.root}/no-stop-post", "")
        v2 = desk.bundle("v2", 2, **traits)
        desk.settings(killAt=step)
        first = desk.deploy(v2)
        desk.settings()
        if not os.path.exists(desk.record_file):
            raise AssertionError(first.stderr)
        finished = desk.record["phase"] in ("settled", "halted")
        if again:
            desk.settings(killAt=again)
            desk.reboot() if reboot else desk.hostctl("deploy-recover")
            desk.settings()
        done = desk.reboot() if reboot else desk.hostctl("deploy-recover")
        record = desk.record
        expect(done.returncode in (0, 4), True, done.stderr)
        expect(record["phase"] in ("settled", "halted"), True, done.stderr)
        halted = record["phase"] == "halted"
        expect(desk.held, halted)
        expect(desk.running, None if halted else desk.selected, done.stderr)
        expect(desk.selected in (desk.v1, desk.name(v2)), True)
        if record["result"] == "confirmed":
            expect(desk.selected, desk.name(v2))
        if record["result"] in ("cancelled", "rolled_back"):
            expect(desk.selected, desk.v1)
        changed = traits.get("undeclared") or traits.get("migrations")
        if changed and "v2" in desk.opened():
            expect(desk.opened()[-1], "v2")
        again_done = desk.hostctl("deploy-recover")
        expect({**desk.record}, record, again_done.stderr)
        return finished
    finally:
        desk.kill()


def killed_restore(base, name, step, reboot):
    desk = Desk(base, name)
    try:
        v2 = desk.bundle("v2", 2, undeclared=True, crash=True)
        desk.deploy(v2)
        write(f"{desk.root}/no-stop-post", "")
        desk.settings(killAt=step)
        desk.hostctl("rollback", "--restore-db")
        desk.settings()
        finished = desk.record["phase"] == "settled"
        desk.reboot() if reboot else desk.hostctl("deploy-recover")
        if desk.record["phase"] == "halted":
            expect(desk.running, None)
            expect(desk.record["fallback"]["backup"] is not None, True)
            done = desk.hostctl("rollback", "--restore-db")
            expect(done.returncode, 0, done.stderr)
        expect_ended(desk, "settled", "rolled_back", None, desk.v1)
        expect(desk.mode, "boot-hold")
        return finished
    finally:
        desk.kill()


def seed_limit_resume_tables(desk, with_pending=True):
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        db.execute("CREATE TABLE IF NOT EXISTS desk_flags(key TEXT PRIMARY KEY, value TEXT NOT NULL, updated_at INTEGER NOT NULL)")
        db.execute("CREATE TABLE IF NOT EXISTS events(seq INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT, type TEXT NOT NULL, payload TEXT NOT NULL, ts TEXT NOT NULL)")
        db.execute(
            "CREATE TABLE IF NOT EXISTS session_limit_resumes("
            "session_id TEXT PRIMARY KEY NOT NULL, failed_turn_id TEXT NOT NULL, "
            "resume_at TEXT, reason TEXT)"
        )
        if with_pending:
            db.execute(
                "INSERT OR REPLACE INTO session_limit_resumes(session_id, failed_turn_id, resume_at, reason) "
                "VALUES ('sess-1', 'turn-1', '2027-01-01T00:00:00Z', NULL)"
            )
    finally:
        db.close()


def read_desk_flag(desk, key):
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        row = db.execute("SELECT value FROM desk_flags WHERE key = ?", (key,)).fetchone()
        return row[0] if row else None
    finally:
        db.close()


def read_settings_file(desk):
    with open(f"{os.path.dirname(desk.database)}/settings.json", encoding="utf-8") as fh:
        return json.load(fh)


def legacy_rollback_converts_settings_and_verifies_before_starting_old_server(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    v2 = desk.bundle(
        "v2",
        2,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    expect(desk.deploy(v2).returncode, 0)
    done = desk.hostctl("rollback")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    settings = read_settings_file(desk)
    expect(settings["version"], 1)
    expect(settings["sessions"]["autoRetry"], False)
    expect("limitResumeMode" in settings["sessions"], False)
    rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect((rec["active"], rec["origin"], rec["combinedLegacyAutoRetry"]), (True, "new_install", False))
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        row = db.execute("SELECT resume_at, reason FROM session_limit_resumes WHERE session_id='sess-1'").fetchone()
    finally:
        db.close()
    expect(row, (None, "setting_off"))
    expect(os.path.exists(f"{desk.root}/var/lib/afdesk/deploy/legacy-rollback.json"), False)


def deploy_auto_rollback_converts_and_verifies_for_legacy_server(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    v2 = desk.bundle(
        "v2",
        2,
        crash=True,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    done = desk.deploy(v2)
    expect(done.returncode, 3, done.stderr)
    expect_ended(desk, "settled", "rolled_back", "not_confirmed", desk.v1)
    settings = read_settings_file(desk)
    expect(settings["sessions"]["autoRetry"], False)
    expect("limitResumeMode" in settings["sessions"], False)
    rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect((rec["active"], rec["combinedLegacyAutoRetry"]), (True, False))


def restore_db_rollback_preserves_rollback_record_and_origin_after_restore(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    v2 = desk.bundle(
        "v2",
        2,
        migrations=(MIGRATION, NEW_MIGRATION),
        crash=True,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    expect(desk.deploy(v2).returncode, 4)
    expect_ended(desk, "halted", None, "migration_present", desk.name(v2))
    done = desk.hostctl("rollback", "--restore-db")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "boot-hold")
    settings = read_settings_file(desk)
    expect(settings["sessions"]["autoRetry"], False)
    expect("limitResumeMode" in settings["sessions"], False)
    expect(read_desk_flag(desk, "sessions_limit_resume_install_origin_v1"), "new_install")
    rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect((rec["active"], rec["origin"], rec["combinedLegacyAutoRetry"]), (True, "new_install", False))
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        row = db.execute("SELECT resume_at, reason FROM session_limit_resumes WHERE session_id='sess-1'").fetchone()
    finally:
        db.close()
    expect(row, (None, "setting_off"))
    expect(os.path.exists(f"{desk.root}/var/lib/afdesk/deploy/legacy-rollback.json"), False)


def legacy_rollback_failures_halt_without_starting_old_server(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    v2 = desk.bundle(
        "v2",
        2,
        legacyRollbackCli=True,
        installOrigin="existing_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "manual"}},
    )
    expect(desk.deploy(v2).returncode, 0)
    settings_path = f"{os.path.dirname(desk.database)}/settings.json"
    bad_raw = '{"version":1,"sessions":{"autoRetry":"bad"}}'
    write(settings_path, bad_raw)
    opened_before = desk.opened()
    done = desk.hostctl("rollback")
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "return_failed", desk.name(v2))
    expect(open(settings_path, encoding="utf-8").read(), bad_raw)
    expect(desk.opened(), opened_before)

    write(settings_path, {"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "manual"}})
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        db.execute("DELETE FROM desk_flags WHERE key='sessions_limit_resume_install_origin_v1'")
    finally:
        db.close()
    done = desk.hostctl("rollback")
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "return_failed", desk.name(v2))
    expect(desk.opened(), opened_before)

    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        db.execute(
            "INSERT INTO desk_flags(key, value, updated_at) VALUES ('sessions_limit_resume_install_origin_v1', 'existing_install', 1)"
        )
    finally:
        db.close()
    write(f"{desk.root}/no-stop-post", "")
    desk.settings(killAt=7)
    desk.hostctl("rollback")
    desk.settings()
    os.unlink(f"{desk.root}/no-stop-post")
    expect(desk.record["phase"], "returning")
    expect(desk.selected, desk.v1)
    write(settings_path, {"version": 1, "sessions": {"autoRetry": True}})
    done = desk.hostctl("deploy-recover")
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "return_failed", desk.v1)
    expect(desk.opened(), opened_before)


def missing_rollback_cli_with_limit_resume_state_halts(desk):
    seed_limit_resume_tables(desk, with_pending=False)
    v2 = desk.bundle(
        "v2",
        2,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    expect(desk.deploy(v2).returncode, 0)
    opened_before = desk.opened()
    done = desk.hostctl("rollback")
    expect(done.returncode, 4, done.stderr)
    expect_ended(desk, "halted", None, "return_failed", desk.name(v2))
    expect(desk.opened(), opened_before)


def interrupted_returning_after_select_verifies_via_saved_helper(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    v2 = desk.bundle(
        "v2",
        2,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    expect(desk.deploy(v2).returncode, 0)
    write(f"{desk.root}/no-stop-post", "")
    desk.settings(killAt=8)
    desk.hostctl("rollback")
    desk.settings()
    os.unlink(f"{desk.root}/no-stop-post")
    expect(desk.record["phase"], "returning")
    expect(desk.selected, desk.v1)
    done = desk.hostctl("deploy-recover")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(read_settings_file(desk)["sessions"]["autoRetry"], False)


def crash_before_db_open_returns_to_legacy_for_deploy_rollback_and_restore(desk):
    seed_limit_resume_tables(desk, with_pending=False)
    v2_same = desk.bundle("v2same", 2, crashBeforeDb=True, legacyRollbackCli=True)
    done = desk.deploy(v2_same)
    expect(done.returncode, 3, done.stderr)
    expect_ended(desk, "settled", "rolled_back", "not_confirmed", desk.v1)

    v2_mig = desk.bundle(
        "v2mig",
        3,
        migrations=(MIGRATION, NEW_MIGRATION),
        crashBeforeDb=True,
        legacyRollbackCli=True,
    )
    expect(desk.deploy(v2_mig).returncode, 4)
    expect_ended(desk, "halted", None, "migration_present", desk.name(v2_mig))
    done = desk.hostctl("rollback")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.hostctl("resume").returncode, 0)

    v2_mig2 = desk.bundle(
        "v2mig2",
        4,
        migrations=(MIGRATION, NEW_MIGRATION),
        crashBeforeDb=True,
        legacyRollbackCli=True,
    )
    expect(desk.deploy(v2_mig2).returncode, 4)
    expect_ended(desk, "halted", None, "migration_present", desk.name(v2_mig2))
    done = desk.hostctl("rollback", "--restore-db")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "boot-hold")


def wait_ready(desk):
    for _ in range(200):
        try:
            urlopen(desk).close()
            return
        except OSError:
            time.sleep(0.02)
    raise AssertionError("server did not become ready in time")


def max_event_seq(desk):
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        return db.execute("SELECT COALESCE(MAX(seq), 0) FROM events").fetchone()[0]
    finally:
        db.close()


def post_start_return_recovery_and_subsequent_failed_deploy_succeed(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    split_settings = {"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}}
    v2 = desk.bundle(
        "v2",
        2,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings=split_settings,
    )
    expect(desk.deploy(v2).returncode, 0)

    write(f"{desk.root}/no-stop-post", "")
    desk.settings(killAt=10)
    desk.hostctl("rollback")
    desk.settings()
    os.unlink(f"{desk.root}/no-stop-post")
    wait_ready(desk)
    expect(desk.record["phase"], "returning")
    expect(desk.running, desk.v1)
    rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect(max_event_seq(desk), rec["baselineEventsMaxSeq"])
    done = desk.hostctl("deploy-recover")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.running, desk.v1)

    v3 = desk.bundle("v3", 3, crashBeforeDb=True, legacyRollbackCli=True)
    done = desk.deploy(v3)
    expect(done.returncode, 3, done.stderr)
    expect_ended(desk, "settled", "rolled_back", "not_confirmed", desk.v1)
    expect(read_settings_file(desk)["sessions"]["autoRetry"], False)
    rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect((rec["active"], rec["combinedLegacyAutoRetry"]), (True, False))

    v4 = desk.bundle(
        "v4",
        4,
        migrations=(MIGRATION, NEW_MIGRATION),
        crash=True,
        legacyRollbackCli=True,
        reconcileSettings=split_settings,
    )
    expect(desk.deploy(v4).returncode, 4)
    expect_ended(desk, "halted", None, "migration_present", desk.name(v4))
    done = desk.hostctl("rollback", "--restore-db")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "boot-hold")
    settings = read_settings_file(desk)
    expect(settings["sessions"]["autoRetry"], False)
    expect("limitResumeMode" in settings["sessions"], False)
    next_rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect((next_rec["active"], next_rec["combinedLegacyAutoRetry"]), (True, False))
    expect(next_rec["baselineEventsMaxSeq"] > rec["baselineEventsMaxSeq"], True)
    expect(desk.hostctl("resume").returncode, 0)

    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        db.execute("DELETE FROM events WHERE seq <= ?", (next_rec["baselineEventsMaxSeq"],))
    finally:
        db.close()

    v5 = desk.bundle(
        "v5",
        5,
        migrations=(MIGRATION, NEW_MIGRATION),
        crash=True,
        legacyRollbackCli=True,
        reconcileSettings=split_settings,
    )
    expect(desk.deploy(v5).returncode, 4)
    expect_ended(desk, "halted", None, "migration_present", desk.name(v5))
    done = desk.hostctl("rollback", "--restore-db")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "boot-hold")
    settings = read_settings_file(desk)
    expect(settings["sessions"]["autoRetry"], False)
    expect("limitResumeMode" in settings["sessions"], False)
    pruned_rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect((pruned_rec["active"], pruned_rec["combinedLegacyAutoRetry"]), (True, False))
    expect(pruned_rec["baselineEventsMaxSeq"] > next_rec["baselineEventsMaxSeq"], True)
    db = sqlite3.connect(desk.database, isolation_level=None)
    try:
        row = db.execute("SELECT resume_at, reason FROM session_limit_resumes WHERE session_id='sess-1'").fetchone()
    finally:
        db.close()
    expect(row, (None, "setting_off"))


def post_start_return_reboot_after_legacy_events_recovers(desk):
    seed_limit_resume_tables(desk, with_pending=True)
    v2 = desk.bundle(
        "v2",
        2,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    expect(desk.deploy(v2).returncode, 0)

    write(f"{desk.root}/no-stop-post", "")
    desk.settings(killAt=10)
    desk.hostctl("rollback")
    desk.settings()
    os.unlink(f"{desk.root}/no-stop-post")
    wait_ready(desk)
    expect(desk.record["phase"], "returning")
    expect(desk.running, desk.v1)
    rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
    expect(max_event_seq(desk), rec["baselineEventsMaxSeq"])
    done = desk.reboot()
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.v1)
    expect(desk.mode, "boot-hold")
    expect(read_settings_file(desk)["sessions"]["autoRetry"], False)


def rollback_between_limit_resume_aware_releases_preserves_split_settings(desk):
    seed_limit_resume_tables(desk, with_pending=False)
    v2 = desk.bundle(
        "v2",
        2,
        legacyRollbackCli=True,
        installOrigin="new_install",
        writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
    )
    expect(desk.deploy(v2).returncode, 0)
    v3 = desk.bundle("v3", 3, legacyRollbackCli=True)
    expect(desk.deploy(v3).returncode, 0)
    done = desk.hostctl("rollback")
    expect(done.returncode, 0, done.stderr)
    expect_ended(desk, "settled", "rolled_back", None, desk.name(v2))
    settings = read_settings_file(desk)
    expect(settings["sessions"]["autoRetry"], True)
    expect(settings["sessions"]["limitResumeMode"], "notify")
    expect(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"), None)


def killed_legacy_restore(base, name, step, reboot):
    desk = Desk(base, name)
    try:
        seed_limit_resume_tables(desk, with_pending=True)
        v2 = desk.bundle(
            "v2",
            2,
            migrations=(MIGRATION, NEW_MIGRATION),
            crash=True,
            legacyRollbackCli=True,
            installOrigin="new_install",
            writeSettings={"version": 1, "sessions": {"autoRetry": True, "limitResumeMode": "notify"}},
        )
        expect(desk.deploy(v2).returncode, 4)
        write(f"{desk.root}/no-stop-post", "")
        desk.settings(killAt=step)
        desk.hostctl("rollback", "--restore-db")
        desk.settings()
        finished = desk.record["phase"] == "settled"
        desk.reboot() if reboot else desk.hostctl("deploy-recover")
        if desk.record["phase"] == "halted":
            expect(desk.running, None)
            expect(desk.record["fallback"]["backup"] is not None, True)
            done = desk.hostctl("rollback", "--restore-db")
            expect(done.returncode, 0, done.stderr)
        expect_ended(desk, "settled", "rolled_back", None, desk.v1)
        expect(desk.mode, "boot-hold")
        settings = read_settings_file(desk)
        expect(settings["sessions"]["autoRetry"], False)
        expect("limitResumeMode" in settings["sessions"], False)
        rec = json.loads(read_desk_flag(desk, "sessions_limit_resume_rollback_v1"))
        expect((rec["active"], rec["origin"], rec["combinedLegacyAutoRetry"]), (True, "new_install", False))
        return finished
    finally:
        desk.kill()


SCENARIOS = (
    confirms_a_newer_release,
    returns_when_the_new_release_does_not_start,
    returns_when_the_new_release_never_gets_ready,
    does_not_trust_another_version_number,
    halts_when_the_release_has_a_migration,
    halts_when_the_database_changed_without_a_migration,
    a_failed_fix_keeps_the_first_backup,
    restore_problems_stay_halted,
    halts_when_the_returned_release_fails_too,
    refuses_while_a_run_is_active,
    cancels_when_a_run_starts_before_the_stop,
    cancels_when_the_server_does_not_stop,
    refuses_bad_bundles,
    refuses_what_the_contract_refuses,
    refuses_when_the_data_volume_has_no_serial,
    an_unfinished_deploy_blocks_everything_but_recover,
    the_deploy_unit_recovers_its_own_deploy,
    a_refused_command_leaves_a_broken_record_and_the_server_alone,
    a_strange_lock_file_does_not_block_the_deploy_tool,
    a_strange_backup_file_is_refused,
    unusable_records_halt,
    quarantine_keeps_the_record,
    a_failed_recovery_does_not_open_the_gate,
    legacy_rollback_converts_settings_and_verifies_before_starting_old_server,
    deploy_auto_rollback_converts_and_verifies_for_legacy_server,
    restore_db_rollback_preserves_rollback_record_and_origin_after_restore,
    legacy_rollback_failures_halt_without_starting_old_server,
    missing_rollback_cli_with_limit_resume_state_halts,
    interrupted_returning_after_select_verifies_via_saved_helper,
    crash_before_db_open_returns_to_legacy_for_deploy_rollback_and_restore,
    post_start_return_recovery_and_subsequent_failed_deploy_succeed,
    post_start_return_reboot_after_legacy_events_recovers,
    rollback_between_limit_resume_aware_releases_preserves_split_settings,
)
FIRST_RELEASE = (moves_the_installed_server_into_the_layout, installs_the_first_release_of_a_new_host)
KILLED = {
    "good release": {},
    "release that does not start": {"crash": True},
    "release with a migration": {"migrations": (MIGRATION, NEW_MIGRATION), "crash": True},
    "release that changes the database": {"undeclared": True, "crash": True},
}


def run_scenario(base, scenario, setup):
    desk = Desk(base, "s", setup)
    try:
        scenario(desk)
    finally:
        desk.kill()


def every_step(attempt, limit=40):
    for step in range(1, limit):
        if attempt(step):
            return step
    raise AssertionError(f"the command did not finish within {limit} steps")


def main():
    base = tempfile.mkdtemp(prefix="afdesk-release-")
    passed = failed = 0
    try:
        with concurrent.futures.ThreadPoolExecutor(max_workers=min(12, (os.cpu_count() or 4))) as pool:
            jobs = {}
            for scenario in SCENARIOS:
                jobs[pool.submit(run_scenario, base, scenario, True)] = scenario.__name__
            for scenario in FIRST_RELEASE:
                jobs[pool.submit(run_scenario, base, scenario, False)] = scenario.__name__
            for title, traits in KILLED.items():
                for reboot in (False, True):
                    way = "reboot" if reboot else "deploy-recover"
                    attempt = lambda step, t=traits, r=reboot: killed_deploy(base, "k", step, t, r)
                    jobs[pool.submit(every_step, attempt)] = f"{title}: killed at every step, then {way}"
            for reboot in (False, True):
                way = "reboot" if reboot else "deploy-recover"
                attempt = lambda step, r=reboot: killed_restore(base, "r", step, r)
                jobs[pool.submit(every_step, attempt)] = f"restore: killed at every step, then {way}"
                legacy_attempt = lambda step, r=reboot: killed_legacy_restore(base, "lr", step, r)
                jobs[pool.submit(every_step, legacy_attempt)] = f"legacy restore: killed at every step, then {way}"
            for again in range(1, 8):
                jobs[pool.submit(killed_deploy, base, "a", 9, {"crash": True}, again % 2 == 0, again)] = (
                    f"recovery itself killed at step {again}, then recovered"
                )
            for job in concurrent.futures.as_completed(jobs):
                label = f"afdesk-release: {jobs[job].replace('_', ' ')}"
                error = job.exception()
                if error:
                    failed += 1
                    print(f"FAIL: {label}: {error!r}", file=sys.stderr)
                else:
                    passed += 1
                    print(f"PASS: {label}")
    finally:
        shutil.rmtree(base, ignore_errors=True)
    print(f"Release summary: passed={passed} failed={failed}")
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
