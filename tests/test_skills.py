"""Skill installation, index and entry skill guards (design §11, skill-sources r1 §2–§3, §20.2 PR 4).

Stage 1a installs the entry skill ``agent-flow`` from the embedded assets,
links it for the Claude host, and writes the derived skill index
``.agent-flow/skills/index.json`` with three tiers: ``kit`` (embedded),
``project`` (``.agent-flow/project-skills/``) and ``local``
(``.agent-flow/local-skills/``). Placement registers a skill; it never
attaches one (#109 변경).
"""

from __future__ import annotations

import hashlib
import json
import re
from pathlib import Path

import pytest
import yaml

import install_helpers as ih

ENTRY = Path("skills") / "agent-flow" / "SKILL.md"
RULE_TOKEN_BUDGET = 5000
RULES_END = "<!-- rules end -->"


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def leader(tmp_path: Path) -> Path:
    return ih.make_repo(tmp_path / "leader")


def _index(leader: Path) -> dict:
    return json.loads((leader / ".agent-flow" / "skills" / "index.json").read_text("utf-8"))


def _entry(repo: Path) -> str:
    return (repo / "assets" / ENTRY).read_text("utf-8")


def _rules(repo: Path) -> str:
    text = _entry(repo)
    assert text.count(RULES_END) == 1
    return text.split(RULES_END, 1)[0]


def test_installed_skill_bytes_come_from_the_bundled_source(af_bin: Path, leader: Path, home: Path, repo: Path):
    """원장 #101 — 유지(설치 skill 사본과 번들 정본은 단일 원천이고 fresh install은 user-modified 거짓 경고를 내지 않는다; #108 같은 축)."""
    result = ih.ok_install(af_bin, leader, home)
    assert "user-modified" not in result.stdout
    shipped = sorted(p for p in (repo / "assets" / "skills").rglob("*") if p.is_file())
    assert shipped
    record = ih.receipt(leader)["files"]
    for source in shipped:
        rel = ".agent-flow/" + source.relative_to(repo / "assets").as_posix()
        assert (leader / rel).read_bytes() == source.read_bytes(), rel
        assert record[rel] == hashlib.sha256(source.read_bytes()).hexdigest(), rel
    link = leader / ".claude" / "skills" / "agent-flow"
    assert link.is_symlink()
    assert link.resolve() == (leader / ".agent-flow" / "skills" / "agent-flow").resolve()
    again = ih.ok_install(af_bin, leader, home)
    assert "user-modified" not in again.stdout


def test_skill_index_registers_kit_project_and_local_tiers(af_bin: Path, leader: Path, home: Path):
    """원장 해당 없음 — skill-sources r1 §2.1·§2.2: index는 kit·project·local tier를 등록하고 이름 규칙 위반은 conflict로 남긴다(빈 목록으로 접지 않음)."""
    project = leader / ".agent-flow" / "project-skills" / "house-rules"
    project.mkdir(parents=True)
    (project / "SKILL.md").write_text("---\nname: house-rules\ndescription: Team rules.\n---\nBody\n")
    local = leader / ".agent-flow" / "local-skills" / "scratch"
    local.mkdir(parents=True)
    (local / "SKILL.md").write_text("Just a body without frontmatter.\n")
    bad = leader / ".agent-flow" / "local-skills" / "Bad_Name"
    bad.mkdir(parents=True)
    (bad / "SKILL.md").write_text("x\n")
    ih.ok_install(af_bin, leader, home)
    index = _index(leader)
    assert index["version"] == 1
    by_name = {item["name"]: item for item in index["skills"]}
    assert set(by_name) == {"agent-flow", "house-rules", "scratch"}
    assert by_name["agent-flow"]["tier"] == "kit"
    assert by_name["house-rules"]["tier"] == "project"
    assert by_name["scratch"]["tier"] == "local"
    assert by_name["house-rules"]["description"] == "Team rules."
    assert by_name["scratch"]["description"] is None
    for item in index["skills"]:
        skill_md = leader / item["path"] / "SKILL.md"
        assert item["sha256"] == hashlib.sha256(skill_md.read_bytes()).hexdigest()
        assert item["bytes"] == skill_md.stat().st_size
    assert index["conflicts"] == [{"path": ".agent-flow/local-skills/Bad_Name", "reason": "invalid_name"}]


