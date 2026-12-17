import argparse
import base64
import json
import statistics
import time
from pathlib import Path

from background_button import BUNDLE, run


def replay(folder, click, observe, takeover, window, log):
    trials = []

    def read_state(frame=None):
        result = observe(frame is not None)
        assert result["bundleId"] == BUNDLE and result["windowId"] == window
        if frame:
            assert result.get("screenshotPngBase64"), "Missing test-window screenshot"
            data = base64.b64decode(result["screenshotPngBase64"], validate=True)
            assert data.startswith(b"\x89PNG\r\n\x1a\n")
            (folder / (frame + ".png")).write_bytes(data)
        return [node["title"] for node in result["nodes"]
                if node["role"] == "AXButton" and node.get("title") in ("새로고침", "완료")]

    def step(label, target, mcp, frame=None):
        start = time.monotonic()
        reply = click(label, target, mcp)
        ms = round((time.monotonic() - start) * 1000, 2)
        result = reply.get("result") or {}
        after = read_state(frame) if reply["status"] != "denied" else None
        events = log.read_text().splitlines()
        assert "fixtureActive" not in events, "Fixture became active"
        trials.append(dict(channel="MCP" if mcp else "HTTP", title=label, sameWindow=target == window,
                           status=reply["status"], reason=reply.get("reason", "").split(":")[0],
                           method=result.get("method"), performed=result.get("performed"),
                           verified=result.get("verified"), after=after, elapsedMs=ms,
                           count=sum(x.startswith("pressed ") for x in events)))

    assert read_state("before") == ["새로고침"]
    for i in range(36):
        mcp = bool(i % 2)
        if i == 18:
            assert takeover("user_takeover") == "user_takeover"
            for route in [False, True]:
                step("새로고침", window, route)
            assert takeover("release_to_bot") == "idle"
        step("새로고침", window, mcp, "after" if i == 0 else None)
        step("새로고침", window, mcp)
        step("완료", window, mcp)
    for route in [False, True]:
        for label in ["중복", "비활성", "없음"]:
            step(label, window, route)
        step("새로고침", window + 1000000, route)
        step("유지", window, route)
    time.sleep(0.25)
    assert read_state("restored") == ["새로고침"]
    return {"steps": trials, "events": log.read_text().splitlines()}


def verify(data):
    events = data["events"]
    assert "fixtureActive" not in events
    presses = [x for x in events if x.startswith("pressed ")]
    states = [x for x in events if x.startswith("state ")]
    expected = []
    for i in range(36):
        if i == 18:
            expected.extend((ch, "새로고침", "blocked") for ch in ["HTTP", "MCP"])
        ch = ("HTTP", "MCP")[i % 2]
        expected.extend([(ch, "새로고침", "완료"), (ch, "새로고침", "stale"), (ch, "완료", "새로고침")])
    for ch in ["HTTP", "MCP"]:
        expected.extend((ch, name, "deny") for name in ["중복", "비활성", "없음"])
        expected.extend([(ch, "새로고침", "wrong"), (ch, "유지", "unchanged")])
    assert len(data["steps"]) == len(expected) == 120
    count = 0
    latencies = []
    for index, (step, (ch, title, goal)) in enumerate(zip(data["steps"], expected)):
        assert (step["channel"], step["title"], step["sameWindow"]) == (ch, title, goal != "wrong"), index
        if goal in ("deny", "stale", "wrong", "blocked"):
            assert step["status"] == "denied", index
            if goal == "blocked":
                assert step["reason"] == "user_takeover_active", index
            elif goal == "stale" or title == "없음":
                assert step["reason"] == "not_found", index
            else:
                assert step["reason"] == "out_of_scope", index
        else:
            assert step["method"] == "ax_background" and step["performed"] is True, index
            changed = goal != "unchanged"
            assert step["verified"] is changed, index
            if not changed:
                assert step["reason"] == "background_press_unverified", index
            assert step["status"] == ("executed" if changed else "unverified"), index
            assert step["after"] == [goal if changed else "새로고침"], index
            count += 1
            assert presses[count - 1] == f"pressed {count} {title} background", index
            assert states[count - 1] == f"state {count} {goal if changed else title}", index
            if changed:
                latencies.append(step["elapsedMs"])
        assert step["count"] == count, index
    assert len(presses) == len(states) == count == 74 and len(latencies) == 72
    return dict(cycles=36, verified=len(latencies), unverified=2, denied=46, presses=count,
                medianMs=round(statistics.median(latencies), 2), p95Ms=sorted(latencies)[68],
                pointerChangeSamples=events.count("pointerChanged"),
                foregroundChangeSamples=events.count("foregroundChanged"))


if __name__ == "__main__":
    if not __debug__:
        raise RuntimeError("Assertions must be enabled")
    parser = argparse.ArgumentParser()
    parser.add_argument("output", type=Path)
    parser.add_argument("--verify-only", action="store_true")
    args = parser.parse_args()
    output = args.output
    evidence = output / "trial.json"
    if not args.verify_only:
        output.mkdir(parents=True, exist_ok=False)
        trial = run(lambda *args: replay(output, *args))
        evidence.write_text(json.dumps(trial, ensure_ascii=False, indent=2))
    report = verify(json.loads(evidence.read_text()))
    frames = [(output / (name + ".png")).read_bytes() for name in ("before", "after", "restored")]
    assert all(frame.startswith(b"\x89PNG\r\n\x1a\n") for frame in frames)
    assert frames[0] != frames[1] and frames[0] == frames[2], "Check the three screenshots"
    print(json.dumps(report, indent=2))
    if report["pointerChangeSamples"] or report["foregroundChangeSamples"]:
        raise SystemExit("Input preservation inconclusive: desktop changed during observation")
