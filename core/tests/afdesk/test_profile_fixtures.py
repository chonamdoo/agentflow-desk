from __future__ import annotations

import hashlib
import json
import re
import shutil
import subprocess
import xml.etree.ElementTree as ET
from pathlib import Path

REPO_ROOT = Path(__file__).resolve().parent.parent.parent


def _setup_installed_af(af_bin: Path, tmp_path: Path) -> tuple[Path, Path]:
    repo = tmp_path / "af_kit_repo"
    repo.mkdir(parents=True, exist_ok=True)
    subprocess.run(["git", "init", "-q", str(repo)], check=True)

    kit_dir = repo / ".git" / "agent-flow" / "kit"
    bin_dir = kit_dir / "bin"
    bin_dir.mkdir(parents=True, exist_ok=True)

    target_af = bin_dir / "af"
    shutil.copy2(af_bin, target_af)
    target_af.chmod(0o755)

    digest = hashlib.sha256(target_af.read_bytes()).hexdigest()
    kit_json = {
        "schema": 2,
        "generation": 1,
        "kit": {
            "version": "2.0.0-alpha.0",
            "target": "aarch64-apple-darwin",
            "artifact_digest": digest,
            "capabilities": ["afdesk/1", "afdesk/2", "afdesk/3", "afdesk/4"],
        },
        "root": {
            "leader": str(repo.resolve()),
            "common_dir": str((repo / ".git").resolve()),
        },
        "binary": {
            "path": str(target_af.resolve()),
            "sha256": digest,
        },
        "hooks": {},
        "managed_hooks": {},
        "host_registrations": {},
    }
    (kit_dir / "kit.json").write_text(json.dumps(kit_json), encoding="utf-8")
    return repo, target_af


def _run(target: Path, *command: str, expected: int = 0) -> str:
    res = subprocess.run(
        command, cwd=target, stdout=subprocess.PIPE, stderr=subprocess.STDOUT,
        text=True, timeout=900, check=False,
    )
    assert res.returncode == expected, f"{command} exited {res.returncode}\n{res.stdout}"
    return res.stdout


def _make_fixture(tmp_path: Path, name: str, unit_file: str, e2e_file: str) -> Path:
    source = REPO_ROOT / "tests" / "fixtures" / "profiles" / name
    make_sh = str(source / "make.sh")
    target = tmp_path / name
    target.mkdir()
    stray = target / "\n"
    stray.write_text("keep", encoding="utf-8")
    _run(tmp_path, make_sh, str(target), expected=1)
    assert list(target.iterdir()) == [stray]
    assert stray.read_text(encoding="utf-8") == "keep"
    stray.unlink()

    sibling = tmp_path / f"{name}_nl"
    trailing_nl_target = tmp_path / f"{name}_nl\n"
    sibling.mkdir()
    trailing_nl_target.mkdir()
    nl_stray = trailing_nl_target / "stray"
    nl_stray.write_text("keep", encoding="utf-8")
    _run(tmp_path, make_sh, str(trailing_nl_target), expected=1)
    assert list(trailing_nl_target.iterdir()) == [nl_stray]
    assert nl_stray.read_text(encoding="utf-8") == "keep"
    assert list(sibling.iterdir()) == []
    shutil.rmtree(trailing_nl_target)
    sibling.rmdir()

    _run(tmp_path, make_sh, str(target))
    assert _run(target, "git", "rev-list", "--all", "--count").strip() == "3"
    commits = _run(target, "git", "log", "--reverse", "--format=%H %s").splitlines()
    assert [row.split()[1] for row in commits] == ["good", "broken", "e2e-only"]
    tags = _run(target, "git", "tag", "--list", "--format=%(objectname) %(refname:short)")
    assert set(tags.splitlines()) == set(commits)
    assert _run(target, "git", "status", "--porcelain", "--ignored") == ""
    assert _run(target, "git", "diff", "--name-only", "good", "broken").strip() == unit_file
    assert _run(target, "git", "diff", "--name-only", "good", "e2e-only").strip() == e2e_file

    _run(tmp_path, make_sh, str(target), expected=1)
    assert _run(target, "git", "log", "--reverse", "--format=%H %s").splitlines() == commits
    assert _run(target, "git", "tag", "--list", "--format=%(objectname) %(refname:short)") == tags
    assert _run(target, "git", "status", "--porcelain", "--ignored") == ""
    return target


