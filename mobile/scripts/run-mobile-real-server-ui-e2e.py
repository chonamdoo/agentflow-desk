import argparse
import json
import os
import shlex
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.parse
import urllib.request
from pathlib import Path

IOS_BUNDLE_ID = "app.agentflow.ios"
ANDROID_APP_ID = "com.agentflow.mobile"
ANDROID_TEST_RUNNER = "com.agentflow.mobile.test/androidx.test.runner.AndroidJUnitRunner"
ANDROID_TEST_CLASS = "com.agentflow.mobile.e2e.McpReadOnlyRealServerE2eTest"
IOS_TEST_FILTER = "AgentFlowUITests/McpReadOnlyRealServerUITests/testBotThreadMcpSectionIsReadOnly"


def log(msg: str) -> None:
    print(f"[mobile-ui-e2e] {msg}", flush=True)


def redact_arg(value) -> str:
    text = str(value)
    if "agentflow://pair" in text or "code=" in text or "afdesk_pair_uri" in text:
        return "<REDACTED>"
    return text


def run_cmd(args, env=None, cwd=None, check=True, capture=True):
    res = subprocess.run(
        args,
        env=env,
        cwd=cwd,
        check=False,
        text=True,
        stdout=subprocess.PIPE if capture else None,
        stderr=subprocess.PIPE if capture else None,
    )
    if check and res.returncode != 0:
        safe_cmd = [redact_arg(item) for item in args]
        out_tail = (res.stdout or "")[-2000:]
        err_tail = (res.stderr or "")[-2000:]
        raise RuntimeError(
            f"Command failed (rc={res.returncode}): {safe_cmd}\nSTDOUT:\n{out_tail}\nSTDERR:\n{err_tail}"
        )
    return res


def pick_free_port() -> int:
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def http_json(port: int, method: str, path: str, token: str, body=None):
    url = f"http://127.0.0.1:{port}{path}"
    payload = json.dumps(body).encode("utf-8") if body is not None else None
    headers = {"Authorization": f"Bearer {token}"}
    if payload is not None:
        headers["Content-Type"] = "application/json"
    req = urllib.request.Request(url, data=payload, headers=headers, method=method)
    with urllib.request.urlopen(req, timeout=15) as resp:
        raw = resp.read().decode("utf-8")
        return resp.status, (json.loads(raw) if raw.strip() else {})


def resolve_server_bin(repo: Path, explicit: str | None) -> Path:
    candidates = []
    if explicit:
        candidates.append(Path(explicit))
    env_bin = os.environ.get("AFDESK_SERVER_BIN")
    if env_bin:
        candidates.append(Path(env_bin))
    candidates.append(repo / "server-rs/target/debug/af-desk-server")
    for candidate in candidates:
        if candidate.is_file() and os.access(candidate, os.X_OK):
            return candidate
    log("Building af-desk-server via cargo build --locked -p af-desk-server")
    run_cmd(
        [
            "cargo",
            "build",
            "--locked",
            "--manifest-path",
            str(repo / "server-rs/Cargo.toml"),
            "-p",
            "af-desk-server",
        ],
        cwd=str(repo),
    )
    built = repo / "server-rs/target/debug/af-desk-server"
    if not built.is_file():
        raise RuntimeError(f"Expected af-desk-server binary at {built}")
    return built


def stop_process(proc: subprocess.Popen | None) -> None:
    if proc is None or proc.poll() is not None:
        return
    proc.terminate()
    try:
        proc.wait(timeout=10)
    except subprocess.TimeoutExpired:
        proc.kill()
        proc.wait(timeout=5)


