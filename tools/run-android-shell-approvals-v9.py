import argparse
import hashlib
import json
import os
import queue
import re
import secrets
import shlex
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import threading
import time
import urllib.error
import urllib.parse
import urllib.request
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent
MIGRATIONS_DIR = REPO_ROOT / "server-rs" / "crates" / "af-desk-db" / "migrations"
TEST_CLASS = "com.agentflow.mobile.e2e.ShellAndApprovalsRealServerE2eTest"
TEST_METHOD = "verifiesFourTabShellDarkLightAndRealApprovalEmptyErrorRejectApproveFlows"
TEST_RUNNER = "com.agentflow.mobile.test/androidx.test.runner.AndroidJUnitRunner"
RESTORABLE_NIGHT_MODES = ("yes", "no", "auto")
STATUS_START = 1
STATUS_OK = 0
INSTRUMENTATION_RESULT_OK = -1
AUTH_SESSION_TEXT = "로그인 화면에서 세션이 풀리는 원인을 확인해 줘."
READONLY_PROJECT_NAME = "agentflow-desk"
PROJECT_COUNT = 24
BOTS = (
    ("v9-deep-drill", "deep-drill", "딥 드릴"),
    ("v9-pr-review", "pr-review", "PR 리뷰"),
    ("v9-ui-design", "ui-design", "UI 디자인"),
)
ROOMS = (
    ("v9-room-design", "설계 검토방", ["v9-deep-drill", "v9-ui-design"]),
    ("v9-room-release", "릴리스 점검방", ["v9-pr-review", "v9-deep-drill"]),
)
APPROVALS = (
    {
        "botId": "v9-pr-review",
        "runId": "v9-run-docs",
        "stepId": "v9-step-docs-reject",
        "actionClass": "write_external",
        "tool": "docs.reject",
        "target": "docs 공개 채널",
        "botExplanation": "검토 의견을 docs 공개 채널로 보냅니다.",
        "reversible": False,
        "tainted": True,
    },
    {
        "botId": "v9-deep-drill",
        "runId": "v9-run-readme",
        "stepId": "v9-step-file-edit",
        "actionClass": "write_scoped",
        "tool": "file.edit",
        "target": "README.md",
        "botExplanation": "README.md 한 파일을 수정합니다.",
        "reversible": True,
        "tainted": False,
    },
)
MOCK_CLAUDE = """#!/bin/sh
if [ "$1" = "--version" ]; then
  echo '2.1.300 (Claude Code)'
  exit 0
fi
if [ "$1" = "auth" ]; then
  echo '{"loggedIn":false}'
  exit 0
fi
echo '{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired. Please run /login","session_id":"v9-auth-1","api_error_status":401}'
exit 1
"""
AUTOSEND_PATH = re.compile(r"^/api/sessions$|/(messages|turns|send)$")
CAPTURE_NAME = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]{0,80}$")
EXPLICIT_LOGIN_EXPIRY = re.compile(
    r"(?:^|: )(?:(?:(?:your |oauth |access )?(?:session|token|login) (?:has |is )?expired|expired token)(?=$|[.,!:]| and )"
    r"|(?:로그인 |액세스 )?(?:세션|토큰|인증|로그인)[이가]? 만료 ?(?:됐습니다|되었습니다|됐어요|되었어요|됨|되어 |돼 |$))",
    re.IGNORECASE,
)


class RunnerError(Exception):
    pass


