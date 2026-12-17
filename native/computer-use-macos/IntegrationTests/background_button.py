import json
import os
import plistlib
import secrets
import socket
import statistics
import subprocess
import tempfile
import time
import urllib.error
import urllib.request
from contextlib import contextmanager
from pathlib import Path

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[2]
BUNDLE = "com.agentflow.fixture1770"


@contextmanager
def running(args, home, output, env=None):
    with output.open("w") as log:
        process = subprocess.Popen(args, cwd=home, env=env, stdout=log, stderr=subprocess.STDOUT)
        try:
            yield process
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=10)


@contextmanager
def background_fixture(bundle, output):
    output.touch()
    launch = subprocess.Popen(["/usr/bin/open", "-g", "-n", "-W", "--stdout", output, bundle])
    try:
        yield
    finally:
        (bundle.parent / "stop-fixture").touch()
        if launch.wait(timeout=10) != 0:
            raise RuntimeError("Could not launch the background test window")


def build_fixture(home):
    contents = home / "Probe.app/Contents"
    program = contents / "MacOS/Probe"
    program.parent.mkdir(parents=True)
    (contents / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleExecutable": program.name, "CFBundleIdentifier": BUNDLE,
        "CFBundlePackageType": "APPL", "LSUIElement": True,
    }))
    subprocess.run(["swiftc", HERE / "ButtonFixture.swift", "-o", program], check=True)
    return contents.parent