def start_real_server(repo: Path, server_bin: Path, port: int):
    temp_root = Path(tempfile.mkdtemp(prefix="af-mobile-ui-e2e-"))
    proc = None
    lf = None
    try:
        home_dir = temp_root / "home"
        user_home = temp_root / "user-home"
        iso_bin = temp_root / "isolated-bin"
        home_dir.mkdir(parents=True, exist_ok=True)
        user_home.mkdir(parents=True, exist_ok=True)
        iso_bin.mkdir(parents=True, exist_ok=True)

        token = os.urandom(32).hex()
        token_file = home_dir / "install-token"
        token_file.write_text(token + "\n", encoding="utf-8")
        os.chmod(token_file, 0o600)

        env = os.environ.copy()
        env.update(
            {
                "HOME": str(user_home),
                "CODEDEN_HOME": str(home_dir),
                "AFDESK_HOME": str(home_dir),
                "AFDESK_TEST": "1",
                "AFDESK_ISOLATED_BIN_DIR": str(iso_bin),
                "AFDESK_DISABLE_LIVE_MODEL_DISCOVERY": "1",
                "AFDESK_NO_PATH_REFRESH": "1",
                "CODEDEN_UPDATE_CHECK": "0",
                "XDG_DATA_HOME": str(temp_root / "xdg/data"),
                "XDG_CONFIG_HOME": str(temp_root / "xdg/config"),
                "XDG_STATE_HOME": str(temp_root / "xdg/state"),
                "XDG_CACHE_HOME": str(temp_root / "xdg/cache"),
            }
        )

        server_log = temp_root / "server.log"
        lf = open(server_log, "w", encoding="utf-8")
        proc = subprocess.Popen(
            [
                str(server_bin),
                "--host",
                "127.0.0.1",
                "--port",
                str(port),
                "--token-file",
                str(token_file),
                "--lock-home",
                str(home_dir),
                "--data-dir",
                str(home_dir),
                "--migrations-dir",
                str(repo / "server-rs/crates/af-desk-db/migrations"),
            ],
            env=env,
            stdout=lf,
            stderr=subprocess.STDOUT,
        )

        deadline = time.time() + 25
        while time.time() < deadline:
            try:
                status, _ = http_json(port, "GET", "/api/health", token)
                if status == 200:
                    log(f"af-desk-server ready on 127.0.0.1:{port} (pid={proc.pid})")
                    return proc, temp_root, token, lf
            except Exception:
                if proc.poll() is not None:
                    lf.flush()
                    tail = server_log.read_text(encoding="utf-8", errors="replace")[-600:]
                    raise RuntimeError(f"af-desk-server exited early ({proc.returncode}): {tail}")
                time.sleep(0.25)
        raise RuntimeError("af-desk-server timed out waiting for /api/health")
    except BaseException:
        stop_process(proc)
        if lf is not None:
            lf.close()
        shutil.rmtree(temp_root, ignore_errors=True)
        raise

def seed_mcp_read_only_fixture(port: int, token: str) -> str:
    st, _ = http_json(port, "POST", "/api/setup/complete", token, {})
    assert st < 300, f"setup/complete failed: {st}"

    st, bot_body = http_json(
        port,
        "POST",
        "/api/bots",
        token,
        {
            "displayName": "MCP Verify Bot",
            "role": "MCP Verifier",
            "kind": "assistant",
            "autonomyLevel": 1,
        },
    )
    assert st < 300, f"create bot failed: {st}"
    bot_id = (bot_body.get("bot") or {}).get("botId") or bot_body.get("botId")
    assert bot_id, f"missing botId in {bot_body}"

    for install_id, name, enabled in [
        ("mcp-attached", "Attached MCP", True),
        ("mcp-unattached", "Unattached MCP", False),
    ]:
        st, body = http_json(
            port,
            "POST",
            "/api/mcp-marketplace/install",
            token,
            {
                "installId": install_id,
                "catalogId": "custom",
                "name": name,
                "publisher": "test",
                "trustTier": "community_pinned",
                "category": "dev_code",
                "transport": "stdio",
                "riskTier": "read_only",
                "pinnedVersion": "1.0.0",
                "enabled": enabled,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": "/usr/bin/true",
                    "args": [],
                },
                "secrets": {},
                "targetProviders": ["claude"],
                "targetBotIds": [bot_id],
            },
        )
        assert st == 201, f"install {install_id} failed: {st} {body}"
    log(f"Seeded bot={bot_id} with mcp-attached(enabled) and mcp-unattached(disabled)")
    return bot_id


def issue_pair_uri(port: int, token: str) -> str:
    st, body = http_json(
        port,
        "POST",
        "/api/network/mobile-pair",
        token,
        {"allowLoopback": True, "scope": "mobile:standard"},
    )
    assert st == 200, f"mobile-pair failed: {st}"
    params = {
        "host": f"http://127.0.0.1:{port}",
        "code": body["code"],
        "scope": "mobile:standard",
    }
    env_id = body.get("environmentId") or body.get("envId") or ""
    if env_id:
        params["env"] = env_id
    return "agentflow://pair?" + urllib.parse.urlencode(params)