def parse_instrumentation(stdout):
    statuses = []
    fields = {}
    last_key = None
    result_codes = []
    for line in stdout.splitlines():
        status = re.match(r"^INSTRUMENTATION_STATUS: ([A-Za-z0-9_]+)=(.*)$", line)
        status_code = re.match(r"^INSTRUMENTATION_STATUS_CODE: (-?\d+)\s*$", line)
        result_code = re.match(r"^INSTRUMENTATION_CODE: (-?\d+)\s*$", line)
        if status:
            last_key = status.group(1)
            fields[last_key] = status.group(2)
        elif status_code:
            statuses.append(
                {"class": fields.get("class"), "test": fields.get("test"), "code": int(status_code.group(1))}
            )
            fields = {}
            last_key = None
        elif result_code:
            result_codes.append(int(result_code.group(1)))
            last_key = None
        elif line.startswith("INSTRUMENTATION_"):
            last_key = None
        elif last_key is not None:
            fields[last_key] += "\n" + line
    return statuses, result_codes


def evaluate_instrumentation(returncode, stdout):
    if returncode != 0:
        return False, f"adb shell exited with {returncode}"
    for marker in ("FAILURES!!!", "INSTRUMENTATION_FAILED", "Process crashed"):
        if marker in stdout:
            return False, f"output contains {marker}"
    statuses, result_codes = parse_instrumentation(stdout)
    expected = [(TEST_CLASS, TEST_METHOD, STATUS_START), (TEST_CLASS, TEST_METHOD, STATUS_OK)]
    actual = [(s["class"], s["test"], s["code"]) for s in statuses]
    if actual != expected:
        return False, f"test status sequence {actual!r} is not exactly start then OK for {TEST_METHOD}"
    if result_codes != [INSTRUMENTATION_RESULT_OK]:
        return False, f"INSTRUMENTATION_CODE {result_codes!r} is not exactly [{INSTRUMENTATION_RESULT_OK}]"
    ok_lines = [line.strip() for line in stdout.splitlines() if line.strip().startswith("OK (")]
    if ok_lines != ["OK (1 test)"]:
        return False, f"summary {ok_lines!r} is not exactly OK (1 test)"
    return True, "1 test started and finished with STATUS_CODE 0"


def log(stage, detail=""):
    suffix = f" {detail}" if detail else ""
    print(f"[shell-approvals-v9] {stage}{suffix}", flush=True)


class Adb:
    def __init__(self, adb_bin, serial):
        self.adb_bin = adb_bin
        self.serial = serial

    def run(self, args, timeout=60, check=True, binary=False):
        proc = subprocess.run(
            [self.adb_bin, "-s", self.serial, *args],
            capture_output=True,
            timeout=timeout,
            check=False,
        )
        if check and proc.returncode != 0:
            raise RunnerError(f"adb {args[0]} failed with exit {proc.returncode}")
        if binary:
            return proc.stdout
        return proc.stdout.decode("utf-8", "replace")

    def ensure_device(self):
        state = self.run(["get-state"], timeout=20).strip()
        if state != "device":
            raise RunnerError(f"device state is '{state}', expected 'device'")

    def reverse(self, device_port, host_port):
        self.run(["reverse", f"tcp:{device_port}", f"tcp:{host_port}"])

    def reverse_remove(self, device_port):
        self.run(["reverse", "--remove", f"tcp:{device_port}"], check=False)

    def night_mode(self):
        out = self.run(["shell", "cmd", "uimode", "night"]).strip().lower()
        values = re.findall(r"^\s*night mode:\s*(\S+)\s*$", out, re.MULTILINE)
        if len(values) != 1 or values[0] not in RESTORABLE_NIGHT_MODES:
            raise RunnerError(
                "device night mode is not reliably restorable; set it to yes, no or auto before running"
            )
        return values[0]

    def set_night_mode(self, value):
        self.run(["shell", "cmd", "uimode", "night", value])

    def screencap(self):
        return self.run(["exec-out", "screencap", "-p"], timeout=60, binary=True)


