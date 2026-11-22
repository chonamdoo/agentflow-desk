from __future__ import annotations

import hashlib
import json
import re
import shutil
import subprocess
from pathlib import Path

import pytest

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


def test_web_makes_three_commits(tmp_path: Path) -> None:
    make_sh = REPO_ROOT / "tests" / "fixtures" / "profiles" / "web" / "make.sh"
    target = tmp_path / "web_repo"
    res = subprocess.run([str(make_sh), str(target)], capture_output=True, text=True)
    assert res.returncode == 0, res.stderr

    assert (target / ".git").is_dir()
    log_res = subprocess.run(
        ["git", "log", "--format=%s"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    commits = log_res.stdout.strip().splitlines()
    assert commits == ["e2e-only", "broken", "good"]

    tag_res = subprocess.run(
        ["git", "tag", "-l"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    tags = set(tag_res.stdout.strip().splitlines())
    assert {"good", "broken", "e2e-only"}.issubset(tags)

    subprocess.run(["git", "checkout", "-q", "good"], cwd=target, check=True)
    assert (target / "package.json").is_file()
    assert (target / "playwright.config.ts").is_file()
    assert (target / "src" / "App.tsx").is_file()
    assert (target / "src" / "App.test.tsx").is_file()
    assert (target / "e2e" / "app.spec.ts").is_file()

    subprocess.run(["git", "checkout", "-q", "broken"], cwd=target, check=True)
    broken_content = (target / "src" / "App.tsx").read_text(encoding="utf-8")
    assert "setItems([])" in broken_content

    subprocess.run(["git", "checkout", "-q", "e2e-only"], cwd=target, check=True)
    e2e_only_content = (target / "src" / "App.tsx").read_text(encoding="utf-8")
    assert 'display: "none"' in e2e_only_content


def test_backend_makes_three_commits(tmp_path: Path) -> None:
    make_sh = REPO_ROOT / "tests" / "fixtures" / "profiles" / "backend" / "make.sh"
    target = tmp_path / "backend_repo"
    res = subprocess.run([str(make_sh), str(target)], capture_output=True, text=True)
    assert res.returncode == 0, res.stderr

    assert (target / ".git").is_dir()
    log_res = subprocess.run(
        ["git", "log", "--format=%s"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    commits = log_res.stdout.strip().splitlines()
    assert commits == ["e2e-only", "broken", "good"]

    tag_res = subprocess.run(
        ["git", "tag", "-l"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    tags = set(tag_res.stdout.strip().splitlines())
    assert {"good", "broken", "e2e-only"}.issubset(tags)

    subprocess.run(["git", "checkout", "-q", "good"], cwd=target, check=True)
    assert (target / "build.gradle").is_file()
    assert (target / "settings.gradle").is_file()
    assert (target / "gradlew").is_file()
    assert (target / "src" / "main" / "java" / "com" / "example" / "backend" / "ItemService.java").is_file()
    assert (target / "src" / "test" / "java" / "com" / "example" / "backend" / "ItemServiceTest.java").is_file()
    assert (target / "src" / "e2eTest" / "java" / "com" / "example" / "backend" / "ItemE2ETest.java").is_file()

    subprocess.run(["git", "checkout", "-q", "broken"], cwd=target, check=True)
    broken_content = (target / "src" / "main" / "java" / "com" / "example" / "backend" / "ItemService.java").read_text(encoding="utf-8")
    assert "return null;" in broken_content

    subprocess.run(["git", "checkout", "-q", "e2e-only"], cwd=target, check=True)
    e2e_only_content = (target / "src" / "main" / "java" / "com" / "example" / "backend" / "ItemController.java").read_text(encoding="utf-8")
    assert "/other-items" in e2e_only_content


def test_android_makes_three_commits(tmp_path: Path) -> None:
    make_sh = REPO_ROOT / "tests" / "fixtures" / "profiles" / "android" / "make.sh"
    target = tmp_path / "android_repo"
    res = subprocess.run([str(make_sh), str(target)], capture_output=True, text=True)
    assert res.returncode == 0, res.stderr

    assert (target / ".git").is_dir()
    log_res = subprocess.run(
        ["git", "log", "--format=%s"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    commits = log_res.stdout.strip().splitlines()
    assert commits == ["e2e-only", "broken", "good"]

    tag_res = subprocess.run(
        ["git", "tag", "-l"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    tags = set(tag_res.stdout.strip().splitlines())
    assert {"good", "broken", "e2e-only"}.issubset(tags)

    subprocess.run(["git", "checkout", "-q", "good"], cwd=target, check=True)
    assert (target / "build.gradle").is_file()
    assert (target / "settings.gradle").is_file()
    assert (target / "gradlew").is_file()
    assert (target / "src" / "main" / "AndroidManifest.xml").is_file()
    assert (target / "src" / "main" / "java" / "com" / "example" / "android" / "MainActivity.kt").is_file()
    assert (target / "src" / "test" / "java" / "com" / "example" / "android" / "ItemUnitTest.kt").is_file()
    assert (target / "src" / "screenTest" / "java" / "com" / "example" / "android" / "MainActivityTest.kt").is_file()

    subprocess.run(["git", "checkout", "-q", "broken"], cwd=target, check=True)
    broken_content = (target / "src" / "main" / "java" / "com" / "example" / "android" / "MainActivity.kt").read_text(encoding="utf-8")
    assert "return -1" in broken_content

    subprocess.run(["git", "checkout", "-q", "e2e-only"], cwd=target, check=True)
    e2e_only_content = (target / "src" / "main" / "java" / "com" / "example" / "android" / "MainActivity.kt").read_text(encoding="utf-8")
    assert "button.setOnClickListener" not in e2e_only_content


def test_rn_makes_three_commits(tmp_path: Path) -> None:
    make_sh = REPO_ROOT / "tests" / "fixtures" / "profiles" / "rn" / "make.sh"
    target = tmp_path / "rn_repo"
    res = subprocess.run([str(make_sh), str(target)], capture_output=True, text=True)
    assert res.returncode == 0, res.stderr

    assert (target / ".git").is_dir()
    log_res = subprocess.run(
        ["git", "log", "--format=%s"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    commits = log_res.stdout.strip().splitlines()
    assert commits == ["e2e-only", "broken", "good"]

    tag_res = subprocess.run(
        ["git", "tag", "-l"],
        cwd=target,
        capture_output=True,
        text=True,
        check=True,
    )
    tags = set(tag_res.stdout.strip().splitlines())
    assert {"good", "broken", "e2e-only"}.issubset(tags)

    subprocess.run(["git", "checkout", "-q", "good"], cwd=target, check=True)
    assert (target / "package.json").is_file()
    assert (target / "jest.config.js").is_file()
    assert (target / "src" / "Counter.ts").is_file()
    assert (target / "src" / "App.tsx").is_file()
    assert (target / "src" / "__tests__" / "Counter.test.ts").is_file()
    assert (target / "src" / "screens" / "__tests__" / "AppScreen.test.tsx").is_file()

    subprocess.run(["git", "checkout", "-q", "broken"], cwd=target, check=True)
    broken_content = (target / "src" / "Counter.ts").read_text(encoding="utf-8")
    assert "return count" in broken_content

    subprocess.run(["git", "checkout", "-q", "e2e-only"], cwd=target, check=True)
    e2e_only_content = (target / "src" / "App.tsx").read_text(encoding="utf-8")
    assert "onPress={handlePress}" not in e2e_only_content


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

        assert "#  - id: e2e" in content

        uncommented = re.sub(r"(?m)^#  (- id: e2e)", r"  \1", content)
        uncommented = re.sub(r"(?m)^#  (  command:.*)", r"  \1", uncommented)
        uncommented = re.sub(r"(?m)^#  (  timeout_s:.*)", r"  \1", uncommented)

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
        assert e2e_gate["command"] == expected_cmd


def test_android_required_gate_excludes_screen_tests(tmp_path: Path) -> None:
    make_sh = REPO_ROOT / "tests" / "fixtures" / "profiles" / "android" / "make.sh"
    target = tmp_path / "android_repo"
    res = subprocess.run([str(make_sh), str(target)], capture_output=True, text=True)
    assert res.returncode == 0, res.stderr

    dry_run = subprocess.run(
        ["./gradlew", "test", "--dry-run"],
        cwd=target,
        capture_output=True,
        text=True,
    )
    assert dry_run.returncode == 0, dry_run.stderr
    assert "ScreenTest" not in dry_run.stdout
    assert "screenTest" not in dry_run.stdout

    test_run = subprocess.run(
        ["./gradlew", "test"],
        cwd=target,
        capture_output=True,
        text=True,
    )
    assert test_run.returncode == 0, test_run.stderr
    report_file = target / "build" / "reports" / "tests" / "test" / "index.html"
    assert report_file.is_file()
    report_content = report_file.read_text(encoding="utf-8")
    assert "ScreenTest" not in report_content
    assert "screenTest" not in report_content

    subprocess.run(["git", "checkout", "-q", "e2e-only"], cwd=target, check=True)

    e2e_test_run = subprocess.run(
        ["./gradlew", "test"],
        cwd=target,
        capture_output=True,
        text=True,
    )
    assert e2e_test_run.returncode == 0, e2e_test_run.stderr

    e2e_screen_run = subprocess.run(
        ["./gradlew", "screenTest"],
        cwd=target,
        capture_output=True,
        text=True,
    )
    assert e2e_screen_run.returncode != 0
