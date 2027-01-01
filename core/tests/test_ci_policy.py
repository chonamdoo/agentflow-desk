from __future__ import annotations

import re
from itertools import chain
from pathlib import Path

import pytest
import yaml

FULL_SHA = re.compile(r"[0-9a-fA-F]{40}")
DOCKER_DIGEST = re.compile(r"docker://[^@\s]+@sha256:[0-9a-f]{64}")


def unpinned_refs(text: str) -> list[str]:
    """Every action or reusable-workflow reference not pinned to a 40-hex commit."""
    workflow = yaml.safe_load(text) or {}
    unpinned = []
    for job in (workflow.get("jobs") or {}).values():
        for entry in chain((job,), job.get("steps") or []):
            if "uses" not in entry:
                continue
            uses = entry["uses"]
            if not isinstance(uses, str):
                unpinned.append(repr(uses))
                continue
            if uses.startswith("./"):
                continue
            if uses.startswith("docker://"):
                if DOCKER_DIGEST.fullmatch(uses) is None:
                    unpinned.append(uses)
                continue
            _repository, _, ref = uses.partition("@")
            if FULL_SHA.fullmatch(ref) is None:
                unpinned.append(uses)
    return unpinned


def test_repository_actions_use_full_commit_shas(repo: Path):
    """원장 #332 — 유지(범위 확장: v2는 `actions/*`까지 모든 action·reusable workflow 참조를 40자리 commit SHA로 고정, packaging r1 §6.1).

    Each workflow under ``.github/workflows`` is checked; there must be at
    least the ``ci`` and ``release`` workflows.
    """
    workflows = sorted((repo.parent / WORKFLOW_DIR).glob("core-*.y*ml"))
    assert {path.name for path in workflows} >= {"core-ci.yml", "core-release.yml"}
    for path in workflows:
        assert unpinned_refs(path.read_text(encoding="utf-8")) == [], path.name


@pytest.mark.parametrize(
    "reference",
    (
        "actions/checkout@v4",
        "pnpm/action-setup@v4",
        "vendor/tool@main",
        "vendor/tool@" + "a" * 39,
        "vendor/tool@" + "a" * 41,
        "vendor/tool@" + "a" * 39 + "g",
        "vendor/tool",
        "actions-evil/tool/subdir@v1",
        "docker://alpine:3.8",
        "docker://alpine:latest",
        "docker://alpine",
        "docker://alpine@sha256:" + "a" * 63,
    ),
)
def test_policy_rejects_mutable_action_refs(reference):
    """원장 #332 — 유지(tag·branch·길이·hex가 틀린 SHA·ref 없는 참조·유사 owner, digest 없는 `docker://` 이미지는 통과하지 않는다)."""
    text = yaml.safe_dump({"jobs": {"check": {"steps": [{"uses": reference}]}}})
    assert unpinned_refs(text) == [reference]


@pytest.mark.parametrize(
    "reference",
    (
        "vendor/tool@" + "a" * 40,
        "vendor/tool/subdir@" + "A" * 40,
        "actions/checkout@" + "0" * 40,
        "./.github/actions/local",
        "docker://alpine@sha256:" + "a" * 64,
    ),
)
def test_policy_accepts_pinned_and_local_refs(reference):
    """원장 #332 — 유지(고정된 참조·로컬 action은 통과하고 `with`·`run` 안의 문자열은 참조로 보지 않는다)."""
    text = yaml.safe_dump(
        {
            "jobs": {
                "check": {
                    "steps": [
                        {"uses": reference, "with": {"uses": "vendor/tool@main"}},
                        {"run": "echo 'uses: vendor/tool@main'"},
                    ]
                }
            }
        }
    )
    assert unpinned_refs(text) == []