def run_android_e2e(repo: Path, port: int, token: str, avd: str, temp_root: Path):
    android_sdk = Path(os.environ.get("ANDROID_HOME", str(Path.home() / "Library/Android/sdk")))
    adb = str(android_sdk / "platform-tools/adb")
    emulator = str(android_sdk / "emulator/emulator")
    gradle_env = os.environ.copy()
    gradle_env["ANDROID_HOME"] = str(android_sdk)
    gradle_env["ANDROID_SDK_ROOT"] = str(android_sdk)

    log("Android: building debug APK and androidTest APK")
    run_cmd(
        ["./gradlew", ":app:assembleDebug", ":app:assembleDebugAndroidTest"],
        env=gradle_env,
        cwd=str(repo / "mobile/android"),
    )

    devices_out = run_cmd([adb, "devices"], check=False).stdout
    already_running = any("\tdevice" in line for line in devices_out.splitlines())
    emu_proc = None
    emu_log = None
    try:
        if not already_running:
            log(f"Android: booting emulator AVD '{avd}'")
            emu_log = open(temp_root / "emulator.log", "w", encoding="utf-8")
            emu_proc = subprocess.Popen(
                [emulator, "-avd", avd, "-no-audio", "-no-snapshot-save", "-no-boot-anim"],
                env=gradle_env,
                stdout=emu_log,
                stderr=subprocess.STDOUT,
            )
            run_cmd([adb, "wait-for-device"])
            deadline = time.time() + 180
            while time.time() < deadline:
                r = run_cmd([adb, "shell", "getprop", "sys.boot_completed"], check=False)
                if r.stdout.strip() == "1":
                    break
                time.sleep(2)
            else:
                raise RuntimeError("Android emulator failed to complete boot within 180s")
            time.sleep(3)
            log(f"Android emulator ready (pid={emu_proc.pid})")

        run_cmd([adb, "shell", "input", "keyevent", "82"], check=False)
        run_cmd([adb, "logcat", "-c"])
        run_cmd([adb, "reverse", f"tcp:{port}", f"tcp:{port}"])

        app_apk = repo / "mobile/android/app/build/outputs/apk/debug/app-debug.apk"
        test_apk = repo / "mobile/android/app/build/outputs/apk/androidTest/debug/app-debug-androidTest.apk"
        run_cmd([adb, "uninstall", ANDROID_APP_ID], check=False)
        run_cmd([adb, "install", "-r", str(app_apk)])
        run_cmd([adb, "install", "-r", str(test_apk)])

        pair_uri = issue_pair_uri(port, token)
        instr_cmd = (
            f"am instrument -w -r "
            f"-e class {shlex.quote(ANDROID_TEST_CLASS)} "
            f"-e afdesk_pair_uri {shlex.quote(pair_uri)} "
            f"{ANDROID_TEST_RUNNER}"
        )
        res = run_cmd([adb, "shell", instr_cmd], check=False)
        log("Android instrumentation output:")
        for line in res.stdout.splitlines():
            if "agentflow://pair" not in line and "code=" not in line:
                print(line, flush=True)

        logcat = run_cmd([adb, "logcat", "-d", "-s", "AndroidRuntime:E"], check=False).stdout
        fatal_count = logcat.count("FATAL EXCEPTION")
        log(f"Android logcat FATAL EXCEPTION count: {fatal_count}")

        passed = "OK (1 test)" in res.stdout and "FAILURES!!!" not in res.stdout and res.returncode == 0
        if not passed or fatal_count != 0:
            raise RuntimeError(f"Android E2E failed (rc={res.returncode}, fatal={fatal_count})")
        log("Android real-server UI E2E PASS")
    finally:
        if emu_proc is not None:
            run_cmd([adb, "emu", "kill"], check=False)
            try:
                emu_proc.wait(timeout=30)
            except subprocess.TimeoutExpired:
                emu_proc.terminate()
                emu_proc.wait(timeout=10)
            log("Android emulator stopped cleanly")
        if emu_log is not None:
            emu_log.close()


def resolve_ios_udid(device_name: str) -> tuple[str, bool]:
    raw = run_cmd(["xcrun", "simctl", "list", "devices", "available", "-j"]).stdout
    data = json.loads(raw)
    for devices in data.get("devices", {}).values():
        for dev in devices:
            if dev.get("name") == device_name and dev.get("isAvailable", True):
                return dev["udid"], dev.get("state") == "Booted"
    raise RuntimeError(f"Available iOS simulator '{device_name}' not found")