def _checkout(target: Path, tag: str) -> None:
    _run(target, "git", "checkout", "--quiet", "--detach", tag)


def _gradle_cases(
    target: Path,
    task: str,
    expected: int = 0,
    report_task: str | None = None,
    subproject: str | None = None,
) -> dict[str, ET.Element | None]:
    output = _run(target, "./gradlew", task, "--console=plain", expected=expected)
    base = target / subproject if subproject else target
    results = base / "build" / "test-results" / (report_task or task)
    cases = [
        case
        for report in results.glob("TEST-*.xml")
        for case in ET.parse(report).getroot().findall("testcase")
    ]
    assert cases, output
    assert all(case.find("skipped") is None for case in cases), output
    return {
        f"{case.attrib['classname']}.{case.attrib['name']}": case.find("failure")
        for case in cases
    }


def test_web_makes_three_commits(tmp_path: Path) -> None:
    target = _make_fixture(tmp_path, "web", "src/App.tsx", "src/App.tsx")
    _checkout(target, "good")
    _run(target, "npm", "ci", "--ignore-scripts")

    for tag in ("good", "broken", "e2e-only"):
        _checkout(target, tag)
        unit = _run(target, "npm", "test", expected=int(tag == "broken"))
        assert "src/App.test.tsx" in unit
        if tag == "broken":
            assert "Unable to find an element with the text: New Item" in unit

        e2e = _run(target, "npx", "playwright", "test", "--reporter=list", expected=int(tag != "good"))
        assert "adds item via user flow" in e2e
        if tag == "broken":
            assert "Playwright Item" in e2e and "toBeVisible" in e2e
        elif tag == "e2e-only":
            assert "Add Item" in e2e and "toBeVisible" in e2e
        else:
            assert "1 passed" in e2e


def test_backend_makes_three_commits(tmp_path: Path) -> None:
    source = "src/main/java/com/example/backend"
    target = _make_fixture(tmp_path, "backend", f"{source}/ItemService.java", f"{source}/ItemController.java")
    unit_test = "com.example.backend.ItemServiceTest.testGetAllItemsReturnsItems()"
    e2e_test = "com.example.backend.ItemE2ETest.testGetAndPostItems()"

    _checkout(target, "good")
    assert _gradle_cases(target, "test") == {unit_test: None}
    assert _gradle_cases(target, "e2eTest") == {e2e_test: None}

    _checkout(target, "broken")
    unit_failure = _gradle_cases(target, "test", expected=1)[unit_test]
    assert unit_failure is not None
    assert unit_failure.attrib["type"] == "org.opentest4j.AssertionFailedError"
    assert "expected: not <null>" in unit_failure.attrib["message"]

    _checkout(target, "e2e-only")
    assert _gradle_cases(target, "test") == {unit_test: None}
    e2e_failure = _gradle_cases(target, "e2eTest", expected=1)[e2e_test]
    assert e2e_failure is not None and "404 NOT_FOUND" in e2e_failure.attrib["message"]


def test_android_makes_three_commits(tmp_path: Path) -> None:
    source = "src/main/java/com/example/android"
    target = _make_fixture(tmp_path, "android", f"{source}/Counter.kt", f"{source}/MainActivity.kt")
    _checkout(target, "broken")
    unit_test = "com.example.android.ItemUnitTest.testCalculateCount"
    failure = _gradle_cases(target, "testDebugUnitTest", expected=1)[unit_test]
    assert failure is not None and "expected:<5> but was:<-1>" in failure.attrib["message"]