@pytest.mark.parametrize(("ref", "expected_unpinned"), (("main", True), ("b" * 40, False)))
def test_policy_checks_reusable_workflow_refs(ref, expected_unpinned):
    """원장 #332 — 유지(job-level reusable workflow 참조도 같은 규칙)."""
    reference = f"vendor/tool/.github/workflows/check.yml@{ref}"
    text = yaml.safe_dump({"jobs": {"check": {"uses": reference}}})
    assert unpinned_refs(text) == ([reference] if expected_unpinned else [])


WORKFLOW_DIR = Path(".github") / "workflows"
PUBLISHING = (
    re.compile(r"\bnpm\b[\s\"',\[\]]+(publish|login|adduser|dist-tag)\b"),
    re.compile(r"\bgh\s+release\b"),
    re.compile(r"\bgit\s+(push|tag)\b"),
    re.compile(r"NPM_TOKEN|NODE_AUTH_TOKEN|registry-url"),
    re.compile(r"action-gh-release|create-release|upload-release-asset"),
)


def _strings(value) -> list[str]:
    if isinstance(value, str):
        return [value]
    if isinstance(value, dict):
        return [s for k, v in value.items() for s in (*_strings(k), *_strings(v))]
    if isinstance(value, list):
        return [s for v in value for s in _strings(v)]
    return []


def _permissions(workflow: dict) -> list[object]:
    found = [workflow.get("permissions")]
    found += [job.get("permissions") for job in (workflow.get("jobs") or {}).values()]
    return [p for p in found if p is not None]


def test_workflows_never_publish(repo: Path):
    """원장 해당 없음 — §20.3 "외부에 공개되는 행동은 dry run까지"·§32.x `feat/1b-packaging`(§31 "게시는 사용자 확인 뒤"): 어떤 workflow·도구에도 npm publish·로그인·GitHub Release·태그 push·쓰기 권한이 없다."""
    workflows = sorted((repo.parent / WORKFLOW_DIR).glob("core-*.y*ml"))
    for path in workflows:
        workflow = yaml.safe_load(path.read_text("utf-8")) or {}
        text = "\n".join(_strings(workflow))
        for pattern in PUBLISHING:
            assert pattern.search(text) is None, (path.name, pattern.pattern)
        for permissions in _permissions(workflow):
            assert permissions != "write-all", path.name
            if isinstance(permissions, dict):
                assert "write" not in permissions.values(), (path.name, permissions)
        triggers = workflow.get(True, workflow.get("on"))
        if path.name == "core-release.yml":
            assert triggers == {"workflow_dispatch": None}
    for path in sorted((repo / "tools").iterdir()) + sorted((repo / "npm").rglob("*.js*")):
        if path.suffix not in {".sh", ".py", ".js", ".json"}:
            continue
        code = "\n".join(line for line in path.read_text("utf-8").splitlines()
                         if not line.lstrip().startswith(("#", "//")))
        for pattern in PUBLISHING:
            assert pattern.search(code) is None, (path.name, pattern.pattern)


def _runs(job: dict) -> str:
    return "\n".join(str(step.get("run", "")) for step in job.get("steps") or [])


