#!/usr/bin/env python3
import argparse
import datetime
import fcntl
import gzip
import hashlib
import http.client
import json
import os
import platform
import pwd
import re
import secrets
import shutil
import signal
import sqlite3
import stat
import subprocess
import sys
import syslog
import tarfile
import time

SCHEMA = 1
EXIT_OK = 0
EXIT_REFUSED = 1
EXIT_RETURNED = 3
EXIT_HALTED = 4
EXIT_UNKNOWN_MIGRATIONS = 78

SERVER = "af-desk-server"
HOST_CLI = "af-desk-host"
UNIT = "afdesk-server.service"
DESK_USER = "afdesk"
ENDED = ("settled", "halted")
PHASES = ("prepared", "stopping", "backed_up", "starting", "returning", *ENDED)
KINDS = ("deploy", "rollback", "restore_db")
RESULTS = ("confirmed", "rolled_back", "cancelled")
HEX64 = re.compile(r"[0-9a-f]{64}")
GIT_SHA = re.compile(r"[0-9a-f]{40}")
VERSION = re.compile(r"[0-9A-Za-z][0-9A-Za-z.+]{0,63}")
RELEASE = re.compile(r"[0-9A-Za-z][0-9A-Za-z.+]{0,63}-[0-9a-f]{8}")
BACKUP = re.compile(r"[0-9A-Za-z-]{1,64}\.db")
DEPLOY_ID = re.compile(r"[0-9A-Za-z-]{1,60}")
LOCK_OWNER = re.compile(rb"([1-9][0-9]{0,9})\s*")
MAX_PID = 2**31 - 1
PROBES_TO_CONFIRM = 3
SYSTEM_PATH = "/usr/local/bin:/usr/bin:/bin"
LIMIT_RESUME_FLAG_KEYS = (
    "sessions_limit_resume_install_origin_v1",
    "sessions_limit_resume_settings_generation_v1",
    "sessions_limit_resume_rollback_v1",
)


class Refused(Exception):
    def __init__(self, code, detail=""):
        super().__init__(f"{code}: {detail}" if detail else code)
        self.code = code


class HostError(Exception):
    pass


class RecordUnreadable(Exception):
    pass


def utc_now():
    return datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def new_deploy_id():
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    return f"{stamp}-{secrets.token_hex(3)}"


def machine_target(name=None):
    name = (name or platform.machine()).lower()
    return {"arm64": "aarch64", "amd64": "x86_64"}.get(name, name)


def fsync_path(path):
    fd = os.open(path, os.O_RDONLY)
    try:
        os.fsync(fd)
    finally:
        os.close(fd)


def atomic_write(path, content, mode=0o644):
    parent = os.path.dirname(path)
    tmp = os.path.join(parent, f".{os.path.basename(path)}.{secrets.token_hex(6)}")
    fd = os.open(tmp, os.O_WRONLY | os.O_CREAT | os.O_EXCL | os.O_NOFOLLOW, mode)
    try:
        with os.fdopen(fd, "w", encoding="utf-8") as fh:
            fh.write(content)
            fh.flush()
            os.fchmod(fh.fileno(), mode)
            os.fsync(fh.fileno())
        os.replace(tmp, path)
    except BaseException:
        remove_file(tmp)
        raise
    fsync_path(parent)


def remove_file(path):
    try:
        os.unlink(path)
    except FileNotFoundError:
        return False
    return True


def replace_link(path, target):
    parent = os.path.dirname(path)
    tmp = os.path.join(parent, f".{os.path.basename(path)}.{secrets.token_hex(6)}")
    os.symlink(target, tmp)
    try:
        os.replace(tmp, path)
    except BaseException:
        remove_file(tmp)
        raise
    fsync_path(parent)


def open_regular(path):
    fd = os.open(path, os.O_RDONLY | os.O_NOFOLLOW | os.O_NONBLOCK)
    if not stat.S_ISREG(os.fstat(fd).st_mode):
        os.close(fd)
        raise HostError(f"not a regular file: {path}")
    return os.fdopen(fd, "rb")