def test_rn_makes_three_commits(tmp_path: Path) -> None:
    target = _make_fixture(tmp_path, "rn", "src/Counter.ts", "src/App.tsx")
    _checkout(target, "good")
    _run(target, "npm", "ci", "--ignore-scripts")

    for tag in ("good", "broken", "e2e-only"):
        _checkout(target, tag)
        unit = _run(target, "npm", "test", "--", "--runInBand", expected=int(tag == "broken"))
        assert "Counter.test.ts" in unit and "AppScreen.test.tsx" not in unit
        if tag == "broken":
            assert "Received: -999" in unit

        screen = _run(target, "npm", "run", "test:screens", "--", "--runInBand", expected=int(tag != "good"))
        assert "AppScreen.test.tsx" in screen
        if tag != "good":
            assert "pressing increment button updates count text" in screen
            count = -999 if tag == "broken" else 0
            assert re.search(rf"(?m)^ *\+ +{count},$", screen), screen


def test_fixture_profiles_pass_decl_check(af_bin: Path, tmp_path: Path) -> None:
    repo, af_exec = _setup_installed_af(af_bin, tmp_path)

    expected_commands = {
        "nextjs": ["npx", "playwright", "test"],
        "typescript": ["npx", "playwright", "test"],
        "spring": ["./gradlew", "e2eTest"],
        "android": ["./gradlew", "screenTest"],
        "react-native": ["npm", "run", "test:screens"],
    }

    for pid, expected_cmd in expected_commands.items():
        original_path = REPO_ROOT / "assets" / "profiles" / f"{pid}.yaml"
        content = original_path.read_text(encoding="utf-8")

        block = re.compile(r"(?m)^#  - id: e2e\n(?:^#    [^\n]+\n)+")
        uncommented, count = block.subn(
            lambda match: re.sub(r"(?m)^#", "", match.group()),
            content,
        )
        assert count == 1

        profile_copy = tmp_path / f"{pid}.yaml"
        profile_copy.write_text(uncommented, encoding="utf-8")

        res = subprocess.run(
            [str(af_exec), "decl", "check", "profile", str(profile_copy)],
            cwd=repo,
            capture_output=True,
            text=True,
        )
        assert res.returncode == 0, f"{pid} failed: {res.stderr}"

        parsed = json.loads(res.stdout)
        assert parsed["kind"] == "profile"
        assert parsed["value"]["id"] == pid

        e2e_gate = next(
            (g for g in parsed["value"]["gates"] if g.get("id") == "e2e"),
            None,
        )
        assert e2e_gate is not None
        assert e2e_gate["id"] == "e2e"
        assert e2e_gate["timeout_s"] == 900
        assert e2e_gate["mode"] == "observe"
        assert e2e_gate["command"] == expected_cmd


def test_android_required_gate_excludes_screen_tests(tmp_path: Path) -> None:
    source = "src/main/java/com/example/android"
    target = _make_fixture(tmp_path, "android", f"{source}/Counter.kt", f"{source}/MainActivity.kt")
    unit_test = "com.example.android.ItemUnitTest.testCalculateCount"
    screen_test = "com.example.android.MainActivityTest.testButtonClickUpdatesText"

    _checkout(target, "good")
    assert _gradle_cases(target, "test", report_task="testDebugUnitTest") == {unit_test: None}
    assert _gradle_cases(target, "screenTest", report_task="testDebugUnitTest", subproject="screen") == {screen_test: None}

    _checkout(target, "e2e-only")
    for task in ("test", "testDebugUnitTest"):
        dry_run = _run(target, "./gradlew", task, "--dry-run", "--console=plain")
        assert ":testDebugUnitTest " in dry_run
        assert "screentest" not in dry_run.lower()
        assert ":screen:" not in dry_run

    assert _gradle_cases(target, "test", report_task="testDebugUnitTest") == {unit_test: None}
    assert _gradle_cases(target, "testDebugUnitTest") == {unit_test: None}
    reports_dir = target / "build" / "reports" / "tests"
    assert (reports_dir / "testDebugUnitTest" / "index.html").is_file()
    for report in reports_dir.glob("*UnitTest/index.html"):
        content = report.read_text(encoding="utf-8")
        assert "MainActivityTest" not in content and "ScreenTest" not in content

    failure = _gradle_cases(target, "screenTest", expected=1, report_task="testDebugUnitTest", subproject="screen")[screen_test]
    assert failure is not None
    assert failure.attrib["type"] == "org.junit.ComparisonFailure"
    assert "expected:<Count: [1]> but was:<Count: [0]>" in failure.attrib["message"]