def test_workflows_define_the_1b_builds_and_npm_smoke(repo: Path):
    """원장 해당 없음 — packaging r1 §6.5 1b 잡(§32.x `feat/1b-packaging`): `build-linux-arm64`(교차·rust-lld)·`build-darwin-arm64`(macOS runner, 미서명)·`install-smoke-npm`, release dry run은 세 타깃 전부를 pack."""
    ci = yaml.safe_load((repo.parent / WORKFLOW_DIR / "core-ci.yml").read_text("utf-8"))["jobs"]
    arm = ci["build-linux-arm64"]
    assert arm["runs-on"].startswith("ubuntu-")
    assert arm["env"]["CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER"] == "rust-lld"
    assert "rustup target add" in _runs(arm) and "aarch64-unknown-linux-musl" in arm["env"].values()
    assert "--locked" in _runs(arm) and "check-release-binary.sh" in _runs(arm)
    darwin = ci["build-darwin-arm64"]
    assert darwin["runs-on"].startswith("macos-")
    assert "aarch64-apple-darwin" in darwin["env"].values() and "--locked" in _runs(darwin)
    assert "codesign -s" not in _runs(darwin) and "notarytool" not in _runs(darwin)
    smoke = ci["install-smoke-npm"]
    assert smoke["needs"] == ["build-linux-x64"]
    assert "tools/npm-pack-dry-run.py" in _runs(smoke) and "tools/install-smoke-npm.sh" in _runs(smoke)

    release = yaml.safe_load((repo.parent / WORKFLOW_DIR / "core-release.yml").read_text("utf-8"))["jobs"]
    builds = {"build-linux-x64", "build-linux-arm64", "build-darwin-arm64"}
    assert builds <= set(release)
    assert {release[j]["env"]["TARGET"] for j in builds} == {
        "x86_64-unknown-linux-musl", "aarch64-unknown-linux-musl", "aarch64-apple-darwin"}
    package = release["package"]
    assert set(package["needs"]) == builds
    assert "tools/release-dry-run.sh --all-targets" in _runs(package)
    assert "tools/npm-pack-dry-run.py" in _runs(package) and "--allow-partial" not in _runs(package)
    assert "tools/install-smoke-npm.sh" in _runs(package)


def test_workflows_define_the_v1_roundtrip_smoke(repo: Path):
    """원장 해당 없음 — packaging r1 §6.5 `v1-roundtrip`(§32.x `feat/1b-uninstall-v1`): build 산출물로 `tools/v1-roundtrip.sh`를 돌리는 required 잡 — v1을 받거나 실행하는 단계가 없다."""
    ci = yaml.safe_load((repo.parent / WORKFLOW_DIR / "core-ci.yml").read_text("utf-8"))["jobs"]
    job = ci["v1-roundtrip"]
    assert job["needs"] == ["build-linux-x64"]
    assert "sh tools/v1-roundtrip.sh" in _runs(job)
    assert "references/" not in _runs(job) and "pip install" not in _runs(job)


def test_darwin_probe_callers_keep_seatbelt_assertion_and_use_installed_fixture(repo: Path):
    """§32.x darwin-port: both callers install before ordinary origin relay."""
    ci = yaml.safe_load((repo.parent / WORKFLOW_DIR / "core-ci.yml").read_text("utf-8"))["jobs"]
    darwin = _runs(ci["build-darwin-arm64"])
    local = (repo / "tools/local-ci.sh").read_text("utf-8")
    local_darwin = local.split("job_build_darwin_arm64() (", 1)[1].split("\n)", 1)[0]
    for caller in (darwin, local_darwin):
        assert "sh tools/sandbox-probe-fixture.sh" in caller
        assert '\'"backend": "seatbelt"\'' in caller
        assert '"$bin" sandbox probe' not in caller
        assert 'release/af" sandbox probe' not in caller


def test_probe_fixture_dispatches_real_binary_without_installing_the_caller(repo: Path, af_bin: Path, tmp_path: Path):
    """Actual Linux-compatible dispatch smoke; no backend availability claim."""
    import json
    import os
    import subprocess

    caller = tmp_path / "caller"
    caller.mkdir()
    home = tmp_path / "caller-home"
    home.mkdir()
    (home / "sentinel").write_bytes(b"preserve host home\n")
    temporary = tmp_path / "private-temp"
    temporary.mkdir()
    env = {**os.environ, "HOME": str(home), "TMPDIR": str(temporary)}
    # Ordinary origin relay really refuses an uninstalled caller. Installing
    # the disposable fixture must fix this without relaxing that boundary.
    refused = subprocess.run([str(af_bin), "sandbox", "probe"], cwd=caller,
                             env=env, capture_output=True, timeout=30)
    assert refused.returncode == 2
    result = subprocess.run(["sh", str(repo / "tools/sandbox-probe-fixture.sh"), str(af_bin)],
                            cwd=caller, env=env, capture_output=True, text=True, timeout=60)
    assert result.returncode == 0, result.stderr
    probe = json.loads(result.stdout)
    assert set(probe) == {"abi", "backend", "launchable_profiles", "required_abi", "scope"}
    assert probe["required_abi"] == 3
    assert probe["backend"] in (None, "landlock", "seatbelt")
    assert list(caller.iterdir()) == []
    assert {p.name for p in home.iterdir()} == {"sentinel"}
    assert (home / "sentinel").read_bytes() == b"preserve host home\n"
    assert list(temporary.iterdir()) == [], "the installed disposable fixture was removed"