def run_ios_e2e(repo: Path, port: int, token: str, device_name: str):
    udid, already_booted = resolve_ios_udid(device_name)
    proj = repo / "mobile/ios/AgentFlow.xcodeproj"
    log(f"iOS: build-for-testing on '{device_name}' ({udid})")
    build_cmd = [
        "xcodebuild",
        "build-for-testing",
        "-project",
        str(proj),
        "-scheme",
        "AgentFlow",
        "-destination",
        f"platform=iOS Simulator,id={udid}",
        "CODE_SIGN_ALLOWED=NO",
    ]
    run_cmd(build_cmd)

    settings = run_cmd(
        [
            "xcodebuild",
            "-project",
            str(proj),
            "-scheme",
            "AgentFlow",
            "-destination",
            f"platform=iOS Simulator,id={udid}",
            "CODE_SIGN_ALLOWED=NO",
            "-showBuildSettings",
        ]
    ).stdout
    target_dir = None
    full_prod = None
    for line in settings.splitlines():
        stripped = line.strip()
        if stripped.startswith("TARGET_BUILD_DIR = "):
            target_dir = stripped.split(" = ", 1)[1].strip()
        elif stripped.startswith("FULL_PRODUCT_NAME = "):
            full_prod = stripped.split(" = ", 1)[1].strip()
    app_path = Path(target_dir) / full_prod
    if not app_path.exists():
        raise RuntimeError(f"Built iOS app not found at {app_path}")

    try:
        if not already_booted:
            run_cmd(["xcrun", "simctl", "boot", udid], check=False)
            run_cmd(["xcrun", "simctl", "bootstatus", udid, "-b"])

        run_cmd(["xcrun", "simctl", "uninstall", udid, IOS_BUNDLE_ID], check=False)
        run_cmd(["xcrun", "simctl", "install", udid, str(app_path)])
        run_cmd(["xcrun", "simctl", "launch", udid, IOS_BUNDLE_ID])
        time.sleep(2.0)

        pair_uri = issue_pair_uri(port, token)
        run_cmd(["xcrun", "simctl", "openurl", udid, pair_uri])
        log("iOS deep link opened (token redacted)")
        time.sleep(2.0)

        res = run_cmd(
            [
                "xcodebuild",
                "test-without-building",
                "-project",
                str(proj),
                "-scheme",
                "AgentFlow",
                "-destination",
                f"platform=iOS Simulator,id={udid}",
                "CODE_SIGN_ALLOWED=NO",
                f"-only-testing:{IOS_TEST_FILTER}",
            ],
            check=False,
        )
        combined = (res.stdout or "") + "\n" + (res.stderr or "")
        for line in combined.splitlines():
            if any(
                key in line
                for key in (
                    "Test Case",
                    "Executed ",
                    "TEST SUCCEEDED",
                    "TEST EXECUTE SUCCEEDED",
                    "TEST FAILED",
                    "TEST EXECUTE FAILED",
                    "XCTAssert",
                )
            ):
                print(line, flush=True)
        succeeded = (
            res.returncode == 0
            and ("** TEST SUCCEEDED **" in combined or "** TEST EXECUTE SUCCEEDED **" in combined)
            and "with 0 failures" in combined
        )
        if not succeeded:
            raise RuntimeError(f"iOS XCUITest failed (rc={res.returncode})")
        log("iOS real-server UI E2E PASS")
    finally:
        if not already_booted:
            run_cmd(["xcrun", "simctl", "shutdown", udid], check=False)
            log("iOS simulator shut down cleanly")


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--platform", choices=["android", "ios", "all"], default="all")
    parser.add_argument("--port", type=int, default=0)
    parser.add_argument("--avd", default="Medium_Phone")
    parser.add_argument("--ios-device", default="iPhone 18 Pro")
    parser.add_argument("--server-bin", default=None)
    args = parser.parse_args()

    repo = Path(__file__).resolve().parents[2]
    server_bin = resolve_server_bin(repo, args.server_bin)
    port = args.port or pick_free_port()

    proc = None
    temp_root = None
    lf = None
    try:
        proc, temp_root, token, lf = start_real_server(repo, server_bin, port)
        seed_mcp_read_only_fixture(port, token)
        if args.platform in ("android", "all"):
            run_android_e2e(repo, port, token, args.avd, temp_root)
        if args.platform in ("ios", "all"):
            run_ios_e2e(repo, port, token, args.ios_device)
        return 0
    finally:
        stop_process(proc)
        if lf is not None:
            lf.close()
        if temp_root is not None and temp_root.exists():
            shutil.rmtree(temp_root, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
