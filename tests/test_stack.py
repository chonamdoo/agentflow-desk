"""Stack detection guards (design §6 `stack detect`, §7.1, §20.2 PR 7; R15 r1 §2.3·§4.4·D-P8).

`af stack detect [--json] [--max-depth N]` is a proposal: it walks the
working tree of the current checkout, applies the built-in classification
rules to every directory down to the depth limit and prints candidates
`{root, profile, signals[{path, rule}], confidence: exact|ambiguous|error}`
with `skipped[{path, reason: depth|ignored|fixed}]` and the
`detect_rules_digest` of the rules. It writes nothing (no record, no
journal, no cache) and needs no network.

The guards drive the real binary from an installed fixture repository and
never import the implementation.
"""

from __future__ import annotations

import json
import os
import subprocess
from pathlib import Path

import pytest

import install_helpers as ih

CORPUS_PATH = Path(__file__).resolve().parent / "fixtures" / "stack-detect" / "corpus.json"
CORPUS = json.loads(CORPUS_PATH.read_text("utf-8"))
CASES = {case["name"]: case for case in CORPUS["cases"]}
AGENT_FLOW_SKIP = {"path": ".agent-flow", "reason": "fixed"}
CONFIDENCE = {"exact", "ambiguous", "error"}
REASONS = {"depth", "ignored", "fixed"}


def _installed(af_bin: Path, tmp_path: Path, name: str = "leader") -> tuple[Path, Path]:
    home = tmp_path / "home"
    home.mkdir(exist_ok=True)
    leader = ih.make_repo(tmp_path / name)
    ih.ok_install(af_bin, leader, home, "--ci")
    return leader, home


def _write_case(leader: Path, case: dict) -> None:
    for rel, text in case.get("files", {}).items():
        path = leader / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text.encode("utf-8"))
    for rel, hexed in case.get("files_hex", {}).items():
        path = leader / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(bytes.fromhex(hexed))
    for rel, target in case.get("symlinks", {}).items():
        (leader / rel).symlink_to(target)
    if "exclude" in case:
        exclude = ih.common(leader) / "info" / "exclude"
        exclude.write_text(exclude.read_text("utf-8") + case["exclude"], "utf-8")


def _detect(af_bin: Path, cwd: Path, home: Path, *args: str, extra_env: dict | None = None,
            prefix: tuple[str, ...] = ()) -> subprocess.CompletedProcess[str]:
    if prefix:
        return subprocess.run([*prefix, str(af_bin), "stack", "detect", *args], cwd=cwd,
                              env=ih.env(home, extra_env), capture_output=True, text=True,
                              timeout=60, check=False)
    return ih.run(af_bin, "stack", "detect", *args, cwd=cwd, home=home, extra_env=extra_env)


def _json(result: subprocess.CompletedProcess[str]) -> dict:
    assert result.returncode == 0, result.stdout + result.stderr
    return json.loads(result.stdout)


def _expected_skipped(case: dict) -> list[dict]:
    return sorted([*case["expect"]["skipped"], AGENT_FLOW_SKIP], key=lambda s: s["path"].encode())