def _sh_env(*, path: str = "/usr/bin:/bin") -> dict[str, str]:
    import os

    env = {key: os.environ[key] for key in ("HOME", "LANG", "LC_ALL", "TMPDIR") if key in os.environ}
    return {**env, "PATH": path}


@pytest.mark.parametrize(
    ("rc", "status"),
    ((0, "pass"), (1, "fail"), (77, "not run"), (78, "partial")),
)
def test_local_ci_run_job_records_each_exit_code_as_its_own_status(repo: Path, tmp_path: Path, rc: int, status: str):
    """원장 해당 없음 — 설계 §local-ci: 돌지 못한 단계가 있으면 job은 "partial"이고 pass가 아니다(exit 78 → partial, 77 → not run, 0만 pass, 그 밖은 fail).

    ``tools/local-ci-lib.sh`` is sourced in ``sh`` with a fake job function.
    For 77 and 78 the job calls the library's own ``skip`` / ``partial``
    helpers (not a literal ``exit``), so a helper that stopped exiting with the
    right code — or stopped exiting at all — changes the recorded row. The
    command after the helper must never run, and the reason line must land in
    the record detail.
    """
    import subprocess

    out = tmp_path / "out"
    out.mkdir()
    (out / "results.tsv").write_text("", encoding="utf-8")
    after = out / "after"
    step = {77: 'skip "reason-line"', 78: 'partial "reason-line"'}.get(rc, f'echo "reason-line"; exit {rc}')
    script = (
        'set -u\n'
        f'out={out}\n'
        f'. {repo / "tools/local-ci-lib.sh"}\n'
        f'job_fake() (echo "step one ran"; {step}; echo SHOULD-NOT-RUN >> "{after}")\n'
        'run_job fake job_fake\n'
    )
    result = subprocess.run(["sh", "-c", script], env=_sh_env(), capture_output=True, text=True, timeout=30)
    assert result.returncode == 0, result.stderr
    rows = [line.split("\t") for line in (out / "results.tsv").read_text("utf-8").splitlines()]
    assert len(rows) == 1 and rows[0][:2] == ["fake", status], rows
    assert not after.exists(), "the command after skip/partial/exit must not run"
    if rc == 78:
        assert rows[0][2].endswith("passed, but not run: reason-line"), rows
    if rc == 77:
        assert rows[0][2] == "reason-line", rows
    assert (status == "pass") == (rc == 0)