def sha256_file(path):
    digest = hashlib.sha256()
    with open_regular(path) as fh:
        for chunk in iter(lambda: fh.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def list_files(root):
    found = {}

    def fail(error):
        raise error

    for folder, folders, names in os.walk(root, onerror=fail):
        for name in [*folders, *names]:
            path = os.path.join(folder, name)
            mode = os.lstat(path).st_mode
            relative = os.path.relpath(path, root)
            if stat.S_ISREG(mode):
                found[relative] = path
            elif not stat.S_ISDIR(mode):
                raise Refused("release_invalid", f"not a regular file: {relative}")
    return found


def list_migrations(files):
    listed = []
    for relative, path in files.items():
        parts = relative.split("/")
        if len(parts) == 3 and parts[0] == "drizzle" and parts[2] == "migration.sql":
            listed.append({"name": parts[1], "sha256": sha256_file(path)})
    return sorted(listed, key=lambda item: item["name"])


def build_manifest(tree, version, git_sha, build_number, target):
    files = list_files(tree)
    files.pop("release.json", None)
    return {
        "schema": SCHEMA,
        "version": version,
        "gitSha": git_sha,
        "target": target,
        "migrations": list_migrations(files),
        "files": {name: sha256_file(path) for name, path in sorted(files.items())},
        "buildNumber": build_number,
    }


def read_manifest(tree):
    try:
        with open(os.path.join(tree, "release.json"), encoding="utf-8") as fh:
            return json.load(fh)
    except (OSError, ValueError) as err:
        raise Refused("release_invalid", f"release.json: {err}") from err


def is_count(value):
    return isinstance(value, int) and not isinstance(value, bool) and value >= 0


def check_tree(tree, first_release=False):
    manifest = read_manifest(tree)
    if not isinstance(manifest, dict) or manifest.get("schema") != SCHEMA:
        raise Refused("release_invalid", "unknown release.json schema")
    version, git_sha = manifest.get("version"), manifest.get("gitSha")
    if not isinstance(version, str) or not VERSION.fullmatch(version):
        raise Refused("release_invalid", "version")
    build_number = manifest.get("buildNumber")
    if git_sha is None and build_number == 0 and first_release:
        pass
    elif not isinstance(git_sha, str) or not GIT_SHA.fullmatch(git_sha):
        raise Refused("release_invalid", "gitSha")
    elif not is_count(build_number) or build_number == 0:
        raise Refused("release_invalid", "buildNumber")
    if manifest.get("target") != machine_target():
        raise Refused("release_invalid", f"built for {manifest.get('target')}, this host is {machine_target()}")
    actual = build_manifest(tree, version, git_sha, build_number, manifest["target"])
    for name in (SERVER, HOST_CLI):
        if name not in actual["files"]:
            raise Refused("release_invalid", f"{name} is missing")
    if not actual["migrations"]:
        raise Refused("release_invalid", "drizzle/ has no migrations")
    for field in ("files", "migrations"):
        if manifest.get(field) != actual[field]:
            raise Refused("release_invalid", f"{field} do not match release.json")
    return manifest


def seal_tree(tree):
    for folder, _, names in os.walk(tree, topdown=False):
        for name in names:
            path = os.path.join(folder, name)
            os.chmod(path, 0o755 if folder == tree and name in (SERVER, HOST_CLI) else 0o644)
            fsync_path(path)
        os.chmod(folder, 0o755)
        fsync_path(folder)


def extract_bundle(bundle, tree):
    seen = set()
    try:
        with tarfile.open(bundle, "r:*") as archive:
            for member in archive:
                parts = [part for part in member.name.split("/") if part not in ("", ".")]
                if member.name.startswith("/") or ".." in parts or "\\" in member.name:
                    raise Refused("release_invalid", f"unsafe path {member.name!r}")
                path = os.path.join(tree, *parts)
                if member.isdir():
                    os.makedirs(path, exist_ok=True)
                    continue
                if not member.isfile() or not parts or path in seen:
                    raise Refused("release_invalid", f"unsupported entry {member.name!r}")
                seen.add(path)
                os.makedirs(os.path.dirname(path), exist_ok=True)
                with archive.extractfile(member) as source, open(path, "xb") as out:
                    shutil.copyfileobj(source, out)
    except (tarfile.TarError, EOFError, OSError) as err:
        raise Refused("release_invalid", f"bundle: {err}") from err


def copy_checked(source, copy, expected):
    digest = hashlib.sha256()
    try:
        with open(source, "rb") as fh, open(copy, "xb") as out:
            for chunk in iter(lambda: fh.read(1 << 20), b""):
                digest.update(chunk)
                out.write(chunk)
    except OSError as err:
        raise Refused("release_invalid", f"bundle: {err}") from err
    if digest.hexdigest() != expected:
        raise Refused("release_invalid", f"SHA-256 is {digest.hexdigest()}, expected {expected}")


def open_read_only(path):
    return sqlite3.connect(f"file:{path}?mode=ro", uri=True, timeout=5, isolation_level=None)


def fingerprint(path):
    db = open_read_only(path)
    try:
        objects = db.execute(
            "SELECT type, name, tbl_name, sql FROM sqlite_master WHERE substr(name, 1, 7) <> 'sqlite_'"
        ).fetchall()
        applied = []
        if any(row[0] == "table" and row[1] == "__drizzle_migrations" for row in objects):
            columns = {row[1] for row in db.execute("PRAGMA table_info('__drizzle_migrations')")}
            name = "name" if "name" in columns else "NULL"
            applied = db.execute(f"SELECT {name}, hash FROM __drizzle_migrations").fetchall()
        shape = {
            "objects": sorted(json.dumps(row) for row in objects),
            "userVersion": db.execute("PRAGMA user_version").fetchone()[0],
            "migrations": sorted(json.dumps(row) for row in applied),
        }
    finally:
        db.close()
    return hashlib.sha256(json.dumps(shape, sort_keys=True).encode()).hexdigest()


def has_limit_resume_state(home):
    db_path = f"{home}/agentflow.db"
    if os.path.exists(db_path):
        db = open_read_only(db_path)
        try:
            tables = {
                row[0]
                for row in db.execute(
                    "SELECT name FROM sqlite_master WHERE type = 'table'"
                ).fetchall()
            }
            if "session_limit_notifications" in tables:
                return True
            if "session_limit_resumes" in tables:
                columns = {
                    row[1]
                    for row in db.execute("PRAGMA table_info('session_limit_resumes')")
                }
                if "single_exec_grant" in columns or "revision" in columns:
                    return True
            if "desk_flags" in tables:
                marks = ",".join("?" for _ in LIMIT_RESUME_FLAG_KEYS)
                hit = db.execute(
                    f"SELECT 1 FROM desk_flags WHERE key IN ({marks}) LIMIT 1",
                    LIMIT_RESUME_FLAG_KEYS,
                ).fetchone()
                if hit is not None:
                    return True
        finally:
            db.close()
    settings_path = f"{home}/settings.json"
    if os.path.lexists(settings_path):
        try:
            with open_regular(settings_path) as fh:
                parsed = json.loads(fh.read().decode("utf-8"))
        except (OSError, UnicodeDecodeError, ValueError, HostError):
            return True
        if not isinstance(parsed, dict):
            return True
        if "version" in parsed and (not is_count(parsed["version"]) or parsed["version"] != 1):
            return True
        if "schemaVersion" in parsed and (
            not is_count(parsed["schemaVersion"]) or parsed["schemaVersion"] != 1
        ):
            return True
        sessions = parsed.get("sessions")
        if sessions is not None and not isinstance(sessions, dict):
            return True
        if isinstance(sessions, dict):
            if "limitResumeMode" in sessions:
                return True
            if "autoRetry" in sessions and not isinstance(sessions["autoRetry"], bool):
                return True
    return False


def parse_settings_updated_auto_retry(payload):
    try:
        parsed = json.loads(payload)
    except ValueError:
        return None
    if not isinstance(parsed, dict):
        return None
    settings = parsed.get("settings")
    if not isinstance(settings, dict):
        return None
    if "sessions" not in settings:
        return True
    sessions = settings.get("sessions")
    if not isinstance(sessions, dict):
        return None
    if "autoRetry" not in sessions:
        return True
    value = sessions.get("autoRetry")
    return value if isinstance(value, bool) else None


def check_legacy_running_state(home):
    db_path = f"{home}/agentflow.db"
    if not os.path.exists(db_path):
        return "invalid"
    db = open_read_only(db_path)
    try:
        tables = {
            row[0]
            for row in db.execute(
                "SELECT name FROM sqlite_master WHERE type = 'table'"
            ).fetchall()
        }
        if "desk_flags" not in tables:
            return "none"
        row = db.execute(
            "SELECT value FROM desk_flags WHERE key = ? LIMIT 1",
            ("sessions_limit_resume_rollback_v1",),
        ).fetchone()
        if row is None:
            return "none"
        try:
            record = json.loads(row[0])
        except ValueError:
            return "invalid"
        if not isinstance(record, dict):
            return "invalid"
        if record.get("active") is False:
            return "none"
        if (
            record.get("schema") != SCHEMA
            or record.get("active") is not True
            or record.get("origin") not in ("new_install", "existing_install", "owner_confirmed")
            or not isinstance(record.get("preRollbackAutoRetry"), bool)
            or record.get("preRollbackLimitResumeMode") not in ("manual", "notify", "auto_resume")
            or not isinstance(record.get("preRollbackLimitResumeModeExplicit"), bool)
            or not isinstance(record.get("combinedLegacyAutoRetry"), bool)
            or not is_count(record.get("settingsGeneration"))
            or record["settingsGeneration"] <= 0
            or not is_count(record.get("baselineEventsMaxSeq"))
            or record["baselineEventsMaxSeq"] <= 0
            or not isinstance(record.get("expectedLegacySettingsSha256"), str)
            or HEX64.fullmatch(record["expectedLegacySettingsSha256"]) is None
        ):
            return "invalid"
        expected_combined = (
            record["preRollbackAutoRetry"]
            and record["preRollbackLimitResumeMode"] == "auto_resume"
        )
        if record["combinedLegacyAutoRetry"] != expected_combined:
            return "invalid"
        origin_row = db.execute(
            "SELECT value FROM desk_flags WHERE key = ? LIMIT 1",
            ("sessions_limit_resume_install_origin_v1",),
        ).fetchone()
        if origin_row is None or origin_row[0] != record["origin"]:
            return "invalid"
        gen_row = db.execute(
            "SELECT value FROM desk_flags WHERE key = ? LIMIT 1",
            ("sessions_limit_resume_settings_generation_v1",),
        ).fetchone()
        if gen_row is None:
            return "invalid"
        gen_raw = str(gen_row[0]).strip()
        if not gen_raw.isdigit() or int(gen_raw) != record["settingsGeneration"]:
            return "invalid"
        if "events" not in tables:
            return "invalid"
        baseline = record["baselineEventsMaxSeq"]
        baseline_row = db.execute(
            "SELECT type FROM events WHERE seq = ? LIMIT 1",
            (baseline,),
        ).fetchone()
        has_seq_table = "sqlite_sequence" in tables
        seq_val = None
        if has_seq_table:
            seq_row = db.execute(
                "SELECT seq FROM sqlite_sequence WHERE name = 'events' LIMIT 1"
            ).fetchone()
            if seq_row is None or not is_count(seq_row[0]) or seq_row[0] < baseline:
                return "invalid"
            seq_val = seq_row[0]
        if baseline_row is not None:
            if baseline_row[0] != "settings.updated":
                return "invalid"
        else:
            if seq_val is None:
                return "invalid"
            min_row = db.execute(
                "SELECT seq FROM events ORDER BY seq ASC LIMIT 1"
            ).fetchone()
            if min_row is None:
                if seq_val != baseline:
                    return "invalid"
            elif min_row[0] <= baseline:
                return "invalid"
            elif (
                record["preRollbackLimitResumeMode"] == "auto_resume"
                and min_row[0] > baseline + 1
            ):
                return "invalid"
        if baseline_row is not None or min_row is not None:
            max_row = db.execute(
                "SELECT seq FROM events ORDER BY seq DESC LIMIT 1"
            ).fetchone()
            if (
                max_row is None
                or max_row[0] < baseline
                or (seq_val is not None and seq_val != max_row[0])
            ):
                return "invalid"
        event_rows = db.execute(
            "SELECT payload FROM events WHERE seq > ? AND type = 'settings.updated' ORDER BY seq ASC",
            (baseline,),
        ).fetchall()
        event_count = 0
        saw_auto_retry_true = False
        last_event_auto_retry = None
        for (payload,) in event_rows:
            event_count += 1
            ev_auto = parse_settings_updated_auto_retry(payload)
            if ev_auto is None:
                return "invalid"
            if ev_auto:
                saw_auto_retry_true = True
            last_event_auto_retry = ev_auto
        pending_resumes = 0
        if "session_limit_resumes" in tables:
            pending_resumes = db.execute(
                "SELECT COUNT(*) FROM session_limit_resumes WHERE resume_at IS NOT NULL"
            ).fetchone()[0]
    finally:
        db.close()

    settings_path = f"{home}/settings.json"
    if not os.path.lexists(settings_path):
        return "invalid"
    try:
        with open_regular(settings_path) as fh:
            raw_bytes = fh.read()
        parsed = json.loads(raw_bytes.decode("utf-8"))
    except (OSError, UnicodeDecodeError, ValueError, HostError):
        return "invalid"
    if not isinstance(parsed, dict):
        return "invalid"
    if "version" in parsed and (not is_count(parsed["version"]) or parsed["version"] != 1):
        return "invalid"
    if "schemaVersion" in parsed and (
        not is_count(parsed["schemaVersion"]) or parsed["schemaVersion"] != 1
    ):
        return "invalid"
    sessions = parsed.get("sessions")
    if sessions is not None and not isinstance(sessions, dict):
        return "invalid"
    sessions = sessions or {}
    if "limitResumeMode" in sessions:
        return "invalid"
    if "autoRetry" in sessions and not isinstance(sessions["autoRetry"], bool):
        return "invalid"
    disk_auto_retry = sessions.get("autoRetry", True)

    if event_count == 0:
        if hashlib.sha256(raw_bytes).hexdigest() != record["expectedLegacySettingsSha256"]:
            return "invalid"
        if disk_auto_retry is not record["combinedLegacyAutoRetry"]:
            return "invalid"
    elif last_event_auto_retry is not disk_auto_retry:
        return "invalid"

    if (
        record["preRollbackLimitResumeMode"] != "auto_resume"
        and not saw_auto_retry_true
        and pending_resumes > 0
    ):
        return "invalid"

    return "valid"


def is_valid_rollback_plan(plan):
    return (
        isinstance(plan, dict)
        and plan.get("origin") in ("new_install", "existing_install", "owner_confirmed")
        and isinstance(plan.get("preRollbackAutoRetry"), bool)
        and plan.get("preRollbackLimitResumeMode") in ("manual", "notify", "auto_resume")
        and isinstance(plan.get("preRollbackLimitResumeModeExplicit"), bool)
        and isinstance(plan.get("combinedLegacyAutoRetry"), bool)
        and plan["combinedLegacyAutoRetry"] == (
            plan["preRollbackAutoRetry"] and plan["preRollbackLimitResumeMode"] == "auto_resume"
        )
        and isinstance(plan.get("expectedLegacySettingsSha256"), str)
        and HEX64.fullmatch(plan["expectedLegacySettingsSha256"]) is not None
    )


def back_up(path, target):
    db = open_read_only(path)
    try:
        db.execute("VACUUM INTO ?", (target,))
    finally:
        db.close()
    copy = open_read_only(target)
    try:
        integrity = copy.execute("PRAGMA integrity_check").fetchone()[0]
        broken = copy.execute("PRAGMA foreign_key_check").fetchone()
    finally:
        copy.close()
    if integrity != "ok" or broken:
        raise HostError(f"backup check failed: integrity={integrity} foreign_key={broken}")
    os.chmod(target, 0o600)
    fsync_path(target)
    fsync_path(os.path.dirname(target))


def check_record(record):
    def fits(value, pattern):
        return isinstance(value, str) and pattern.fullmatch(value) is not None

    def fallback_fits(value):
        if value is None:
            return True
        if not isinstance(value, dict) or not fits(value.get("release"), RELEASE):
            return False
        backup = value.get("backup")
        if backup is not None and not (
            isinstance(backup, dict)
            and fits(backup.get("file"), BACKUP)
            and fits(backup.get("sha256"), HEX64)
        ):
            return False
        return fits(value.get("fingerprint"), HEX64)

    if not isinstance(record, dict) or record.get("schema") != SCHEMA:
        raise RecordUnreadable("unknown schema")
    phase, result = record.get("phase"), record.get("result")
    if (
        phase not in PHASES
        or record.get("kind") not in KINDS
        or record.get("startedFrom") not in ENDED
        or not fits(record.get("deployId"), DEPLOY_ID)
        or not (record.get("target") is None or fits(record.get("target"), RELEASE))
        or not isinstance(record.get("dataVolumeSerial"), str)
        or not fallback_fits(record.get("fallback"))
        or (result in RESULTS) != (phase == "settled")
        or (phase == "returning" and record.get("fallback") is None)
    ):
        raise RecordUnreadable("unexpected fields")
    return record


class Host:
    def __init__(self, test_root, serial, hostctl=""):
        root = os.path.realpath(test_root) if test_root else ""
        settings = {}
        if root and os.path.exists(f"{root}/release-test.json"):
            with open(f"{root}/release-test.json", encoding="utf-8") as fh:
                settings = json.load(fh)
        self.root = root
        self.serial = serial
        self.hostctl = hostctl
        self.port = settings.get("port", 4317)
        self.attach_port = settings.get("attachPort", 4327)
        self.probe_interval = settings.get("probeInterval", 5)
        self.probe_deadline = settings.get("probeDeadline", 120)
        self.stop_wait = settings.get("stopWait", 15)
        self.free_bytes = settings.get("freeBytes")
        self.kill_at = settings.get("killAt", 0)
        self.steps = 0
        self.boot = False
        self.record = None
        self.lock_fd = None
        account = pwd.getpwuid(os.getuid()) if root else pwd.getpwnam(DESK_USER)
        self.user, self.uid, self.gid = account.pw_name, account.pw_uid, account.pw_gid
        self.user_path = os.environ.get("PATH", "") if root else SYSTEM_PATH
        self.user_home = f"{root}/home/{DESK_USER}"
        self.desk_home = f"{self.user_home}/.agentflow-desk"
        self.database = f"{self.desk_home}/agentflow.db"
        self.releases = f"{root}/opt/afdesk/releases"
        self.current = f"{root}/opt/afdesk/current"
        self.local_bin = f"{root}/usr/local/bin"
        self.old_migrations = f"{root}/usr/local/drizzle"
        self.deploy_dir = f"{root}/var/lib/afdesk/deploy"
        self.record_file = f"{self.deploy_dir}/record.json"
        self.rollback_state_file = f"{self.deploy_dir}/legacy-rollback.json"
        self.hold_file = f"{self.deploy_dir}/server-hold"
        self.lock_file = f"{self.deploy_dir}/lock"
        self.backups = f"{root}/data/deploy-backups"
        self.mode_file = f"{root}/run/afdesk/mode"
        self.start_ok_file = f"{root}/run/afdesk/start-ok"
        self.proc = f"{root}/proc"

    def say(self, message):
        try:
            print(f"afdesk-hostctl: {message}", file=sys.stderr, flush=True)
        except OSError:
            pass
        if not self.root:
            syslog.syslog(syslog.LOG_NOTICE, message)

    def step_done(self):
        self.steps += 1
        if self.steps == self.kill_at:
            os.kill(os.getpid(), signal.SIGKILL)

    def lock(self, inherited_fd=None):
        os.makedirs(self.deploy_dir, mode=0o755, exist_ok=True)
        fd = inherited_fd
        if fd is None:
            fd = os.open(self.lock_file, os.O_RDWR | os.O_CREAT | os.O_NOFOLLOW, 0o600)
        elif not os.path.samestat(os.fstat(fd), os.stat(self.lock_file)):
            raise HostError("the inherited descriptor is not the deploy lock")
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError as err:
            raise Refused("deploy_in_progress", "another command holds the deploy lock") from err
        self.lock_fd = fd

    def as_user(self, argv, env=None, timeout=60, umask=0o022):
        values = {
            "HOME": self.user_home,
            "USER": self.user,
            "XDG_RUNTIME_DIR": f"/run/user/{self.uid}",
            "PATH": self.user_path,
            "LANG": "C.UTF-8",
            **(env or {}),
        }
        command = ["runuser", "-u", self.user, "--", "env", "-i"]
        command += [f"{name}={value}" for name, value in values.items()]
        try:
            return subprocess.run(
                [*command, *argv],
                cwd="/",
                stdin=subprocess.DEVNULL,
                capture_output=True,
                text=True,
                errors="replace",
                timeout=timeout,
                umask=umask,
                check=False,
            )
        except (OSError, subprocess.TimeoutExpired) as err:
            raise HostError(f"{argv[0]}: {err}") from err

    def user_output(self, argv, **options):
        done = self.as_user(argv, **options)
        if done.returncode != 0:
            raise HostError(f"{argv[0]} exited {done.returncode}: {done.stderr.strip()[-400:]}")
        return done.stdout

    def database_tool(self, *args):
        tool = [sys.executable, "-I", os.path.realpath(__file__), *args]
        return self.user_output(tool, timeout=3600, umask=0o077).strip()

    def measure(self):
        value = self.database_tool("db-fingerprint", "--db", self.database)
        if not HEX64.fullmatch(value):
            raise HostError("the database fingerprint could not be read")
        return value

    def mode(self):
        try:
            with open(self.mode_file, encoding="utf-8") as fh:
                return fh.read().strip()
        except FileNotFoundError:
            return "missing"

    def write_boot_hold(self):
        if self.mode() != "boot-hold":
            atomic_write(self.mode_file, "boot-hold\n")
            self.step_done()

    def read_record(self):
        try:
            with open(self.record_file, encoding="utf-8") as fh:
                return check_record(json.load(fh))
        except FileNotFoundError:
            return None
        except (OSError, ValueError) as err:
            raise RecordUnreadable(str(err)) from err

    def write_record(self, **changes):
        self.record = {**self.record, **changes, "updatedAt": utc_now()}
        atomic_write(self.record_file, json.dumps(self.record, indent=2, sort_keys=True) + "\n")
        self.step_done()

    def hold(self):
        if not os.path.exists(self.hold_file):
            atomic_write(self.hold_file, "hold\n")
            self.step_done()

    def release_hold(self):
        if remove_file(self.hold_file):
            fsync_path(self.deploy_dir)
            self.step_done()

    def selected(self):
        try:
            name = os.path.basename(os.readlink(self.current))
        except OSError:
            return None
        if not RELEASE.fullmatch(name) or not os.path.isfile(f"{self.releases}/{name}/release.json"):
            return None
        return name

    def select(self, release):
        if self.selected() != release:
            replace_link(self.current, f"{self.root}/opt/afdesk/releases/{release}")
            self.step_done()

    def manifest(self, release):
        return read_manifest(f"{self.releases}/{release}")

    def systemctl(self, *args, timeout=30):
        return self.as_user(["systemctl", "--user", *args], timeout=timeout)

    def main_pid(self):
        done = self.systemctl("show", UNIT, "--property=MainPID", "--value")
        value = done.stdout.strip()
        if done.returncode != 0 or not value.isdigit():
            raise HostError(f"cannot read MainPID: {done.stderr.strip()[-200:]}")
        return int(value)

    def gave_up(self):
        try:
            done = self.systemctl("show", UNIT, "--property=ActiveState", "--value")
        except HostError:
            return False
        return done.stdout.strip() == "failed"

    def listeners(self, *ports):
        try:
            done = subprocess.run(
                ["ss", "-H", "-ltnp"], capture_output=True, text=True, timeout=10, check=False
            )
        except (OSError, subprocess.TimeoutExpired) as err:
            raise HostError(f"ss: {err}") from err
        if done.returncode != 0:
            raise HostError(f"ss exited {done.returncode}")
        found = []
        for line in done.stdout.splitlines():
            fields = line.split()
            if len(fields) >= 4 and fields[3].rpartition(":")[2] in {str(port) for port in ports}:
                found.append({int(pid) for pid in re.findall(r"pid=(\d+)", line)})
        return found

    def lock_owner_alive(self):
        try:
            with open_regular(f"{self.desk_home}/desk.server.lock") as fh:
                owner = LOCK_OWNER.fullmatch(fh.read(64))
        except FileNotFoundError:
            return False
        except OSError as err:
            raise HostError(f"desk.server.lock: {err}") from err
        if not owner or int(owner[1]) > MAX_PID:
            raise HostError("desk.server.lock has no readable owner")
        try:
            os.kill(int(owner[1]), 0)
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
        return True

    def stopped(self):
        return (
            self.main_pid() == 0
            and not self.lock_owner_alive()
            and not self.listeners(self.port, self.attach_port)
        )

    def stop_server(self):
        if self.boot:
            return True
        try:
            self.systemctl("stop", UNIT, timeout=180)
        except HostError as err:
            self.say(f"stop: {err}")
        self.step_done()
        deadline = time.monotonic() + self.stop_wait
        while True:
            try:
                if self.stopped():
                    return True
                detail = "a server process or listener is still there"
            except (HostError, OSError) as err:
                detail = str(err)
            if time.monotonic() >= deadline:
                self.say(f"cannot prove that the server stopped: {detail}")
                return False
            time.sleep(min(1, self.probe_interval))

    def start_server(self):
        if self.boot:
            return
        for action in ("reset-failed", "start"):
            try:
                done = self.systemctl(action, UNIT, timeout=60)
                if done.returncode != 0 and action == "start":
                    self.say(f"start: {done.stderr.strip()[-200:]}")
            except HostError as err:
                self.say(f"{action}: {err}")
        self.step_done()

    def answer(self):
        connection = http.client.HTTPConnection("127.0.0.1", self.port, timeout=3)
        try:
            connection.request("GET", "/readyz")
            response = connection.getresponse()
            return response.status, json.loads(response.read(1 << 20))
        finally:
            connection.close()

    def probe(self, release, version):
        try:
            pid = self.main_pid()
            if pid == 0:
                return None
            running = os.path.realpath(os.readlink(f"{self.proc}/{pid}/exe"))
            if running != os.path.realpath(f"{self.releases}/{release}/{SERVER}"):
                return None
            if self.listeners(self.port) != [{pid}]:
                return None
            status, body = self.answer()
            if status != 200 or body.get("ready") is not True or body.get("version") != version:
                return None
            instance = body.get("instanceId")
            return (pid, instance) if instance else None
        except (HostError, OSError, ValueError, AttributeError, http.client.HTTPException):
            return None

    def confirm(self, release):
        try:
            version = self.manifest(release).get("version")
        except Refused as err:
            self.say(str(err))
            return False
        deadline = time.monotonic() + self.probe_deadline
        streak, last = 0, None
        while True:
            seen = self.probe(release, version)
            streak = streak + 1 if seen and seen == last else int(seen is not None)
            last = seen
            if streak >= PROBES_TO_CONFIRM:
                return True
            if seen is None and self.gave_up():
                return False
            if time.monotonic() + self.probe_interval > deadline:
                return False
            time.sleep(self.probe_interval)

    def require_no_active_runs(self):
        try:
            board = json.loads(self.user_output(["af", "status", "--all", "--board"], timeout=120))
            active = [
                run.get("id") or run.get("run")
                for project in board["projects"]
                for run in project["board"]["runs"]
                if run["desired"] not in ("done", "aborted")
            ]
        except (HostError, ValueError, KeyError, TypeError, AttributeError) as err:
            raise Refused("active_runs", f"cannot read af status --all --board: {err}") from err
        if active:
            raise Refused("active_runs", f"{len(active)} run(s) are not finished")

    def require_known_migrations(self, tree):
        done = self.as_user(
            [f"{tree}/{HOST_CLI}", "host", "check-db", "--home", self.desk_home,
             "--migrations-dir", f"{tree}/drizzle"],
            timeout=120,
        )
        if done.returncode == EXIT_UNKNOWN_MIGRATIONS:
            raise Refused("unknown_migration", done.stderr.strip()[-800:])
        if done.returncode != 0:
            raise Refused("unknown_migration", f"cannot compare the database: {done.stderr.strip()[-400:]}")

    def require_space(self):
        try:
            size = sum(
                os.path.getsize(path)
                for path in (self.database, f"{self.database}-wal")
                if os.path.exists(path)
            )
            disk = os.statvfs(os.path.dirname(self.backups))
        except OSError as err:
            raise Refused("insufficient_space", str(err)) from err
        free = disk.f_bavail * disk.f_frsize if self.free_bytes is None else self.free_bytes
        if free <= size * 2:
            raise Refused("insufficient_space", f"{free} bytes free, the database has {size}")

    def require_serial(self):
        if not self.serial:
            raise Refused("data_volume_unreadable", "the data volume serial is empty")

    def require_layout(self):
        selected = self.selected()
        if selected is None:
            raise Refused("layout_not_initialized", "run provision.sh first")
        return selected

    def require_ended(self):
        try:
            record = self.read_record()
        except RecordUnreadable as err:
            raise Refused("deploy_in_progress", f"record.json is unreadable ({err}); run deploy-recover") from err
        if record and record["phase"] not in ENDED:
            raise Refused("deploy_in_progress", "the last deploy did not end; run deploy-recover")
        return record

    def begin(self, kind, deploy_id, target, phase, previous):
        halted = bool(previous) and previous["phase"] == "halted"
        now = utc_now()
        self.record = {
            "schema": SCHEMA,
            "deployId": deploy_id,
            "kind": kind,
            "startedFrom": "halted" if halted else "settled",
            "result": None,
            "reason": previous["reason"] if halted else None,
            "verified": False,
            "target": target,
            "fallback": previous["fallback"] if previous else None,
            "dataVolumeSerial": self.serial,
            "startedAt": now,
        }
        self.write_record(phase=phase)

    def from_halted(self):
        return self.record["startedFrom"] == "halted"

    def halt(self, reason, clear_fallback=False):
        self.hold()
        fallback = None if clear_fallback else self.record["fallback"]
        self.write_record(phase="halted", result=None, reason=reason, verified=False, fallback=fallback)
        self.say(f"halted ({reason}): the server stays off until someone runs deploy or rollback")
        return EXIT_HALTED

    def cancel(self, reason, halt_reason=None):
        self.drop_unused_backup()
        if self.from_halted():
            return self.halt(halt_reason or self.record["reason"] or reason)
        self.release_hold()
        self.start_server()
        verified = False
        if not self.boot and self.mode() == "normal":
            verified = self.confirm(self.selected())
        self.write_record(phase="settled", result="cancelled", reason=reason, verified=verified)
        self.clear_rollback_state()
        self.say(f"cancelled ({reason}): the selected release did not change (verified={verified})")
        return EXIT_REFUSED

    def drop_unused_backup(self):
        name = f"{self.record['deployId']}.db"
        kept = (self.record["fallback"] or {}).get("backup") or {}
        if kept.get("file") != name:
            remove_file(f"{self.backups}/{name}")

    def without_backup(self):
        fallback = self.record["fallback"]
        return {**fallback, "backup": None} if fallback else None

    def stage(self, bundle, expected, deploy_id):
        if not HEX64.fullmatch(expected):
            raise Refused("release_invalid", "--sha256 must be 64 lowercase hex digits")
        for name in os.listdir(self.releases):
            if name.startswith(".staging-"):
                shutil.rmtree(f"{self.releases}/{name}")
        staging = f"{self.releases}/.staging-{deploy_id}"
        tree = f"{staging}/tree"
        os.makedirs(tree)
        os.chmod(staging, 0o755)
        copy_checked(bundle, f"{staging}/bundle", expected)
        extract_bundle(f"{staging}/bundle", tree)
        seal_tree(tree)
        manifest = check_tree(tree)
        return staging, tree, f"{manifest['version']}-{expected[:8]}", manifest

    def install_tree(self, tree, release):
        home = f"{self.releases}/{release}"
        if os.path.lexists(home):
            check_tree(home, first_release=True)
            return
        os.rename(tree, home)
        fsync_path(self.releases)

    def deploy(self, bundle, expected, deploy_id):
        self.lock()
        selected = self.require_layout()
        self.require_serial()
        previous = self.require_ended()
        halted = bool(previous) and previous["phase"] == "halted"
        if self.mode() != "normal":
            raise Refused("host_mode_not_normal", self.mode())
        try:
            _, tree, release, manifest = self.stage(bundle, expected, deploy_id)
            newer = manifest["buildNumber"] > self.manifest(selected)["buildNumber"]
            if not newer and not (halted and release == selected):
                raise Refused("release_not_newer", f"{release} is not newer than {selected}")
            self.require_no_active_runs()
            self.require_known_migrations(tree)
            self.require_space()
            self.install_tree(tree, release)
        finally:
            shutil.rmtree(f"{self.releases}/.staging-{deploy_id}", ignore_errors=True)
        self.say(f"deploying {release} over {selected}; turns that are running now will be cut off")
        self.begin("deploy", deploy_id, release, "prepared", previous)
        self.write_record(phase="stopping")
        self.hold()
        if not self.stop_server():
            return self.cancel("stop_failed", "stop_failed")
        try:
            self.require_no_active_runs()
            fallback = self.record["fallback"]
            if not (fallback and fallback["backup"]):
                fallback = self.take_fallback(selected)
        except Refused as err:
            self.say(str(err))
            return self.cancel(err.code)
        except (HostError, OSError) as err:
            self.say(f"backup: {err}")
            return self.cancel("backup_failed")
        self.write_record(phase="backed_up")
        self.write_record(phase="starting", fallback=fallback)
        self.select(release)
        self.release_hold()
        self.start_server()
        if not self.confirm(release):
            self.say(f"{release} was not confirmed")
            return self.attempt_failed()
        self.write_record(
            phase="settled", result="confirmed", reason=None, verified=True, fallback=self.without_backup()
        )
        self.drop_backups()
        self.clear_rollback_state()
        self.say(f"confirmed {release}")
        return EXIT_OK

    def take_fallback(self, selected):
        if not os.path.isdir(self.backups):
            os.mkdir(self.backups, 0o700)
        os.chmod(self.backups, 0o700)
        os.chown(self.backups, self.uid, self.gid)
        name = f"{self.record['deployId']}.db"
        path = f"{self.backups}/{name}"
        measured = self.measure()
        self.database_tool("db-backup", "--db", self.database, "--to", path)
        self.step_done()
        return {
            "release": selected,
            "fingerprint": measured,
            "backup": {"file": name, "sha256": sha256_file(path)},
        }

    def drop_backups(self):
        try:
            for name in os.listdir(self.backups):
                if BACKUP.fullmatch(name):
                    remove_file(f"{self.backups}/{name}")
        except OSError as err:
            self.say(f"old backups were not removed: {err}")

    def supports_legacy_rollback_cli(self, release):
        if not release or not RELEASE.fullmatch(release):
            return False
        cli = f"{self.releases}/{release}/{HOST_CLI}"
        if not os.path.isfile(cli):
            return False
        try:
            done = self.as_user([cli, "host", "help"], timeout=30)
        except HostError:
            return False
        return done.returncode == 0 and "prepare-legacy-rollback" in done.stdout

    def db_has_limit_resume_state(self):
        value = self.database_tool("db-has-limit-resume-state", "--home", self.desk_home)
        if value not in ("0", "1"):
            raise HostError("cannot inspect limit resume state")
        return value == "1"

    def db_check_legacy_running_state(self):
        value = self.database_tool("db-check-legacy-running", "--home", self.desk_home)
        if value not in ("none", "valid", "invalid"):
            raise HostError("cannot inspect legacy running rollback state")
        return value

    def read_rollback_state(self):
        if not os.path.lexists(self.rollback_state_file):
            return None
        try:
            with open_regular(self.rollback_state_file) as fh:
                state = json.loads(fh.read().decode("utf-8"))
        except (OSError, UnicodeDecodeError, ValueError, HostError) as err:
            raise HostError(f"legacy-rollback.json is unreadable: {err}") from err
        if (
            not isinstance(state, dict)
            or state.get("schema") != SCHEMA
            or not isinstance(state.get("sourceRelease"), str)
            or not RELEASE.fullmatch(state["sourceRelease"])
            or not isinstance(state.get("targetRelease"), str)
            or not RELEASE.fullmatch(state["targetRelease"])
            or (
                "verifiedBeforeStart" in state
                and not isinstance(state["verifiedBeforeStart"], bool)
            )
            or (
                "alreadyLegacyActive" in state
                and not isinstance(state["alreadyLegacyActive"], bool)
            )
        ):
            raise HostError("legacy-rollback.json has unexpected fields")
        return state

    def write_rollback_state(self, state):
        atomic_write(
            self.rollback_state_file,
            json.dumps(state, indent=2, sort_keys=True) + "\n",
            mode=0o600,
        )
        self.step_done()

    def clear_rollback_state(self):
        if remove_file(self.rollback_state_file):
            fsync_path(self.deploy_dir)

    def run_legacy_rollback_cli(self, helper_release, *extra_args):
        cli = f"{self.releases}/{helper_release}/{HOST_CLI}"
        return self.user_output(
            [cli, "host", "prepare-legacy-rollback", "--home", self.desk_home, *extra_args, "--json"],
            timeout=120,
        )

    def capture_restore_legacy_rollback_plan(self, source_release, fallback):
        target_release = fallback["release"]
        if self.supports_legacy_rollback_cli(target_release):
            return None
        backup_sha = fallback["backup"]["sha256"]
        saved = self.read_rollback_state()
        if (
            saved
            and saved["targetRelease"] == target_release
            and saved.get("backupSha256") == backup_sha
        ):
            if saved.get("alreadyLegacyActive") is True:
                return saved
            if is_valid_rollback_plan(saved.get("plan")):
                helper = saved["sourceRelease"]
                if not self.supports_legacy_rollback_cli(helper):
                    raise HostError(f"{helper} does not support prepare-legacy-rollback")
                return saved
        if not self.db_has_limit_resume_state():
            return None
        legacy_state = self.db_check_legacy_running_state()
        if legacy_state == "valid":
            state = {
                "schema": SCHEMA,
                "sourceRelease": source_release,
                "targetRelease": target_release,
                "backupSha256": backup_sha,
                "alreadyLegacyActive": True,
                "verifiedBeforeStart": True,
            }
            self.write_rollback_state(state)
            return state
        if legacy_state == "invalid":
            raise HostError("active legacy rollback state is invalid")
        if self.supports_legacy_rollback_cli(source_release):
            helper = source_release
        else:
            raise HostError(
                f"{source_release} lacks prepare-legacy-rollback while limit-resume state is present"
            )
        plan = json.loads(self.run_legacy_rollback_cli(helper, "--inspect"))
        if not is_valid_rollback_plan(plan):
            raise HostError("prepare-legacy-rollback --inspect returned an invalid plan")
        state = {
            "schema": SCHEMA,
            "sourceRelease": helper,
            "targetRelease": target_release,
            "backupSha256": backup_sha,
            "plan": plan,
            "verifiedBeforeStart": False,
        }
        self.write_rollback_state(state)
        return state

    def prepare_legacy_rollback(self, source_release, target_release, saved_state=None):
        if self.supports_legacy_rollback_cli(target_release):
            self.clear_rollback_state()
            return
        if saved_state is not None:
            if saved_state.get("alreadyLegacyActive") is True:
                if self.db_check_legacy_running_state() != "valid":
                    raise HostError("restored legacy rollback state is invalid")
                return
            helper = saved_state["sourceRelease"]
            plan = saved_state["plan"]
            if not self.supports_legacy_rollback_cli(helper) or not is_valid_rollback_plan(plan):
                raise HostError("saved legacy rollback plan is not usable")
            result = json.loads(
                self.run_legacy_rollback_cli(
                    helper, "--plan-json", json.dumps(plan, sort_keys=True)
                )
            )
            if not isinstance(result, dict) or result.get("ok") is not True or result.get("verified") is not True:
                raise HostError("prepare-legacy-rollback did not confirm verification")
            self.step_done()
            return
        if not self.db_has_limit_resume_state():
            return
        legacy_state = self.db_check_legacy_running_state()
        if legacy_state == "valid":
            self.write_rollback_state({
                "schema": SCHEMA,
                "sourceRelease": source_release,
                "targetRelease": target_release,
                "alreadyLegacyActive": True,
                "verifiedBeforeStart": True,
            })
            return
        if legacy_state == "invalid":
            raise HostError("active legacy rollback state is invalid")
        if self.supports_legacy_rollback_cli(source_release):
            helper = source_release
        else:
            saved = self.read_rollback_state()
            if (
                saved
                and saved["targetRelease"] == target_release
                and self.supports_legacy_rollback_cli(saved["sourceRelease"])
            ):
                helper = saved["sourceRelease"]
            else:
                raise HostError(
                    f"{source_release} lacks prepare-legacy-rollback while limit-resume state is present"
                )
        self.write_rollback_state({
            "schema": SCHEMA,
            "sourceRelease": helper,
            "targetRelease": target_release,
            "verifiedBeforeStart": False,
        })
        result = json.loads(self.run_legacy_rollback_cli(helper))
        if not isinstance(result, dict) or result.get("ok") is not True or result.get("verified") is not True:
            raise HostError("prepare-legacy-rollback did not confirm verification")
        self.step_done()

    def verify_legacy_rollback_ready(self, target_release):
        if self.supports_legacy_rollback_cli(target_release):
            return
        saved = self.read_rollback_state()
        matching_saved = saved if (saved and saved["targetRelease"] == target_release) else None
        if matching_saved and matching_saved.get("verifiedBeforeStart") is True:
            if self.db_check_legacy_running_state() != "valid":
                raise HostError("post-start legacy rollback state is invalid")
            return
        if matching_saved is None and not self.db_has_limit_resume_state():
            return
        candidates = []
        if matching_saved:
            candidates.append(matching_saved["sourceRelease"])
        if self.record.get("kind") == "deploy" and self.record.get("target"):
            candidates.append(self.record["target"])
        selected = self.selected()
        if selected and selected != target_release:
            candidates.append(selected)
        helper = next(
            (candidate for candidate in candidates if self.supports_legacy_rollback_cli(candidate)),
            None,
        )
        if helper is not None:
            result = json.loads(self.run_legacy_rollback_cli(helper, "--verify-only"))
            if not isinstance(result, dict) or result.get("ok") is not True or result.get("verified") is not True:
                raise HostError("prepare-legacy-rollback --verify-only did not confirm verification")
            next_state = (
                dict(matching_saved)
                if matching_saved
                else {
                    "schema": SCHEMA,
                    "sourceRelease": helper,
                    "targetRelease": target_release,
                }
            )
            next_state["verifiedBeforeStart"] = True
            self.write_rollback_state(next_state)
            return
        if matching_saved is not None:
            raise HostError("legacy rollback helper release is unavailable for verification")
        raise HostError("limit-resume state requires a legacy rollback helper for verification")

    def attempt_failed(self):
        self.hold()
        if not self.stop_server():
            return self.halt("stop_failed")
        fallback = self.record["fallback"]
        try:
            same_list = (
                self.manifest(self.record["target"])["migrations"]
                == self.manifest(fallback["release"])["migrations"]
            )
        except (Refused, KeyError, TypeError) as err:
            self.say(f"cannot compare the migrations: {err}")
            same_list = False
        if not same_list:
            return self.halt("migration_present")
        if not self.database_matches():
            return self.halt("db_changed")
        try:
            self.prepare_legacy_rollback(self.record["target"], fallback["release"])
        except (HostError, ValueError, OSError) as err:
            self.say(f"legacy rollback: {err}")
            return self.halt("return_failed")
        if not self.database_matches():
            return self.halt("db_changed")
        self.write_record(phase="returning", reason="not_confirmed", fallback=self.without_backup())
        return self.finish_return()

    def database_matches(self):
        try:
            return self.measure() == self.record["fallback"]["fingerprint"]
        except HostError as err:
            self.say(f"cannot measure the database: {err}")
            return False

    def finish_return(self):
        release = self.record["fallback"]["release"]
        if not os.path.isfile(f"{self.releases}/{release}/{SERVER}"):
            return self.halt("return_failed")
        try:
            self.verify_legacy_rollback_ready(release)
        except (HostError, ValueError, OSError) as err:
            self.say(f"legacy rollback verify: {err}")
            self.hold()
            self.stop_server()
            return self.halt("return_failed")
        self.select(release)
        if self.from_halted():
            self.write_boot_hold()
        self.release_hold()
        self.start_server()
        verified = False
        if not self.boot and self.mode() != "boot-hold":
            verified = self.confirm(release)
            if not verified:
                self.hold()
                self.stop_server()
                return self.halt("return_failed")
        self.write_record(phase="settled", result="rolled_back", verified=verified)
        self.drop_backups()
        self.clear_rollback_state()
        self.say(f"returned to {release} (verified={verified})")
        return EXIT_RETURNED if self.record["kind"] == "deploy" else EXIT_OK

    def rollback(self, restore_db, deploy_id):
        self.lock()
        selected = self.require_layout()
        self.require_serial()
        previous = self.require_ended()
        halted = bool(previous) and previous["phase"] == "halted"
        allowed = ("normal", "boot-hold") if halted else ("normal",)
        if self.mode() not in allowed:
            raise Refused("host_mode_not_normal", self.mode())
        fallback = previous["fallback"] if previous else None
        if not fallback or (fallback["release"] == selected and not halted):
            raise Refused("no_previous_release")
        if restore_db and not (halted and fallback["backup"]):
            raise Refused("restore_not_allowed", "the backup is gone once a release was confirmed or returned to")
        self.require_no_active_runs()
        kind = "restore_db" if restore_db else "rollback"
        self.say(f"{kind} to {fallback['release']}; turns that are running now will be cut off")
        self.begin(kind, deploy_id, fallback["release"], "stopping", previous)
        self.hold()
        if not self.stop_server():
            return self.cancel("stop_failed", "stop_failed")
        try:
            self.require_no_active_runs()
        except Refused as err:
            self.say(str(err))
            return self.cancel(err.code)
        restore_plan_state = None
        if restore_db:
            try:
                restore_plan_state = self.capture_restore_legacy_rollback_plan(selected, fallback)
            except (HostError, ValueError, OSError) as err:
                self.say(f"legacy rollback: {err}")
                return self.halt("return_failed")
            try:
                self.restore_database(fallback)
            except (HostError, OSError) as err:
                self.say(f"restore: {err}")
                return self.cancel("restore_failed")
        if not self.database_matches():
            reason = "restore_mismatch" if restore_db else "db_changed"
            return self.cancel(reason, reason)
        try:
            self.prepare_legacy_rollback(selected, fallback["release"], restore_plan_state)
        except (HostError, ValueError, OSError) as err:
            self.say(f"legacy rollback: {err}")
            return self.halt("return_failed")
        if not self.database_matches():
            reason = "restore_mismatch" if restore_db else "db_changed"
            return self.halt(reason)
        self.write_record(phase="returning", reason=None, fallback=self.without_backup())
        return self.finish_return()

    def restore_database(self, fallback):
        path = f"{self.backups}/{fallback['backup']['file']}"
        if sha256_file(path) != fallback["backup"]["sha256"]:
            raise HostError("the backup does not match its recorded SHA-256")
        self.write_boot_hold()
        home = f"{self.releases}/{fallback['release']}"
        self.user_output(
            [f"{home}/{HOST_CLI}", "host", "restore", "--backup", path, "--home", self.desk_home, "--json"],
            env={"AFDESK_MIGRATIONS_DIR": f"{home}/drizzle"},
            timeout=3600,
        )
        self.step_done()

    def recover(self, boot, only=""):
        code = self.recover_record(boot, only)
        ended = self.record is None or self.record["phase"] == "settled"
        return EXIT_OK if ended else code

    def owns_record(self, deploy_id):
        try:
            record = self.read_record()
        except RecordUnreadable:
            return False
        return record is not None and record["deployId"] == deploy_id

    def recover_record(self, boot, only):
        self.boot = boot
        self.lock()
        if only and not self.owns_record(only):
            return EXIT_OK
        if not boot and self.shutting_down():
            self.say("the host is shutting down; the next boot recovers the deploy")
            return EXIT_REFUSED
        if self.mode() not in ("normal", "boot-hold"):
            raise Refused("host_mode_not_normal", self.mode())
        try:
            self.record = self.read_record()
        except RecordUnreadable as err:
            self.say(f"record.json is unreadable: {err}")
            return self.halt_unusable("record_unreadable")
        if self.record is None:
            return EXIT_OK
        phase = self.record["phase"]
        if phase == "settled":
            if os.path.exists(self.hold_file):
                self.release_hold()
                self.start_server()
            return EXIT_OK
        self.require_serial()
        if self.record["dataVolumeSerial"] != self.serial:
            return self.halt_unusable("data_volume_changed")
        if phase == "halted":
            self.hold()
            return EXIT_HALTED
        self.say(f"recovering a deploy that stopped in {phase}")
        if phase == "starting":
            return self.attempt_failed()
        if phase == "returning":
            return self.finish_return()
        return self.cancel("interrupted")

    def halt_unusable(self, reason):
        if reason == "record_unreadable":
            self.record = {
                "schema": SCHEMA,
                "deployId": new_deploy_id(),
                "kind": "deploy",
                "target": None,
                "startedAt": utc_now(),
            }
        self.record.update(startedFrom="halted", fallback=None, dataVolumeSerial=self.serial)
        self.hold()
        self.stop_server()
        return self.halt(reason, clear_fallback=True)

    def shutting_down(self):
        try:
            done = subprocess.run(
                ["systemctl", "is-system-running"], capture_output=True, text=True, timeout=10, check=False
            )
        except (OSError, subprocess.TimeoutExpired):
            return False
        return done.stdout.strip() == "stopping"

    def resume(self):
        mode = self.mode()
        if mode != "boot-hold":
            raise Refused("host_mode_not_boot_hold", f"resume refused in mode '{mode}' (requires boot-hold)")
        self.lock()
        self.require_ended()
        atomic_write(self.mode_file, "normal\n")
        atomic_write(self.start_ok_file, "ok\n")
        return EXIT_OK

    def status(self):
        report = {"selected": self.selected(), "serverHold": os.path.exists(self.hold_file)}
        fields = ("deployId", "kind", "phase", "result", "reason", "verified", "target", "startedAt", "updatedAt")
        try:
            record = self.read_record()
        except RecordUnreadable:
            record = {"reason": "record_unreadable"}
        if record is None and report["selected"] is None:
            print("null")
            return EXIT_OK
        for field in fields:
            report[field] = (record or {}).get(field)
        fallback = (record or {}).get("fallback") or {}
        report["fallback"] = fallback.get("release")
        report["backupKept"] = bool(fallback.get("backup"))
        print(json.dumps(report, sort_keys=True))
        return EXIT_OK

    def launch(self, action, options):
        deploy_id = new_deploy_id()
        tool = [sys.executable, "-I", os.path.realpath(__file__), "--serial", self.serial, "--hostctl", self.hostctl]
        if self.root:
            tool += ["--test-root", self.root]
        unit = [
            "systemd-run", f"--unit=afdesk-deploy-{deploy_id}", "--description=Nara server deploy",
            "--wait", "--pipe", "--collect", "--quiet",
            "--property=KillMode=control-group",
            "--property=TimeoutStopSec=900",
            f"--property=ExecStopPost=-{self.hostctl} deploy-recover --only {deploy_id}",
            "--", *tool, action, "--id", deploy_id, *options,
        ]
        try:
            code = subprocess.run(unit, stdin=subprocess.DEVNULL, check=False).returncode
        except OSError as err:
            raise HostError(f"systemd-run: {err}") from err
        try:
            record = self.read_record()
        except RecordUnreadable:
            record = None
        if not record or record["deployId"] != deploy_id:
            return code if 0 <= code <= EXIT_HALTED else EXIT_REFUSED
        if record["phase"] == "halted":
            return EXIT_HALTED
        if record["result"] == "rolled_back":
            return EXIT_RETURNED if record["kind"] == "deploy" else EXIT_OK
        return EXIT_OK if record["result"] == "confirmed" else EXIT_REFUSED

    def link_commands(self, release):
        os.makedirs(self.local_bin, exist_ok=True)
        for name in (SERVER, HOST_CLI):
            path = f"{self.local_bin}/{name}"
            target = f"{self.root}/opt/afdesk/current/{name}"
            if os.path.islink(path) and os.readlink(path) == target:
                continue
            if os.path.lexists(path) and sha256_file(path) != self.manifest(release)["files"][name]:
                raise Refused("release_invalid", f"{path} is not the selected release; move it away first")
            replace_link(path, target)
            self.step_done()

    def running_version(self):
        try:
            return self.answer()[1].get("version")
        except (OSError, ValueError, AttributeError, http.client.HTTPException):
            return None

    def init_layout(self, lock_fd, first_release, version, migrations):
        self.lock(lock_fd)
        self.require_ended()
        selected = self.selected()
        if selected:
            self.link_commands(selected)
            self.say(f"release layout is ready ({selected}); use deploy to change the release")
            return EXIT_OK
        old = [f"{self.local_bin}/{name}" for name in (SERVER, HOST_CLI)]
        installed = [os.path.isfile(path) and not os.path.islink(path) for path in old]
        if not any(installed) and not first_release:
            self.say("no server is installed yet; the release layout was not created")
            return EXIT_OK
        os.makedirs(self.releases, mode=0o755, exist_ok=True)
        staging = f"{self.releases}/.staging-first"
        shutil.rmtree(staging, ignore_errors=True)
        try:
            if any(installed):
                release = self.adopt_installed(old, staging, version, migrations)
            else:
                shutil.copytree(first_release, staging, symlinks=True)
                seal_tree(staging)
                release = self.name_first_release(staging)
                self.install_tree(staging, release)
                self.select(release)
                self.link_commands(release)
        finally:
            shutil.rmtree(staging, ignore_errors=True)
        self.say(f"first release is {release}")
        return EXIT_OK

    def name_first_release(self, tree):
        manifest = check_tree(tree, first_release=True)
        return f"{manifest['version']}-{sha256_file(f'{tree}/release.json')[:8]}"

    def adopt_installed(self, old, staging, version, migrations):
        source = self.old_migrations if os.path.isdir(self.old_migrations) else migrations
        if not source or not all(os.path.isfile(path) for path in old):
            raise Refused("release_invalid", "the installed server, af-desk-host and migrations are not all there")
        version = version or self.running_version()
        if not version or not VERSION.fullmatch(version):
            raise Refused("release_invalid", "cannot read the installed version; pass --server-version")
        was_running = self.user_manager_active()
        if was_running:
            self.require_no_active_runs()
        try:
            if was_running:
                if not self.stop_server():
                    raise Refused("stop_failed")
                self.require_no_active_runs()
            os.makedirs(staging)
            for path in old:
                shutil.copyfile(path, f"{staging}/{os.path.basename(path)}")
            shutil.copytree(source, f"{staging}/drizzle", symlinks=True)
            manifest = build_manifest(staging, version, None, 0, machine_target())
            write_manifest(staging, manifest)
            seal_tree(staging)
            release = self.name_first_release(staging)
            self.install_tree(staging, release)
            self.select(release)
            self.link_commands(release)
        except BaseException:
            if was_running:
                self.start_server()
            raise
        if source == self.old_migrations:
            shutil.rmtree(self.old_migrations)
        return release

    def user_manager_active(self):
        try:
            done = subprocess.run(
                ["systemctl", "is-active", f"user@{self.uid}.service"],
                capture_output=True, text=True, timeout=10, check=False,
            )
        except (OSError, subprocess.TimeoutExpired) as err:
            raise HostError(f"systemctl: {err}") from err
        return done.stdout.strip() not in ("inactive", "failed", "unknown")


def write_manifest(tree, manifest):
    with open(f"{tree}/release.json", "w", encoding="utf-8") as fh:
        json.dump(manifest, fh, indent=2, sort_keys=True)
        fh.write("\n")


def plain_entry(entry):
    entry.mtime = entry.uid = entry.gid = 0
    entry.uname = entry.gname = ""
    return entry


def pack(args):
    if args.git_sha and not GIT_SHA.fullmatch(args.git_sha):
        raise Refused("release_invalid", "gitSha")
    os.makedirs(args.tree)
    shutil.copyfile(args.server, f"{args.tree}/{SERVER}")
    shutil.copyfile(args.host_cli, f"{args.tree}/{HOST_CLI}")
    shutil.copytree(args.migrations, f"{args.tree}/drizzle")
    target = machine_target(args.target)
    write_manifest(
        args.tree,
        build_manifest(args.tree, args.version, args.git_sha or None, args.build_number, target),
    )
    seal_tree(args.tree)
    if args.bundle:
        with (
            open(args.bundle, "xb") as out,
            gzip.GzipFile(filename="", mode="wb", fileobj=out, mtime=0) as packed,
            tarfile.open(fileobj=packed, mode="w", format=tarfile.PAX_FORMAT) as archive,
        ):
            for name in sorted(os.listdir(args.tree)):
                archive.add(f"{args.tree}/{name}", arcname=name, filter=plain_entry)
        print(sha256_file(args.bundle))
    return EXIT_OK


def parse_args(argv):
    parser = argparse.ArgumentParser(prog="afdesk-release")
    parser.add_argument("--test-root", default="")
    parser.add_argument("--serial", default="")
    parser.add_argument("--hostctl", default="/usr/local/sbin/afdesk-hostctl")
    commands = parser.add_subparsers(dest="command", required=True)
    for name in ("launch-deploy", "deploy"):
        command = commands.add_parser(name)
        command.add_argument("--release", required=True)
        command.add_argument("--sha256", required=True)
        command.add_argument("--id", default="")
    for name in ("launch-rollback", "rollback"):
        command = commands.add_parser(name)
        command.add_argument("--restore-db", action="store_true")
        command.add_argument("--id", default="")
    recover = commands.add_parser("recover")
    recover.add_argument("--boot", action="store_true")
    recover.add_argument("--only", default="")
    commands.add_parser("resume")
    commands.add_parser("status")
    layout = commands.add_parser("init-layout")
    layout.add_argument("--lock-fd", type=int)
    layout.add_argument("--first-release", default="")
    layout.add_argument("--server-version", default="")
    layout.add_argument("--migrations", default="")
    packer = commands.add_parser("pack")
    for name in ("--server", "--host-cli", "--migrations", "--version", "--tree"):
        packer.add_argument(name, required=True)
    packer.add_argument("--git-sha", default="")
    packer.add_argument("--build-number", type=int, default=0)
    packer.add_argument("--target", default="")
    packer.add_argument("--bundle", default="")
    commands.add_parser("db-fingerprint").add_argument("--db", required=True)
    commands.add_parser("db-has-limit-resume-state").add_argument("--home", required=True)
    commands.add_parser("db-check-legacy-running").add_argument("--home", required=True)
    backup = commands.add_parser("db-backup")
    backup.add_argument("--db", required=True)
    backup.add_argument("--to", required=True)
    return parser.parse_args(argv)


def run(args):
    if args.command == "pack":
        return pack(args)
    if args.command == "db-fingerprint":
        print(fingerprint(args.db))
        return EXIT_OK
    if args.command == "db-has-limit-resume-state":
        print("1" if has_limit_resume_state(args.home) else "0")
        return EXIT_OK
    if args.command == "db-check-legacy-running":
        print(check_legacy_running_state(args.home))
        return EXIT_OK
    if args.command == "db-backup":
        back_up(args.db, args.to)
        return EXIT_OK
    host = Host(args.test_root, args.serial, args.hostctl)
    if args.command == "launch-deploy":
        return host.launch("deploy", ["--release", os.path.abspath(args.release), "--sha256", args.sha256])
    if args.command == "launch-rollback":
        return host.launch("rollback", ["--restore-db"] if args.restore_db else [])
    if args.command == "deploy":
        return host.deploy(args.release, args.sha256, args.id or new_deploy_id())
    if args.command == "rollback":
        return host.rollback(args.restore_db, args.id or new_deploy_id())
    if args.command == "recover":
        return host.recover(args.boot, args.only)
    if args.command == "resume":
        return host.resume()
    if args.command == "init-layout":
        return host.init_layout(args.lock_fd, args.first_release, args.server_version, args.migrations)
    return host.status()


def main():
    os.umask(0o022)
    try:
        return run(parse_args(sys.argv[1:]))
    except (Refused, HostError) as err:
        print(f"afdesk-hostctl: {err}", file=sys.stderr)
        return EXIT_REFUSED


if __name__ == "__main__":
    sys.exit(main())