def test_stack_detect_writes_nothing_and_reports_signals_and_confidence(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `stack detect`·R15 r1 §2.3(탐지는 제안: 쓰기 0·네트워크 0, 후보마다 신호·confidence).

    A tree with one exact, one ambiguous and one damaged root: the answer
    names every root with its signals and confidence, the damaged file is an
    `error` candidate (never an empty result), and neither the checkout, its
    git dir (index, refs, runtime root) nor HOME changes.
    """
    leader, home = _installed(af_bin, tmp_path)
    _write_case(leader, {"files": {
        "services/api/pyproject.toml": "[project]\nname='api'\n",
        "apps/web/package.json": '{"dependencies":{"next":"16"}}',
        "apps/web/pyproject.toml": "[tool.ruff]\n",
        "apps/bad/package.json": '{"dependencies":',
    }})
    before = ih.tree_state(tmp_path)

    result = _detect(af_bin, leader, home, "--json")
    body = _json(result)
    assert result.stderr == ""
    assert set(body) == {"candidates", "skipped", "detect_rules_digest", "max_depth"}
    assert body["max_depth"] == CORPUS["default_max_depth"]
    assert len(body["detect_rules_digest"]) == 64
    assert int(body["detect_rules_digest"], 16) >= 0
    by_root: dict[str, list[dict]] = {}
    for cand in body["candidates"]:
        assert set(cand) - {"error"} == {"root", "profile", "signals", "confidence"}
        assert cand["confidence"] in CONFIDENCE
        assert cand["signals"], cand
        for signal in cand["signals"]:
            assert set(signal) == {"path", "rule"}
            assert signal["path"].startswith(cand["root"] + "/") or cand["root"] == "."
        by_root.setdefault(cand["root"], []).append(cand)
    assert [(c["profile"], c["confidence"]) for c in by_root["services/api"]] == [("python", "exact")]
    assert by_root["services/api"][0]["signals"] == [{"path": "services/api/pyproject.toml", "rule": "pyproject.toml"}]
    assert [(c["profile"], c["confidence"]) for c in by_root["apps/web"]] == [
        ("nextjs", "ambiguous"), ("python", "ambiguous")]
    assert [(c["profile"], c["confidence"]) for c in by_root["apps/bad"]] == [(None, "error")]
    assert "apps/bad/package.json" in by_root["apps/bad"][0]["error"]
    for skip in body["skipped"]:
        assert set(skip) == {"path", "reason"} and skip["reason"] in REASONS

    text = _detect(af_bin, leader, home)
    assert text.returncode == 0, text.stderr
    for root in ("services/api", "apps/web", "apps/bad"):
        assert root in text.stdout
    assert "ambiguous" in text.stdout and "error" in text.stdout

    assert ih.tree_state(tmp_path) == before


def _can_unshare_network() -> bool:
    try:
        return subprocess.run(["unshare", "-rn", "true"], capture_output=True, timeout=10).returncode == 0
    except (OSError, subprocess.SubprocessError):
        return False


def test_stack_detect_needs_no_network(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `stack detect`(네트워크 0): 네트워크 namespace 없이 같은 답을 낸다.

    Needs an unprivileged user namespace (`unshare -rn`); hosts that forbid
    them (AppArmor userns restriction) skip with that reason.
    """
    if not _can_unshare_network():
        pytest.skip("unprivileged network namespaces are not available here (unshare -rn)")
    leader, home = _installed(af_bin, tmp_path)
    _write_case(leader, {"files": {"pyproject.toml": "[project]\n", "web/package.json": "{}"}})
    online = _detect(af_bin, leader, home, "--json")
    offline = _detect(af_bin, leader, home, "--json", prefix=("unshare", "-rn"))
    assert offline.returncode == 0, offline.stderr
    assert offline.stdout == online.stdout
    assert _json(online)["candidates"]


@pytest.mark.parametrize("name", sorted(CASES))
def test_stack_detect_fixture_corpus_matches_rules_digest(af_bin: Path, tmp_path: Path, name: str):
    """원장 #10 — 유지(Android plugin 있는 Gradle만 android, 모든 Gradle ≠ android; v1 분류 규칙을 corpus로 이관하고 `detect_rules_digest`로 pin).

    Every corpus case gets exactly its expected candidates and skipped
    entries, and the answer carries the rules digest the corpus pins: the
    rules cannot change without the corpus changing with them.
    """
    case = CASES[name]
    leader, home = _installed(af_bin, tmp_path)
    _write_case(leader, case)
    args = ["--json"]
    if "max_depth" in case:
        args += ["--max-depth", str(case["max_depth"])]
    body = _json(_detect(af_bin, leader, home, *args))
    assert body["detect_rules_digest"] == CORPUS["detect_rules_digest"]
    assert body["max_depth"] == case.get("max_depth", CORPUS["default_max_depth"])
    assert body["candidates"] == case["expect"]["candidates"]
    assert body["skipped"] == _expected_skipped(case)


def test_stack_detect_corpus_covers_v1_monorepo_depth_and_ignore_classes():
    """원장 #10 — 유지(corpus 구성: v1 분류 규칙 11건 이상 + 모노레포 10건 이상 + 깊이 경계·check-ignore 차이·skipped 보고, R15 r1 §4.4)."""
    names = list(CASES)
    assert len(names) == len(CORPUS["cases"]), "case names must be unique"
    assert sum(n.startswith("v1-") for n in names) >= 11
    assert sum(n.startswith("mono-") for n in names) >= 10
    assert sum(n.startswith("depth-") for n in names) >= 2
    assert sum(n.startswith("ignore-") for n in names) >= 2
    reasons = {s["reason"] for c in CORPUS["cases"] for s in c["expect"]["skipped"]}
    assert reasons == REASONS
    confidences = {c["confidence"] for case in CORPUS["cases"] for c in case["expect"]["candidates"]}
    assert confidences == CONFIDENCE


def test_stack_detect_profiles_come_from_the_builtin_catalog(repo: Path):
    """원장 해당 없음 — 설계 §20.2 PR 7(탐지 입력 = PR 4 내장 profile 카탈로그): 탐지가 내는 profile은 전부 `assets/profiles/`에 있다."""
    catalog = {p.stem for p in (repo / "assets" / "profiles").glob("*.yaml")}
    produced = {c["profile"] for case in CORPUS["cases"] for c in case["expect"]["candidates"]} - {None}
    assert produced <= catalog
    assert produced >= catalog - {"generic"}, "every non-fallback catalog profile has a detection case"


def test_stack_detect_escapes_non_utf8_and_percent_in_paths(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 v2.10 경로 escape 규칙(무효 UTF-8 바이트와 리터럴 `%`만 `%XX`, 전단사)을 탐지 출력 경로에도 적용."""
    leader, home = _installed(af_bin, tmp_path)
    odd = os.fsencode(leader) + b"/caf\xe9"
    os.mkdir(odd)
    with open(odd + b"/pyproject.toml", "wb") as handle:
        handle.write(b"[project]\n")
    (leader / "100%").mkdir()
    (leader / "100%" / "package.json").write_text("{}", "utf-8")
    (leader / "한글").mkdir()
    (leader / "한글" / "Package.swift").write_text("", "utf-8")
    body = _json(_detect(af_bin, leader, home, "--json"))
    roots = {c["root"]: c for c in body["candidates"]}
    assert roots["caf%E9"]["signals"] == [{"path": "caf%E9/pyproject.toml", "rule": "pyproject.toml"}]
    assert roots["100%25"]["profile"] == "node"
    assert roots["한글"]["profile"] == "ios"


@pytest.mark.parametrize("args", (
    ["--max-depth"],
    ["--max-depth", "-1"],
    ["--max-depth", "x"],
    ["--max-depth", "65"],
    ["--max-depth", "1", "--max-depth", "2"],
    ["--json", "--json"],
    ["--root", "."],
    ["extra"],
))
def test_stack_detect_rejects_unknown_or_malformed_options_with_exit_2(af_bin: Path, tmp_path: Path, args):
    """원장 해당 없음 — 설계 §6 CLI(축약·추측 없음): 잘못된 옵션은 rc 2, stdout 없음, 쓰기 0. `--max-depth`·`--json`만 받는다(checkout을 지명하는 옵션 없음, R15 r1 §4.3)."""
    leader, home = _installed(af_bin, tmp_path)
    before = ih.tree_state(tmp_path)
    result = _detect(af_bin, leader, home, *args)
    assert result.returncode == 2, result.stdout + result.stderr
    assert result.stdout == ""
    assert "unknown or unsupported command" not in result.stderr  # rejected by `stack detect` itself
    assert "af stack detect" in result.stderr
    assert ih.tree_state(tmp_path) == before


def test_stack_detect_option_order_does_not_matter(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `stack detect [--json] [--max-depth N]`."""
    leader, home = _installed(af_bin, tmp_path)
    _write_case(leader, {"files": {"a/b/pyproject.toml": "[project]\n"}})
    one = _detect(af_bin, leader, home, "--json", "--max-depth", "1")
    two = _detect(af_bin, leader, home, "--max-depth", "1", "--json")
    assert _json(one) == _json(two)
    assert _json(one)["skipped"] == [AGENT_FLOW_SKIP, {"path": "a/b", "reason": "depth"}]


def test_stack_detect_walks_the_checkout_of_the_working_directory(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — R15 r1 §2.3(leader 또는 int ws 작업 트리): 하위 디렉터리에서 실행해도 checkout 최상위부터 걷고, linked worktree에서는 그 checkout만 걷는다."""
    leader, home = _installed(af_bin, tmp_path)
    _write_case(leader, {"files": {"pyproject.toml": "[project]\n", "web/package.json": "{}"}})
    from_top = _json(_detect(af_bin, leader, home, "--json"))
    from_sub = _json(_detect(af_bin, leader / "web", home, "--json"))
    assert from_sub == from_top

    linked = ih.linked_worktree(leader, tmp_path / "wt")
    (linked / "Package.swift").write_text("", "utf-8")
    body = _json(_detect(af_bin, linked, home, "--json"))
    assert body["candidates"] == [
        {"root": ".", "profile": "ios", "confidence": "exact", "signals": [{"path": "Package.swift", "rule": "Package.swift"}]}
    ]


def test_stack_detection_is_independent_of_host_adapter(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §8.2·§16(R12 K1): host 종류·hook 유무·host env가 탐지 판정을 바꾸지 않는다.

    The same tree under an installation without hosts and one with the
    Claude registration and hooks yields the same candidates and rules
    digest; host environment variables change nothing in the answer.
    """
    files = {"files": {
        "pyproject.toml": "[project]\n",
        "apps/web/package.json": '{"dependencies":{"next":"16"}}',
        "android/settings.gradle.kts": "",
    }}
    ci, home = _installed(af_bin, tmp_path, "ci")
    _write_case(ci, files)
    claude = ih.make_repo(tmp_path / "claude")
    ih.ok_install(af_bin, claude, home, "--hosts", "claude")
    _write_case(claude, files)

    plain = _json(_detect(af_bin, ci, home, "--json"))
    hosted = _json(_detect(af_bin, claude, home, "--json"))
    assert hosted["candidates"] == plain["candidates"]
    assert hosted["detect_rules_digest"] == plain["detect_rules_digest"]

    host_env = {
        "CLAUDECODE": "1",
        "CLAUDE_PROJECT_DIR": str(ci),
        "CLAUDE_CODE_ENTRYPOINT": "cli",
        "CODEX_HOME": str(tmp_path / "codex"),
        "OMP_SESSION": "1",
        "AGENT_FLOW_PROFILE": "spring",
        "AGENT_FLOW_HOST": "codex",
    }
    for key, value in host_env.items():
        varied = _detect(af_bin, ci, home, "--json", extra_env={key: value})
        assert varied.returncode == 0, varied.stderr
        assert json.loads(varied.stdout) == plain, key