def test_local_ci_missing_cargo_deny_is_not_run_and_never_a_pass(repo: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §local-ci: cargo-deny가 없으면 job은 "not run"이고 pass에 섞이지 않으며 종료 코드는 0이다.

    The real ``tools/local-ci.sh`` (with its lib) is copied into a scratch git
    repository and run for the ``cargo-deny`` job only, with ``CARGO_DENY``
    empty and a ``PATH`` that lacks ``cargo-deny``.
    """
    import shutil
    import subprocess

    project = tmp_path / "project"
    (project / "tools").mkdir(parents=True)
    for name in ("local-ci.sh", "local-ci-lib.sh"):
        shutil.copy(repo / "tools" / name, project / "tools" / name)
    subprocess.run(["git", "init", "-q", str(project)], check=True, timeout=30)
    bindir = tmp_path / "bin"
    bindir.mkdir()
    for tool in ("git", "uname", "dirname", "head", "tail", "mkdir", "mktemp", "rm", "date", "awk", "cat", "sh"):
        found = shutil.which(tool, path="/usr/bin:/bin")
        assert found, tool
        (bindir / tool).symlink_to(found)
    assert shutil.which("cargo-deny", path=str(bindir)) is None
    env = {**_sh_env(path=str(bindir)), "CARGO_DENY": "", "TMPDIR": str(tmp_path)}
    result = subprocess.run(
        ["sh", "tools/local-ci.sh", "cargo-deny"], cwd=project, env=env, capture_output=True, text=True, timeout=60
    )
    assert result.returncode == 0, result.stdout + result.stderr
    tsv = next((project / "target" / "local-ci").glob("*/results.tsv"))
    rows = [line.split("\t") for line in tsv.read_text("utf-8").splitlines()]
    assert [row[:2] for row in rows] == [["cargo-deny", "not run"]], rows
    assert "cargo-deny not installed" in rows[0][2]
    assert "| cargo-deny | not run |" in result.stdout
    assert not any(row[1] == "pass" for row in rows)


def test_local_ci_pinned_fixture_build_failure_stops_before_copy(repo: Path, tmp_path: Path):
    import shutil
    import subprocess
    import tarfile

    project = tmp_path / "project"
    (project / "tools").mkdir(parents=True)
    subprocess.run(["git", "init", "-q", str(project)], check=True, timeout=30)
    for name in ("local-ci.sh", "local-ci-lib.sh"):
        shutil.copy(repo / "tools" / name, project / "tools" / name)
    archive = tmp_path / "source.tar"
    with tarfile.open(archive, "w"):
        pass
    bindir = tmp_path / "bin"
    bindir.mkdir()
    target = "x86_64-unknown-linux-musl"
    release = project / "target" / target / "release"
    release.mkdir(parents=True)
    for path, body in (
        (release / "af", "exit 99\n"),
        (bindir / "uv", "exit 99\n"),
        (bindir / "git", (
            'if [ "$1" = --no-replace-objects ] && [ "$2" = archive ]; then\n'
            '    exec /bin/cp "$SOURCE_ARCHIVE" "${4#--output=}"\n'
            'fi\n'
            'exec /usr/bin/git "$@"\n'
        )),
        (bindir / "cargo", (
            'printf "%s %s\\n" "${AF_BUILD_COMMIT:-unexpected}" "${CARGO_TARGET_DIR:-unexpected}" >> "$BUILD_LOG"\n'
            'case "${AF_BUILD_COMMIT:-}" in\n'
            '  fd40a7f4b373e096ca5ae9afa9e8e2a95bca0cd9|1383c43534ff222bf50c273a1b904d6844ada828)\n'
            f'    mkdir -p "$CARGO_TARGET_DIR/{target}/debug" &&\n'
            f'    printf "fixture\\n" > "$CARGO_TARGET_DIR/{target}/debug/af" &&\n'
            f'    chmod +x "$CARGO_TARGET_DIR/{target}/debug/af" ;;\n'
            '  4543c89fe4902c541be3e45b2d6d5f356f7e63f6) exit 17 ;;\n'
            '  *) exit 99 ;;\n'
            'esac\n'
        )),
        (bindir / "cp", 'printf "%s\\n" "$2" >> "$COPY_LOG"\nexec /bin/cp "$@"\n'),
    ):
        path.write_text("#!/bin/sh\n" + body, encoding="utf-8")
        path.chmod(0o755)

    build_log = tmp_path / "builds"
    copy_log = tmp_path / "copies"
    env = {
        **_sh_env(path=f"{bindir}:/usr/bin:/bin"),
        "BUILD_LOG": str(build_log), "COPY_LOG": str(copy_log), "SOURCE_ARCHIVE": str(archive),
        "LOCAL_CI_PYTHONS": "3.11", "TMPDIR": str(tmp_path),
    }
    result = subprocess.run(
        ["sh", "tools/local-ci.sh", "pytest"], cwd=project, env=env, capture_output=True, text=True, timeout=60,
    )
    assert result.returncode == 1 and "| pytest | fail |" in result.stdout, result.stdout + result.stderr
    assert [Path(path).name for path in copy_log.read_text().splitlines()] == [
        "af-legacy-registry",
        "af-baseline-1383c435",
    ]
    builds = [line.split(" ", 1) for line in build_log.read_text().splitlines()]
    assert len(builds) == 3 and len({target_dir for _, target_dir in builds}) == 3
    log = next((project / "target" / "local-ci").glob("*/pytest.log"))
    assert f"compat writer {builds[2][0]}: cargo build failed" in log.read_text()


@pytest.mark.parametrize(("failure", "diagnostic"), (
    ("cargo", "cargo build failed"),
    ("copy", "executable copy failed"),
))
def test_local_ci_rejects_failed_legacy_registry_writer(repo: Path, tmp_path: Path, failure: str, diagnostic: str):
    import shlex
    import shutil
    import subprocess

    revision = "fd40a7f4b373e096ca5ae9afa9e8e2a95bca0cd9"
    project = tmp_path / "project"
    (project / "tools").mkdir(parents=True)
    for name in ("local-ci.sh", "local-ci-lib.sh"):
        shutil.copy(repo / "tools" / name, project / "tools" / name)
    target = "x86_64-unknown-linux-musl"
    default = project / "target" / target / "release/af"
    default.parent.mkdir(parents=True)
    default.write_bytes(b"default build")
    default.chmod(0o755)
    hardlink = default.with_name("cached-af")
    hardlink.hardlink_to(default)

    bindir = tmp_path / "bin"
    bindir.mkdir()
    real_git = shlex.quote(shutil.which("git", path="/usr/bin:/bin"))
    archive_repo = shlex.quote(str(repo.parent))
    scripts = {
        "git": f'''if [ "$1" = --no-replace-objects ]; then
            [ "$5" = {revision} ] || exit 44
            exec {real_git} -C {archive_repo} "$@"
        fi
        exit 1''',
        "cargo": f'''[ "$AF_BUILD_COMMIT" = {revision} ] || exit 45
        [ "$*" = "build --offline --locked --target {target} -p af-cli --no-default-features" ] || exit 46
        artifact="$CARGO_TARGET_DIR/{target}/debug/af"
        mkdir -p "$(dirname "$artifact")"
        printf writer > "$artifact"
        chmod +x "$artifact"
        [ "$INJECT_FAILURE" != cargo ] || exit 77''',
        "cp": '''/bin/cp "$@" || exit $?
        [ "$INJECT_FAILURE" != copy ] || exit 78''',
        "uv": 'touch "$PYTEST_CALLED"; exit 0',
    }
    for name, body in scripts.items():
        script = bindir / name
        script.write_text(f"#!/bin/sh\n{body}\n", encoding="utf-8")
        script.chmod(0o755)

    pytest_called = tmp_path / "pytest-called"
    result = subprocess.run(
        ["sh", "tools/local-ci.sh", "pytest"], cwd=project, capture_output=True, text=True, timeout=60,
        env={
            **_sh_env(path=f"{bindir}:/usr/bin:/bin"), "INJECT_FAILURE": failure,
            "LOCAL_CI_PYTHONS": "3.11", "PYTEST_CALLED": str(pytest_called), "TMPDIR": str(tmp_path),
        },
    )
    assert result.returncode == 1, result.stdout + result.stderr
    report_dir, = (project / "target/local-ci").iterdir()
    assert f"compat writer {revision}: {diagnostic}" in (report_dir / "pytest.log").read_text()
    assert (report_dir / "results.tsv").read_text().startswith("pytest\tfail\t")
    assert not pytest_called.exists()
    assert default.samefile(hardlink)
    assert hardlink.read_bytes() == b"default build"
    assert not list(tmp_path.glob("af-local-ci.*"))


SENTINEL = "LEDGER-PAYLOAD-SENTINEL"


@pytest.mark.parametrize(
    ("last_line", "reassembled"),
    (
        ("============ 12 passed, 1 xfailed in 3.21s ============", "12 passed, 1 xfailed in 3.21s"),
        ("3 failed, 9 passed, 2 warnings in 10.00s (0:00:10)", "3 failed, 9 passed, 2 warnings in 10.00s"),
        ("1 error in 0.50s", "1 error in 0.50s"),
        (f"12 passed in 3.2s {SENTINEL}", "<no pytest summary>"),
        (f"{SENTINEL} 12 passed in 3.2s", "<no pytest summary>"),
        (f"12 passed, {SENTINEL} in 3.2s", "<no pytest summary>"),
        (f"12 {SENTINEL} in 3.2s", "<no pytest summary>"),
        (f"FAILED tests/test_x.py::test_y - AssertionError: {SENTINEL}", "<no pytest summary>"),
        (f"E   AssertionError: {SENTINEL}", "<no pytest summary>"),
        ("", "<no pytest summary>"),
    ),
    ids=("passed-xfailed", "failed-warnings-timing", "error", "trailing-text", "leading-text", "inner-text",
         "word-for-count", "failure-line", "traceback-line", "empty"),
)
@pytest.mark.parametrize("pytest_rc", (0, 1))
def test_seed_check_reassembles_only_count_tokens_of_the_pytest_summary(
        repo: Path, tmp_path: Path, last_line: str, reassembled: str, pytest_rc: int):
    """원장 해당 없음 — 하니스 `tools/harness/seed-check.sh`(헤더 주석): pytest의 마지막 줄에서 개수·상태 토큰만 다시 조립해 stderr에 찍고, 그 밖의 텍스트(원장 payload를 실을 수 있는 traceback 포함)는 어떤 출력에도 싣지 않는다. 엄격 파싱에 실패하면 `<no pytest summary>`.

    The real script runs from a scratch copy: ``cargo`` is a no-op fake, the
    ``harness_seeds`` example is a fake executable, and ``PYTEST`` is a fake that
    prints earlier lines carrying a sentinel plus the parametrised last line.
    """
    import shutil
    import subprocess

    project = tmp_path / "project"
    (project / "tools" / "harness").mkdir(parents=True)
    shutil.copy(repo / "tools" / "harness" / "seed-check.sh", project / "tools" / "harness" / "seed-check.sh")
    example = project / "target" / "debug" / "examples" / "harness_seeds"
    example.parent.mkdir(parents=True)
    example.write_text("#!/bin/sh\necho seeds-checked\nexit 0\n", encoding="utf-8")
    example.chmod(0o755)
    bindir = tmp_path / "bin"
    bindir.mkdir()
    cargo = bindir / "cargo"
    cargo.write_text("#!/bin/sh\nexit 0\n", encoding="utf-8")
    cargo.chmod(0o755)
    output = tmp_path / "pytest-output.txt"
    output.write_text(f"E   KeyError: {SENTINEL}\n.F.\n{last_line}" + ("\n" if last_line else ""), encoding="utf-8")
    fake = bindir / "fake-pytest"
    fake.write_text(f"#!/bin/sh\ncat {output}\nexit {pytest_rc}\n", encoding="utf-8")
    fake.chmod(0o755)
    env = {
        "PATH": f"{bindir}:/usr/bin:/bin",
        "HOME": str(tmp_path),
        "PYTEST": str(fake),
        "HARNESS_SEED_DIR": str(tmp_path / "seeds"),
    }
    result = subprocess.run(["bash", str(project / "tools" / "harness" / "seed-check.sh")], cwd=tmp_path, env=env,
                            capture_output=True, text=True, timeout=60)
    assert SENTINEL not in result.stdout + result.stderr
    assert result.stdout == "seeds-checked\n"
    expected = ["seed dir set", f"pytest rc={pytest_rc}: {reassembled}"]
    if pytest_rc:
        expected.append(f"pytest failed (rc={pytest_rc}): seed ledgers are clean but the suites are not")
    assert result.stderr.splitlines() == expected, result.stderr
    assert result.returncode == (1 if pytest_rc else 0)