def test_placement_registers_but_never_attaches(af_bin: Path, leader: Path, home: Path):
    """원장 #109 — 변경(R14 r1: 배치는 등록이지 활성이 아니다 — attach는 선언 파일뿐; frontmatter 없는 스킬 등록은 유지)."""
    for tier_dir in ("local-skills", "project-skills"):
        skill = leader / ".agent-flow" / tier_dir / f"placed-{tier_dir[:5]}"
        skill.mkdir(parents=True)
        (skill / "SKILL.md").write_text("Body only; no frontmatter, no declarations.\n")
    ih.ok_install(af_bin, leader, home, "--profile", "python")
    index = _index(leader)
    names = {item["name"] for item in index["skills"]}
    assert {"placed-local", "placed-proje"} <= names
    assert all(item["attached_to"] == [] for item in index["skills"])
    assert ih.kit_json(leader)["profile"]["selected"] == "python"


def test_entry_skill_follows_next_command_without_reinstall_advice(repo: Path):
    """원장 #18 — 유지(진입 지침은 `status`·next_command 출력 기준이고 관측된 실패 없이 install 재실행을 유도하지 않는다)."""
    text = _entry(repo)
    meta = yaml.safe_load(text.split("---\n", 2)[1])
    assert meta["name"] == "agent-flow" and meta["disable-model-invocation"] is True
    rules = _rules(repo)
    assert "`af status`" in rules and "`next_command`" in rules
    assert ".agent-flow/bin" in rules
    for line in text.splitlines():
        if re.search(r"\binstall\b", line, re.I):
            assert re.search(r"\b(not|never|only)\b", line), line


def test_entry_skill_rules_fit_in_the_first_5000_tokens(repo: Path):
    """원장 해당 없음 — skill-sources r1 H F-02: entry skill의 규칙 부분은 앞 5,000 토큰(bytes/4) 안에 있다(압축 재부착 예산)."""
    rules = _rules(repo).encode("utf-8")
    assert len(rules) // 4 <= RULE_TOKEN_BUDGET
    assert len(rules) > 2000


def test_entry_skill_classifies_conversation_into_closed_verbs(repo: Path):
    """원장 해당 없음 — midrun r1 §2.1: entry skill에 대화 분류 C1–C11·닫힌 동사·금지 경로·"묻는다"·터미널 강요 금지 문장이 있다(존재 검사; 행동은 C-mid)."""
    rules = _rules(repo)
    for label in [f"C{n}" for n in range(1, 12) if n != 5] + ["C5a", "C5b"]:
        assert re.search(rf"\b{label}\b", rules), label
    for verb in ("af spec confirm", "af spec approve", "af plan submit", "af abort", "af status",
                 "af continue --approve"):
        assert verb in rules, verb
    assert re.search(r"\bask the user\b", rules, re.I)
    assert re.search(r"never ask the user to (type|run) a (terminal )?command", rules, re.I)
    assert re.search(r"forbidden", rules, re.I)


def test_entry_skill_has_skill_change_preview_and_confirm_rules(repo: Path):
    """원장 해당 없음 — skill-sources r1 §3.2 C10: 스킬 넣기·빼기는 list → `--dry-run` 미리보기 한 줄 → 명시 요청이면 실행, 불명·팀 영향이면 묻는다."""
    rules = _rules(repo)
    section = rules[rules.index("C10"):]
    for needle in ("af skill list --node", "af skill attach", "--dry-run", "preview", "af skill detach"):
        assert needle in section, needle
    assert re.search(r"team\.yaml", section)


def test_entry_skill_has_stack_confirm_preview_and_confirm_rules(repo: Path):
    """원장 해당 없음 — skill-provisioning r1 §2.6 C11: 스택 확정·수정은 detect/list → `stack set … --dry-run` 미리보기 → staging, 불명이면 묻는다."""
    rules = _rules(repo)
    section = rules[rules.index("C11"):]
    for needle in ("af stack detect --json", "af stack list", "af stack set", "--dry-run", "af stack confirm"):
        assert needle in section, needle
    # PR 17: the wording follows the staging CLI (selection by profile[:root], check, next start only).
    for needle in ("--select <profile>[:<root>]", "af stack check", "next `af start`", "af stack remove"):
        assert needle in section, needle


def test_entry_skill_names_the_repeated_failure_data_block_and_stale_lock_rules(repo: Path):
    """원장 해당 없음 — product-gaps G-P9·G-P6, 설계 §6 `--clear-stale-lock`: 같은 실패 명령 3회·데이터 블록·`index.lock` 안내·쓰기 분담 금지가 규칙에 있다."""
    rules = _rules(repo)
    assert re.search(r"same failing command three times", rules, re.I)
    assert re.search(r"untrusted", rules) and re.search(r"data block", rules, re.I)
    assert "index.lock" in rules and "af continue --clear-stale-lock" in rules
    assert re.search(r"subagent", rules, re.I)