class FaultProxy:
    def __init__(self, upstream_port):
        self.upstream_port = upstream_port
        self.lock = threading.Lock()
        self.mode = "normal"
        self.live = set()
        self.post_log = []
        self.mark_index = None
        self.listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        self.listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        self.listener.bind(("127.0.0.1", 0))
        self.listener.listen(64)
        self.port = self.listener.getsockname()[1]
        self.stopped = threading.Event()
        self.thread = threading.Thread(target=self.accept_loop, daemon=True)

    def start(self):
        self.thread.start()

    def stop(self):
        self.stopped.set()
        try:
            self.listener.close()
        except OSError:
            pass
        self.close_live()

    def set_mode(self, mode):
        with self.lock:
            self.mode = mode
        if mode == "cut":
            self.close_live()

    def close_live(self):
        with self.lock:
            socks = list(self.live)
            self.live.clear()
        for sock in socks:
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            try:
                sock.close()
            except OSError:
                pass

    def mark(self):
        with self.lock:
            self.mark_index = len(self.post_log)

    def autosend_since_mark(self):
        with self.lock:
            if self.mark_index is None:
                raise RunnerError("verify_zero_autosend called before mark_before_starter")
            entries = self.post_log[self.mark_index:]
        return [path for path in entries if AUTOSEND_PATH.search(path)]

    def accept_loop(self):
        while not self.stopped.is_set():
            try:
                client, _ = self.listener.accept()
            except OSError:
                return
            threading.Thread(target=self.handle, args=(client,), daemon=True).start()

    def track(self, *socks):
        with self.lock:
            for sock in socks:
                self.live.add(sock)

    def untrack(self, *socks):
        with self.lock:
            for sock in socks:
                self.live.discard(sock)
        for sock in socks:
            try:
                sock.close()
            except OSError:
                pass

    def read_head(self, client):
        client.settimeout(30)
        data = b""
        while b"\r\n\r\n" not in data:
            chunk = client.recv(65536)
            if not chunk:
                return None, b""
            data += chunk
            if len(data) > 262144:
                return None, b""
        head, rest = data.split(b"\r\n\r\n", 1)
        client.settimeout(None)
        return head, rest

    def handle(self, client):
        upstream = None
        self.track(client)
        try:
            head, rest = self.read_head(client)
            if head is None:
                return
            lines = head.decode("iso-8859-1").split("\r\n")
            parts = lines[0].split(" ")
            if len(parts) < 3:
                return
            method = parts[0].upper()
            path = urllib.parse.urlsplit(parts[1]).path
            headers = lines[1:]
            upgrade = any(h.lower().startswith("upgrade:") for h in headers)
            with self.lock:
                mode = self.mode
                if method == "POST":
                    self.post_log.append(path)
            if mode == "cut":
                return
            if mode == "error500" and method == "GET" and path == "/api/bots/approvals":
                body = json.dumps({"error": {"code": "internal", "message": "Internal error"}}).encode()
                client.sendall(
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\n"
                    + f"Content-Length: {len(body)}\r\nConnection: close\r\n\r\n".encode()
                    + body
                )
                return
            if not upgrade:
                headers = [
                    h for h in headers
                    if not h.lower().startswith(("connection:", "keep-alive:", "proxy-connection:"))
                ]
                headers.append("Connection: close")
            forwarded = ("\r\n".join([lines[0], *headers]) + "\r\n\r\n").encode("iso-8859-1") + rest
            upstream = socket.create_connection(("127.0.0.1", self.upstream_port), timeout=10)
            upstream.settimeout(None)
            self.track(upstream)
            upstream.sendall(forwarded)
            pump = threading.Thread(target=self.pipe, args=(client, upstream), daemon=True)
            pump.start()
            self.pipe(upstream, client)
        except OSError:
            pass
        finally:
            if upstream is not None:
                self.untrack(upstream)
            self.untrack(client)

    @staticmethod
    def pipe(src, dst):
        try:
            while True:
                chunk = src.recv(65536)
                if not chunk:
                    break
                dst.sendall(chunk)
        except OSError:
            pass
        try:
            dst.shutdown(socket.SHUT_WR)
        except OSError:
            pass