def journey(home, fixture, port, replay=None):
    token = secrets.token_urlsafe(32)
    helper = HERE.parent / ".build/debug/AgentFlowComputerUse"
    server = ROOT / "server-rs/target/debug/af-desk-server"
    migrations = ROOT / "server-rs/crates/af-desk-db/migrations"
    env = dict(os.environ, AFDESK_HOME=str(home), AFDESK_TOKEN=token, AF_COMPUTER_USE_HELPER_BIN=str(helper))
    args = [server, "--host", "127.0.0.1", "--port", str(port), "--home", home,
            "--data-dir", home, "--migrations-dir", migrations]

    def api(path, body=None, expected=None):
        req = urllib.request.Request(
            f"http://127.0.0.1:{port}{path}",
            data=None if body is None else json.dumps(body).encode(),
            headers={"Authorization": "Bearer " + token, "Content-Type": "application/json"},
        )
        try:
            with urllib.request.urlopen(req, timeout=15) as response:
                result = json.load(response)
        except urllib.error.HTTPError as error:
            if error.code != expected:
                raise
            return json.load(error)
        if expected is not None:
            raise AssertionError(f"Expected HTTP {expected}")
        return result

    with running(args, home, home / "server.log", env) as process:
        for _ in range(100):
            if process.poll() is not None:
                raise RuntimeError("Server exited during start")
            try:
                if api("/api/health").get("ok"):
                    break
            except urllib.error.URLError:
                pass
            time.sleep(0.1)
        else:
            raise TimeoutError("Server did not start")
        api("/api/setup/complete", {})
        status = api("/api/computer/status")
        if not status["helperAvailable"] or not status["accessibilityGranted"] or status["sessionLocked"]:
            raise RuntimeError("Requires a built helper, an unlocked Mac and Accessibility permission")
        bot = api("/api/bots", dict(slug="af-button-test", displayName="Button Test",
                                    kind="specialist", role="ops", autonomyLevel=3))
        bid = bot.get("bot", bot)["botId"]
        base = "/api/bots/" + bid
        api(base + "/capabilities", dict(capability="computer.app", scope={"bundleIds": [BUNDLE]}))
        url = base + "/computer/action"
        for invalid in [{"backgroundButton": "새로고침"}, {"windowId": 0, "backgroundButton": "A"},
                        {"windowId": 2.5, "backgroundButton": "A"}, {"windowId": 1, "backgroundButton": "A" * 257},
                        {"windowId": 1, "backgroundButton": "A\u200bB"}]:
            bad = api(url, {"method": "click", "params": {"bundleId": BUNDLE, **invalid}}, 400)
            assert bad["error"]["code"] == "invalid_computer_params"
        log = home / "fixture.log"
        with background_fixture(fixture, log):
            for _ in range(100):
                line = next((s for s in log.read_text().splitlines() if s.startswith("window ")), None)
                if line:
                    break
                time.sleep(0.05)
            else:
                raise TimeoutError("Test window did not open")
            wid = int(line.split()[1])
            for _ in range(20):
                observed = api(url, {"method": "get_app_state", "params": {"bundleId": BUNDLE, "windowId": wid}})
                if observed["status"] == "executed":
                    break
                if not observed.get("reason", "").startswith("out_of_scope:AX window"):
                    raise AssertionError(observed.get("reason"))
                time.sleep(0.1)
            else:
                raise TimeoutError("Test window did not appear in Accessibility")
            buttons = [b["title"] for b in observed["result"]["nodes"] if b["role"] == "AXButton"]
            assert buttons.count("새로고침") == 1 and buttons.count("중복") == 2

            def click(title, window, mcp):
                params = dict(bundleId=BUNDLE, windowId=window, backgroundButton=title)
                if not mcp:
                    return api(url, {"method": "click", "params": params})
                reply = api("/mcp", {
                    "jsonrpc": "2.0", "id": 1, "method": "tools/call",
                    "params": {"name": "computer_click", "arguments": dict(params, botId=bid)},
                })["result"]
                output = reply["structuredContent"]
                assert reply["isError"] == (output["status"] != "executed")
                return output

            if replay is not None:
                def observe(capture):
                    response = api(url, {"method": "get_app_state", "params": {
                        "bundleId": BUNDLE, "windowId": wid, "includeScreenshot": capture,
                    }})
                    assert response["status"] == "executed", response.get("reason")
                    return response["result"]

                def takeover(mode):
                    return api(base + "/computer/takeover", {"mode": mode})["takeoverState"]

                return replay(click, observe, takeover, wid, log)

            timings = []
            for mcp in [False, True]:
                for title, window in [("중복", wid), ("비활성", wid), ("없음", wid), ("새로고침", wid + 1000000)]:
                    assert click(title, window, mcp)["status"] == "denied"
                for i in range(10):
                    start = time.monotonic()
                    reply = click("새로고침" if i % 2 == 0 else "완료", wid, mcp)
                    elapsed = (time.monotonic() - start) * 1000
                    assert reply["status"] == "executed", reply
                    result = reply["result"]
                    assert result["method"] == "ax_background" and result["performed"] and result["verified"]
                    timings.append({name: result[name] for name in ("lookupMs", "pressMs", "verificationMs")} | {"totalMs": elapsed})
                unchanged = click("유지", wid, mcp)
                assert unchanged["status"] == "unverified" and unchanged["result"]["performed"]
            lines = log.read_text().splitlines()
            presses = [s.split()[2:] for s in lines if s.startswith("pressed ")]
            expected = (["새로고침", "완료"] * 5 + ["유지"]) * 2
            assert presses == [[title, "background"] for title in expected], presses
            assert "fixtureActive" not in lines, "Fixture became active"
            assert "foregroundChanged" not in lines, "Active application changed during measurement"
            assert "pointerChanged" not in lines, "Pointer moved during measurement"
            print("HTTP + MCP: 20 verified, 2 unverified, 8 denied, 5 invalid. Exactly 22 presses.")
            print("Foreground stable. Pointer changes observed:", lines.count("pointerChanged"))
            print("Median ms:", {key: round(statistics.median(r[key] for r in timings), 2) for key in timings[0]})


def run(replay=None):
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    with tempfile.TemporaryDirectory(prefix="af-button-") as temp:
        home = Path(temp)
        fixture = build_fixture(home)
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
            port = listener.getsockname()[1]
        return journey(home, fixture, port, replay)


if __name__ == "__main__":
    run()