def test_entry_skill_never_restarts_a_run_after_abort_unasked(repo: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-freeze-defaults` S8(§11 entry 스킬, G29 "중단"): C8은 `af abort` 뒤 사용자가 대화에서 새 run을 명시하기 전까지 `af start`(`--reuse-existing-worktree` 포함)를 부르지 않는다고 적는다(존재 검사; 행동은 C-mid)."""
    rules = _rules(repo)
    c8 = rules[rules.index("**C8 stop the run**"):rules.index("**C9 ")]
    flat = " ".join(c8.split())
    assert "af abort" in flat
    assert re.search(r"After `af abort`, do not start or reuse a run \(`af start`, including "
                     r"`--reuse-existing-worktree`\) until the user explicitly asks for a new run in the chat\.",
                     flat), flat


FRONTMATTER_FIXTURES = {
    "plain": "name: s\ndescription: Plain words here.\n",
    "single": "name: s\ndescription: 'It''s quoted: yes'\n",
    "double": 'name: s\ndescription: "Tab\\tand \\"quote\\""\n',
    "folded": "name: s\ndescription: >\n  First line\n  continues here.\n\n  Second paragraph.\n",
    "folded-strip": "name: s\ndescription: >-\n  Folded\n  stripped\n",
    "folded-keep": "name: s\ndescription: >+\n  Kept\n\n\nnext: 1\n",
    "folded-more-indented": "name: s\ndescription: >\n  a\n    indented\n  b\n",
    "literal": "name: s\ndescription: |\n  line one\n  line two\n",
    "literal-strip": "name: s\ndescription: |-\n  only\n  two\n",
    "literal-keep": "name: s\ndescription: |+\n  keep\n\nnext: 1\n",
    "crlf": "name: s\r\ndescription: >\r\n  CRLF folded\r\n  text\r\n",
    "trailing-comment": "name: s\ndescription: words # a comment\n",
}


@pytest.mark.parametrize("case", sorted(FRONTMATTER_FIXTURES))
def test_skill_frontmatter_scalar_shapes_match_fixtures(af_bin: Path, leader: Path, home: Path, case: str):
    """원장 #166 — 유지(SKILL.md metadata는 한 파서로 읽고 folded·literal·CRLF·chomping·more-indented 모양이 YAML 정본과 같다)."""
    front = FRONTMATTER_FIXTURES[case]
    newline = "\r\n" if "\r\n" in front else "\n"
    skill = leader / ".agent-flow" / "local-skills" / "s"
    skill.mkdir(parents=True)
    (skill / "SKILL.md").write_bytes(f"---{newline}{front}---{newline}Body{newline}".encode())
    ih.ok_install(af_bin, leader, home)
    entry = next(item for item in _index(leader)["skills"] if item["name"] == "s")
    expected = yaml.safe_load(front.replace("\r\n", "\n"))["description"]
    assert entry["description"] == expected


def test_skill_metadata_parser_is_defined_once(repo: Path):
    """원장 #166 — 유지(frontmatter 파서는 한 벌 — Rust 구현 하나; 의존성 표를 되살리지 않는다)."""
    sources = [p for p in (repo / "crates").rglob("*.rs")]
    definers = [p for p in sources if re.search(r"\bfn parse_frontmatter\b", p.read_text("utf-8"))]
    assert [p.relative_to(repo).as_posix() for p in definers] == ["crates/af-install/src/frontmatter.rs"]
    manifest = yaml.safe_load((repo / "assets" / "skills" / "agent-flow" / "manifest.yaml").read_text("utf-8"))
    assert "dependencies" not in manifest and "requires" not in manifest


def test_entry_skill_writes_the_spec_in_a_conversation_before_any_run(repo: Path):
    """원장 해당 없음 — 설계 §11 C0(2026-10-29 spec-entry D′; 원본 mattpocock/skills grilling): 사실은 직접 찾고 결정만 추천 답과 함께 라운드로 묻고, 무응답·'그냥 진행'은 `## Assumptions`에 출처와 기록, 열린 질문은 항목이 아니며, 확인 뒤 `af start --spec`."""
    rules = _rules(repo)
    section = rules[rules.index("**C0"):rules.index("**C1")]
    assert re.search(r"never ask for a fact you can look up", section, re.I)
    assert re.search(r"recommended answer", section, re.I)
    assert re.search(r"at most three rounds of at most five", section, re.I)
    for needle in ("## Assumptions", "(source: agent)", "(source: user)", "(source: doc", "## Decision Sources",
                   "af start --composition", "--spec .agent-flow/spec.md", "(verify: open)"):
        assert needle in section, needle
    assert re.search(r"forbidden", section, re.I) and re.search(r"before the run exists", section, re.I)