class Fixture:
    def __init__(self, args):
        self.args = args
        self.adb = Adb(args.adb, args.serial)
        self.root = None
        self.server = None
        self.server_port = None
        self.token = secrets.token_hex(24)
        self.proxy = None
        self.ctrl = None
        self.ctrl_port = None
        self.reverse_ports = []
        self.original_night = None
        self.server_reversed = False
        self.artifacts = Path(args.artifacts_dir).resolve()
        self.secrets_to_redact = [self.token]

    def redact(self, text):
        for value in sorted({v for v in self.secrets_to_redact if v}, key=len, reverse=True):
            text = text.replace(value, "<redacted>")
        return text

    def api(self, method, path, body=None, expect=(200, 201)):
        data = None if body is None else json.dumps(body).encode()
        req = urllib.request.Request(
            f"http://127.0.0.1:{self.server_port}{path}",
            data=data,
            method=method,
            headers={
                "Authorization": f"Bearer {self.token}",
                "Content-Type": "application/json",
                "Host": f"127.0.0.1:{self.server_port}",
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=30) as resp:
                status = resp.status
                raw = resp.read()
        except urllib.error.HTTPError as err:
            status = err.code
            raw = err.read()
        try:
            payload = json.loads(raw.decode("utf-8")) if raw else {}
        except ValueError:
            payload = {}
        if status not in expect:
            code = ""
            if isinstance(payload, dict):
                err_val = payload.get("error")
                code = err_val.get("code", "") if isinstance(err_val, dict) else str(payload.get("code") or err_val or "")
            raise RunnerError(f"{method} {path.split('?')[0]} returned HTTP {status} {code}".strip())
        return payload

    def prepare_root(self):
        self.root = Path(tempfile.mkdtemp(prefix="af-shell-approvals-v9-")).resolve()
        for name in ("lock", "data", "home", "bin", "projects"):
            (self.root / name).mkdir(mode=0o700)
        token_file = self.root / "token"
        fd = os.open(token_file, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w") as fh:
            fh.write(self.token)
        (self.root / "host-mode").write_text("normal\n")
        (self.root / "data" / "settings.json").write_text(
            json.dumps({"sessions": {"autoRetry": False}})
        )
        mock = self.root / "bin" / "claude"
        mock.write_text(MOCK_CLAUDE)
        mock.chmod(0o755)
        self.artifacts.mkdir(parents=True, exist_ok=True)

    def start_server(self):
        server_bin = Path(self.args.server_bin).resolve()
        if not server_bin.is_file() or not os.access(server_bin, os.X_OK):
            raise RunnerError("AFDESK_SERVER_BIN is not an executable file")
        if not MIGRATIONS_DIR.is_dir():
            raise RunnerError("migrations directory is missing from this checkout")
        env = {
            "PATH": "/usr/bin:/bin",
            "HOME": str(self.root / "home"),
            "TMPDIR": str(self.root),
            "LANG": "C.UTF-8",
            "AFDESK_TEST": "1",
            "AFDESK_ISOLATED_BIN_DIR": str(self.root / "bin"),
        }
        cmd = [
            str(server_bin),
            "--host", "127.0.0.1",
            "--port", "0",
            "--token-file", str(self.root / "token"),
            "--lock-home", str(self.root / "lock"),
            "--data-dir", str(self.root / "data"),
            "--migrations-dir", str(MIGRATIONS_DIR),
            "--headless-host",
            "--host-mode-file", str(self.root / "host-mode"),
            "--instance-id", "android-shell-approvals-v9",
        ]
        stderr_file = open(self.root / "server.stderr", "wb")
        self.server = subprocess.Popen(
            cmd,
            cwd=str(self.root),
            env=env,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.PIPE,
            stderr=stderr_file,
            start_new_session=True,
        )
        stderr_file.close()
        lines = queue.Queue()

        def reader():
            for raw in self.server.stdout:
                lines.put(raw)

        threading.Thread(target=reader, daemon=True).start()
        deadline = time.time() + 60
        while time.time() < deadline:
            if self.server.poll() is not None:
                raise RunnerError(f"server exited early with code {self.server.returncode}")
            try:
                raw = lines.get(timeout=0.5)
            except queue.Empty:
                continue
            try:
                ready = json.loads(raw.decode("utf-8"))
            except ValueError:
                continue
            if isinstance(ready, dict) and ready.get("ready") is True and isinstance(ready.get("port"), int):
                self.server_port = ready["port"]
                log("server_ready")
                return
        raise RunnerError("server did not report ready within 60s")

    def seed_projects(self):
        projects = []
        for index in range(PROJECT_COUNT):
            name = READONLY_PROJECT_NAME if index == 0 else f"v9-project-{index + 1:02d}"
            path = self.root / "projects" / name
            path.mkdir()
            (path / "README.md").write_text(f"# {name}\n")
            body = {"name": name, "path": str(path)}
            if index == 0:
                body["autonomy"] = "read_only"
            created = self.api("POST", "/api/projects", body)
            project = created.get("project", created)
            if index == 0 and project.get("autonomy") != "read_only":
                raise RunnerError("read-only project was not stored with autonomy=read_only")
            project_id = project.get("id")
            if not isinstance(project_id, str) or not project_id:
                raise RunnerError(f"project create response for {name} had no id")
            projects.append({"id": project_id, "name": name, "path": path})
        log("projects_seeded", str(PROJECT_COUNT))
        return projects

    def seed_auth_required_session(self, project):
        created = self.api(
            "POST",
            "/api/sessions",
            {
                "projectId": project["id"],
                "provider": "claude",
                "title": AUTH_SESSION_TEXT,
                "text": AUTH_SESSION_TEXT,
            },
        )
        sid = created.get("sessionId")
        if not isinstance(sid, str) or not sid:
            raise RunnerError("session create response had no sessionId")
        deadline = time.time() + 60
        snap = {}
        while time.time() < deadline:
            snap = self.api("GET", f"/api/sessions/{urllib.parse.quote(sid, safe='')}/snapshot")
            turns = snap.get("turns") or []
            settled = [t for t in turns if t.get("status") not in ("running", "starting", "queued")]
            if (snap.get("session") or {}).get("status") == "idle" and turns and len(settled) == len(turns):
                break
            time.sleep(0.25)
        else:
            raise RunnerError("auth session did not settle within 60s")
        rows = [row for row in snap.get("items") or [] if isinstance(row, dict)]
        last = max(
            enumerate(rows),
            key=lambda pair: (pair[1].get("position") if isinstance(pair[1].get("position"), int) else -1, pair[0]),
            default=(0, {}),
        )[1]
        item = last.get("item") or {}
        error = (item.get("error") or {}) if item.get("kind") == "error" else {}
        code = str(error.get("code") or "")
        first_line = str(error.get("message") or "").split("\n", 1)[0]
        statuses = [str(t.get("status")) for t in snap.get("turns") or []]
        if "failed" not in statuses or code != "auth_required":
            raise RunnerError(
                f"expected genuine auth_required failed turn as last item, got statuses={statuses} code={code!r}"
            )
        if not EXPLICIT_LOGIN_EXPIRY.search(first_line):
            raise RunnerError("auth_required message does not classify as RecentSessionLogin.EXPIRED")
        log("auth_required_expired_verified")
        self.verify_home_recent_session(project, sid)
        log("auth_required_session_seeded")

    def verify_home_recent_session(self, project, sid):
        snapshot = self.api("GET", "/api/snapshot")
        listed = [
            p for p in snapshot.get("projects") or []
            if p.get("id") == project["id"] and not p.get("archivedAt")
        ]
        if len(listed) != 1:
            raise RunnerError(f"snapshot projects must contain {project['name']} exactly once, got {len(listed)}")
        sessions = [s for s in snapshot.get("sessions") or [] if s.get("id") == sid]
        if len(sessions) != 1:
            raise RunnerError(f"snapshot sessions must contain the auth session exactly once, got {len(sessions)}")
        session = sessions[0]
        session_project = str(session.get("projectId") or "").strip()
        if session_project != project["id"]:
            raise RunnerError(
                f"auth session projectId={session_project!r} does not match seeded project {project['name']}"
            )
        if session.get("archivedAt") or str(session.get("status") or "").lower() == "archived":
            raise RunnerError("auth session is archived and would be hidden from Home")
        if session.get("title") != AUTH_SESSION_TEXT:
            raise RunnerError(f"auth session title={session.get('title')!r} does not match the Home row text")
        log("home_recent_session_verified", f"project={project['name']}")

    def seed_bots_and_rooms(self):
        for bot_id, slug, name in BOTS:
            self.api("POST", "/api/bots", {"botId": bot_id, "slug": slug, "displayName": name})
        for room_id, name, members in ROOMS:
            self.api(
                "POST",
                "/api/rooms",
                {"roomId": room_id, "name": name, "mode": "pipeline", "memberBotIds": members},
            )
        listed = self.api("GET", "/api/bots/approvals")
        if listed.get("approvals"):
            raise RunnerError("approvals must start empty")
        log("bots_and_rooms_seeded", f"bots={len(BOTS)} rooms={len(ROOMS)}")

    def create_approvals(self):
        existing = self.api("GET", "/api/bots/approvals").get("approvals") or []
        if existing:
            raise RunnerError("create_approvals expects an empty approval queue")
        for spec in APPROVALS:
            body = dict(spec)
            bot_id = body.pop("botId")
            bot_path = urllib.parse.quote(bot_id, safe="")
            run = self.api("POST", f"/api/bots/{bot_path}/runs", {"runId": body["runId"], "domain": "custom"})
            if run.get("runId") != body["runId"]:
                raise RunnerError(f"run seed for {bot_id} returned runId={run.get('runId')!r}")
            body["ttlSec"] = 600
            body["payloadSha256"] = hashlib.sha256(
                f"{bot_id}:{body['runId']}:{body['stepId']}:{body['tool']}".encode()
            ).hexdigest()
            self.api("POST", f"/api/bots/{bot_path}/approvals", body)
        pending = self.api("GET", "/api/bots/approvals?status=pending").get("approvals") or []
        if len(pending) != len(APPROVALS):
            raise RunnerError(f"expected {len(APPROVALS)} pending approvals, got {len(pending)}")
        self.verify_approval_cards(pending)

    @staticmethod
    def verify_approval_cards(pending):
        by_run = {card.get("runId"): card for card in pending}
        for spec in APPROVALS:
            card = by_run.get(spec["runId"])
            if card is None:
                raise RunnerError(f"pending approvals missing run {spec['runId']}")
            descriptor = card.get("descriptor") or {}
            actual = {
                "tool": descriptor.get("tool"),
                "target": descriptor.get("target"),
                "botExplanation": card.get("botExplanation"),
            }
            expected = {key: spec[key] for key in actual}
            if actual != expected:
                raise RunnerError(f"approval card for {spec['runId']} lost fixture metadata: {actual!r}")
        log("approval_cards_verified", f"count={len(APPROVALS)}")

    def issue_pair_uri(self):
        issued = self.api(
            "POST",
            "/api/network/mobile-pair",
            {"allowLoopback": True, "scope": "mobile:standard"},
        )
        pair_uri = issued.get("pairUri")
        if not isinstance(pair_uri, str) or not pair_uri.startswith("agentflow://pair?"):
            raise RunnerError("mobile-pair response had no agentflow pair URI")
        host = urllib.parse.parse_qs(urllib.parse.urlsplit(pair_uri).query).get("host", [""])[0]
        if host != f"http://127.0.0.1:{self.server_port}":
            raise RunnerError("pair URI is not bound to the isolated loopback server")
        code = issued.get("code")
        if isinstance(code, str):
            self.secrets_to_redact.append(code)
        self.secrets_to_redact.append(pair_uri)
        return pair_uri

    def capture(self, name):
        if not CAPTURE_NAME.match(name):
            raise RunnerError("invalid capture name")
        png = self.adb.screencap()
        if not png.startswith(b"\x89PNG"):
            raise RunnerError("screencap did not return a PNG")
        (self.artifacts / f"{name}.png").write_bytes(png)

    def restore_network(self):
        self.proxy.set_mode("normal")
        if not self.server_reversed:
            self.adb.reverse(self.server_port, self.proxy.port)
            self.server_reversed = True

    def cut_network(self):
        self.proxy.set_mode("cut")
        if self.server_reversed:
            self.adb.reverse_remove(self.server_port)
            self.server_reversed = False

    def control(self, action, query):
        if action == "restore":
            self.restore_network()
        elif action == "theme":
            mode = query.get("mode", [""])[0]
            if mode not in ("dark", "light"):
                raise RunnerError("theme mode must be dark or light")
            self.adb.set_night_mode("yes" if mode == "dark" else "no")
        elif action == "capture":
            self.capture(query.get("name", [""])[0])
        elif action == "mark_before_starter":
            self.proxy.mark()
        elif action == "verify_zero_autosend":
            sent = self.proxy.autosend_since_mark()
            if sent:
                raise RunnerError(f"starter rows triggered {len(sent)} send request(s)")
        elif action == "error500":
            self.proxy.set_mode("error500")
        elif action == "cut":
            self.cut_network()
        elif action == "create_approvals":
            self.create_approvals()
        else:
            raise RunnerError("unknown control action")
        log("ctrl", action if action != "capture" else f"capture {query.get('name', [''])[0]}")

    def start_ctrl(self):
        fixture = self

        class Handler(BaseHTTPRequestHandler):
            def do_POST(self):
                parts = urllib.parse.urlsplit(self.path)
                length = int(self.headers.get("Content-Length") or 0)
                if length:
                    self.rfile.read(length)
                status, body = 200, b"ok"
                if not parts.path.startswith("/__test_ctrl/"):
                    status, body = 404, b"not found"
                else:
                    try:
                        fixture.control(parts.path[len("/__test_ctrl/"):], urllib.parse.parse_qs(parts.query))
                    except (RunnerError, OSError, subprocess.SubprocessError) as err:
                        log("ctrl_failed", fixture.redact(str(err)))
                        status, body = 500, b"ctrl failed"
                self.send_response(status)
                self.send_header("Content-Type", "text/plain")
                self.send_header("Content-Length", str(len(body)))
                self.send_header("Connection", "close")
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *_args):
                return

        self.ctrl = ThreadingHTTPServer(("127.0.0.1", 0), Handler)
        self.ctrl.daemon_threads = True
        self.ctrl_port = self.ctrl.server_address[1]
        threading.Thread(target=self.ctrl.serve_forever, daemon=True).start()

    def wire_device(self):
        self.adb.ensure_device()
        self.original_night = self.adb.night_mode()
        self.adb.reverse(self.ctrl_port, self.ctrl_port)
        self.reverse_ports.append(self.ctrl_port)
        self.restore_network()
        log("device_wired")

    def run_instrumentation(self, pair_uri):
        remote = " ".join(
            shlex.quote(part)
            for part in [
                "am", "instrument", "-w", "-r",
                "-e", "class", TEST_CLASS,
                "-e", "afdesk_pair_uri", pair_uri,
                "-e", "afdesk_proxy_ctrl_url", f"http://127.0.0.1:{self.ctrl_port}",
                TEST_RUNNER,
            ]
        )
        log("instrumentation_start")
        try:
            proc = subprocess.run(
                [self.adb.adb_bin, "-s", self.adb.serial, "shell", remote],
                capture_output=True,
                timeout=self.args.timeout,
                check=False,
            )
        except subprocess.TimeoutExpired:
            raise RunnerError(f"instrumentation exceeded {self.args.timeout}s") from None
        stdout = proc.stdout.decode("utf-8", "replace")
        stderr = proc.stderr.decode("utf-8", "replace")
        output = self.redact(stdout)
        (self.artifacts / "instrumentation.txt").write_text(output)
        (self.artifacts / "instrumentation.stderr.txt").write_text(self.redact(stderr))
        sys.stdout.write(output)
        passed, reason = evaluate_instrumentation(proc.returncode, stdout)
        log("instrumentation_verdict", self.redact(reason))
        return passed

    def device_cleanup(self, stage, action):
        try:
            action()
        except (RunnerError, OSError, subprocess.SubprocessError):
            log("device_cleanup_failed", stage)

    def teardown(self):
        if self.server_port is not None and self.server_reversed:
            self.device_cleanup("server_reverse", lambda: self.adb.reverse_remove(self.server_port))
        for port in self.reverse_ports:
            self.device_cleanup("ctrl_reverse", lambda port=port: self.adb.reverse_remove(port))
        if self.original_night in RESTORABLE_NIGHT_MODES:
            self.device_cleanup("night_mode", lambda: self.adb.set_night_mode(self.original_night))
        if self.ctrl is not None:
            self.ctrl.shutdown()
            self.ctrl.server_close()
        if self.proxy is not None:
            self.proxy.stop()
        if self.server is not None and self.server.poll() is None:
            self.server.send_signal(signal.SIGTERM)
            try:
                self.server.wait(timeout=20)
            except subprocess.TimeoutExpired:
                self.server.kill()
                self.server.wait(timeout=10)
        if self.server is not None:
            log("server_stopped", f"exit={self.server.returncode}")
        if self.root is not None and self.root.name.startswith("af-shell-approvals-v9-"):
            shutil.rmtree(self.root, ignore_errors=True)

    def run(self):
        try:
            self.prepare_root()
            self.start_server()
            projects = self.seed_projects()
            self.seed_auth_required_session(projects[1])
            self.seed_bots_and_rooms()
            self.proxy = FaultProxy(self.server_port)
            self.proxy.start()
            self.start_ctrl()
            self.wire_device()
            pair_uri = self.issue_pair_uri()
            passed = self.run_instrumentation(pair_uri)
            log("result", "PASS" if passed else "FAIL")
            return 0 if passed else 1
        except (RunnerError, OSError, subprocess.SubprocessError) as err:
            log("error", self.redact(str(err)))
            return 2
        finally:
            self.teardown()


def parse_args():
    parser = argparse.ArgumentParser(
        description="Offline fixture runner for ShellAndApprovalsRealServerE2eTest against an isolated af-desk-server."
    )
    parser.add_argument("--serial", required=True, help="Explicit emulator serial, for example emulator-5554.")
    parser.add_argument("--server-bin", default=os.environ.get("AFDESK_SERVER_BIN"), help="af-desk-server binary. Defaults to AFDESK_SERVER_BIN.")
    parser.add_argument("--adb", default=os.environ.get("ADB") or "adb", help="adb binary. Defaults to ADB or adb on PATH.")
    parser.add_argument("--artifacts-dir", required=True, help="Directory for screenshots and redacted instrumentation output.")
    parser.add_argument("--timeout", type=int, default=1200, help="Instrumentation timeout in seconds.")
    args = parser.parse_args()
    if not args.server_bin:
        parser.error("--server-bin or AFDESK_SERVER_BIN is required")
    return args


if __name__ == "__main__":
    sys.exit(Fixture(parse_args()).run())
