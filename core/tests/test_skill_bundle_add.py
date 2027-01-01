"""`af skill add` with several subjects, and three warnings add/attach owe (design proposal skill-sources §16, 2026-11-13; §32.x `feat/1b-skill-sources`).

The contract table in `docs/design/proposals/skill-sources.md` §16.4 has one
row per guard here (B1·B3·B4 rows have one guard per form).

* Warnings — nothing pinned or injected changes:
  A1 a team-source skill whose name is a kit skill's warns W-S2 the way the
  project path does; A2 a SKILL.md frontmatter `requires` list (v1's) naming
  skills the node does not hold after the change warns W-S8 (v2 follows
  `manifest.yaml` `requires_skills` only) and attaches nothing; A3 `add
  <name>@<source>` reports V24 per_node for the node it touches, as the
  staging layer already does.
* Several subjects of one form: `af skill add <name>@<source> [...]` (install
  grade, one transaction) and `af skill add <path> [...]` (staging layer, one
  CAS). All or nothing; each source fetched once and `team.yaml` written once;
  the result equals the single-subject commands run in argument order; a
  single subject is byte for byte what it was; mixing forms, `--path` with
  several sources and the same subject twice are usage errors; a refusal of
  any subject refuses the command and names that subject; warnings per subject
  and per_node once on the final set; one `SkillChange` line of the existing
  shape; a process killed after `team.yaml` leaves the state a killed single
  add leaves, and `af skill sync` takes it over.

All fixtures are local (git upstreams over `file://`); nothing reaches the
network and no model is called. The guards drive the installed binary and
read only what it leaves on disk.
"""

from __future__ import annotations

import hashlib
import json
import re
import subprocess
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat
TEAM = ".agent-flow/team.yaml"
# Small budgets so a node crosses per_node with three 220-byte skills (V24, §8.1).
SMALL = "schema: 1\npolicy_envelope:\n  skills:\n    max_bytes: {per_skill: 400, per_node: 600}\n"
HIDES_KIT = re.compile(r'^skill "agent-flow": \S+ hides kit$')


# --- fixtures ----------------------------------------------------------------------------------


def _skill(rp: bh.Repo, *args: str, env: dict | None = None) -> subprocess.CompletedProcess[str]:
    return sh.af(rp, "skill", *args, extra_env=HOST if env is None else env)


def _json(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout + result.stderr
    return json.loads(lines[0])


def _usage(result: subprocess.CompletedProcess[str]) -> None:
    """Refused at the argument stage: rc 2, no `SkillChange` line, the usage text on stderr."""
    assert result.returncode == 2, result.stdout + result.stderr
    assert result.stdout == "", result.stdout
    assert "usage: af skill" in result.stderr, result.stderr


def _commit(cwd: Path, message: str = "c") -> str:
    lf.git(cwd, "add", "-A")
    lf.git(cwd, "-c", "user.name=u", "-c", "user.email=u@e", "commit", "-q", "-m", message)
    return lf.git(cwd, "rev-parse", "HEAD")


def _md(name: str, *, requires: tuple[str, ...] = (), block: bool = False, size: int = 0) -> str:
    """A SKILL.md; `requires` is v1's frontmatter list (flow `[a, b]` or a block list); `size` pads to that many bytes."""
    text = f"---\nname: {name}\ndescription: {name} rules\n"
    if requires:
        text += ("requires:\n" + "".join(f"  - {r}\n" for r in requires)) if block else f"requires: [{', '.join(requires)}]\n"
    text += f"---\n# {name}\n"
    if size:
        pad = size - len(text.encode()) - 1
        assert pad > 0, (name, size)
        text += "x" * pad + "\n"
    return text


def _upstream(tmp_path: Path, skills: dict[str, str], name: str = "upstream",
              extra: dict[str, str] | None = None) -> Path:
    """A team skill repository: `skills/<name>/SKILL.md` per skill (fetched over `file://`)."""
    root = lf.make_repo(tmp_path / name)
    for skill, body in skills.items():
        sh.write(root / "skills" / skill / "SKILL.md", body)
    for rel, text in (extra or {}).items():
        sh.write(root / rel, text)
    _commit(root, "skills")
    return root


def _repo(af_bin: Path, tmp_path: Path, label: str, *, team: str | None = None,
          sources: tuple[tuple[str, Path], ...] = (), install_args: tuple[str, ...] = ()) -> bh.Repo:
    """An installed leader under `tmp_path/label` with the team file and git sources declared and committed."""
    rp = sh.setup(af_bin, tmp_path / label, install_args=install_args)
    if team is not None:
        sh.team(rp, team)
    for sid, upstream in sources:
        _json(_skill(rp, "source", "add", sid, "--kind", "git", "--url", f"file://{upstream}", "--ref", "main"))
    if sources:
        sh.commit_all(rp, "sources")
    return rp


def _place(rp: bh.Repo, name: str, body: str, tier: str = "project-skills") -> str:
    """Place a skill directory in the checkout; returns the checkout-relative path `add` takes."""
    sh.write(rp.leader / ".agent-flow" / tier / name / "SKILL.md", body)
    return f".agent-flow/{tier}/{name}"


def _team_bytes(rp: bh.Repo) -> bytes | None:
    path = rp.leader / TEAM
    return path.read_bytes() if path.exists() else None


def _copy(rp: bh.Repo, name: str) -> Path:
    return rp.leader / ".agent-flow" / "team-skills" / name


def _tree(directory: Path) -> dict[str, bytes]:
    return {p.relative_to(directory).as_posix(): p.read_bytes() for p in sorted(directory.rglob("*")) if p.is_file()}


def _record(rp: bh.Repo) -> Path:
    return rp.common / "agent-flow" / "team-skills.json"


def _journal_path(rp: bh.Repo) -> Path:
    return rp.common / "agent-flow" / "skills.journal.jsonl"


def _journal(rp: bh.Repo) -> list[dict]:
    path = _journal_path(rp)
    return [json.loads(line) for line in path.read_text("utf-8").splitlines()] if path.exists() else []


def _staging(rp: bh.Repo) -> list[dict]:
    path = rp.common / "agent-flow" / "skills-staging.json"
    return json.loads(path.read_text("utf-8"))["entries"] if path.exists() else []


def _everything(rp: bh.Repo) -> dict:
    """The leader (with its git dir) and HOME, minus the skill cache (a refused add may have fetched into it)."""
    return {k: v for k, v in ih.tree_state(rp.tmp, skip=("toolbin",)).items() if "skill-cache" not in k}


def _codes(items: list[dict]) -> list[str]:
    return [i["code"] for i in items]


def _msgs(out: dict, code: str, key: str = "warnings") -> list[str]:
    return [i["message"] for i in out[key] if i["code"] == code]


def _names(rows: list[dict]) -> list[str]:
    return [r["name"] for r in rows]


def _nodes(rp: bh.Repo) -> dict:
    return _json(_skill(rp, "list", "--json"))["nodes"]


def _abort(rp: bh.Repo, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


def _pin(rp: bh.Repo) -> dict:
    """What the next `start` pins for the skills (the run is aborted again)."""
    sh.commit_all(rp, "declarations")
    body, _ = sh.ok_start(rp)
    pinned = sh.one(rp, body["run"], "bundle.pinned")
    _abort(rp, body["run"])
    return {"skills": pinned["skills"], "placements": pinned["skills_placements"],
            "treatment": pinned["graph"]["treatment_digest"], "eval_status": pinned["graph"]["eval_status"]}


def _settled(rp: bh.Repo, names: tuple[str, ...]) -> dict:
    """The files an install-grade add leaves: `team.yaml`, the copies and the record."""
    return {"team": _team_bytes(rp), "copies": {n: _tree(_copy(rp, n)) for n in names},
            "record": _record(rp).read_bytes()}


def _sha(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


# --- A. warnings --------------------------------------------------------------------------------


def test_team_source_skill_named_like_a_kit_skill_warns_w_s2_like_the_project_path(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 A1 · r1 §2.1 K-S5·D-S1(팀 선언 이름이 kit 이름을 가리면 project 경로와 같은 W-S2 "… hides kit"; add·check·start 배너 모두, pin(`shadows` 포함)·주입 바이트 불변)."""
    body = _md("agent-flow")
    upstream = _upstream(tmp_path, {"agent-flow": body})
    rp = _repo(af_bin, tmp_path, "team", sources=(("src", upstream),))
    out = _json(_skill(rp, "add", "agent-flow@src", "--node", "work"))
    assert out["errors"] == [] and _names(out["ops"]) == ["agent-flow"]
    assert "work: [agent-flow]" in (rp.leader / TEAM).read_text("utf-8")
    [warning] = _msgs(out, "W-S2")
    assert HIDES_KIT.match(warning) and ".agent-flow/team-skills/agent-flow" in warning, warning
    assert _msgs(_json(_skill(rp, "check")), "W-S2") == [warning]
    sh.commit_all(rp, "team skill")
    started, _ = sh.ok_start(rp)
    assert [b["text"] for b in started["banners"] if b["code"] == "W-S2"] == [warning]
    pin = sh.one(rp, started["run"], "bundle.pinned")["skills"]["agent-flow"]
    assert pin["tier"] == "team" and pin["shadows"] == [] and pin["sha256"] == _sha(body.encode())
    _abort(rp, started["run"])
    # The project path, for the same name: the same code and the same words.
    project = _repo(af_bin, tmp_path, "project")
    path = _place(project, "agent-flow", body)
    sh.commit_all(project, "placement")
    [mine] = _msgs(_json(_skill(project, "add", path, "--node", "work")), "W-S2")
    assert HIDES_KIT.match(mine), mine


def test_frontmatter_requires_missing_from_the_node_warns_w_s8_and_attaches_nothing(af_bin: Path, tmp_path: Path):
    """원장 #223 — 유지(필수 dependency는 manifest `requires_skills` 폐쇄로만 따라간다; 이 행은 v1 frontmatter `requires`가 조용히 무시되는 것을 경고로 보일 뿐) — 설계 skill-sources §16 A2(W-S8: 붙는 subject의 frontmatter `requires` 중 바뀐 뒤 그 노드에 없는 이름 — subject·노드·빠진 이름·"manifest.yaml requires_skills"를 말하고, 아무것도 붙이지 않는다; 모두 있으면 경고 없음)."""
    upstream = _upstream(tmp_path, {
        "needs-two": _md("needs-two", requires=("helper-a", "helper-b")),
        "helper-a": _md("helper-a"),
    })
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),))
    out = _json(_skill(rp, "add", "needs-two@src", "--node", "work"))
    [warning] = _msgs(out, "W-S8")
    for word in ('"needs-two"', "helper-a", "helper-b", "work", "manifest.yaml", "requires_skills"):
        assert word in warning, (word, warning)
    # Nothing is attached for the frontmatter list: the node holds the subject alone.
    assert _names(out["resolved"]["after"]["work"]) == ["needs-two"]
    assert "work: [needs-two]" in (rp.leader / TEAM).read_text("utf-8")
    # The staging layer follows the same rule (a block list too); a name already on the node is no warning.
    _json(_skill(rp, "add", "helper-a@src", "--node", "plan"))
    block = _place(rp, "needs-a", _md("needs-a", requires=("helper-a",), block=True))
    flow = _place(rp, "needs-b", _md("needs-b", requires=("helper-b",)))
    sh.commit_all(rp, "placements")
    assert _msgs(_json(_skill(rp, "add", block, "--node", "plan")), "W-S8") == []
    [on_review] = _msgs(_json(_skill(rp, "attach", "needs-a", "--node", "review")), "W-S8")
    assert '"needs-a"' in on_review and "helper-a" in on_review and "review" in on_review
    [on_plan] = _msgs(_json(_skill(rp, "add", flow, "--node", "plan")), "W-S8")
    assert '"needs-b"' in on_plan and "helper-b" in on_plan and "helper-a" not in on_plan
    nodes = _nodes(rp)
    assert _names(nodes["review"]) == ["needs-a"] and "helper-b" not in _names(nodes["plan"])


def test_w_s8_names_only_skill_names_never_a_mapping_item(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 A2(W-S8은 "빠진 스킬"을 말한다): 블록 목록 항목이 매핑(`- name: x`)이면 스킬 이름이 아니라서 W-S8에 나오지 않는다 — 이름만 있는 목록이면 경고가 없고, 이름이 섞이면 이름만 말한다."""
    upstream = _upstream(tmp_path, {
        "only-mapping": _md("only-mapping", requires=("name: x",), block=True),
        "mixed": _md("mixed", requires=("name: x", "helper-b", "Not A Name"), block=True),
    })
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),))
    assert _msgs(_json(_skill(rp, "add", "only-mapping@src", "--node", "work")), "W-S8") == []
    [warning] = _msgs(_json(_skill(rp, "add", "mixed@src", "--node", "plan")), "W-S8")
    assert "helper-b" in warning and "name: x" not in warning and "Not A Name" not in warning, warning


def test_add_from_a_source_reports_the_per_node_warning_of_the_node_it_touches(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 A3 · r1 §8.1 V24(per_node 초과는 경고 + 기록): `add <name>@<source>`도 staging 층처럼 바뀐 노드가 끝 집합에서 넘으면(새로 넘거나 넘은 채 남으면) V24를 `warnings[]`에 낸다; 바꾸지 않은 노드는 다시 말하지 않고 `check`가 말한다; 쓰는 것은 그대로."""
    upstream = _upstream(tmp_path, {f"part-{i}": _md(f"part-{i}", size=220) for i in range(1, 6)})
    rp = _repo(af_bin, tmp_path, "r", team=SMALL, sources=(("src", upstream),))
    for i in (1, 2):
        assert "V24" not in _codes(_json(_skill(rp, "add", f"part-{i}@src", "--node", "work"))["warnings"]), i
    crossed = _json(_skill(rp, "add", "part-3@src", "--node", "work"))
    [warning] = _msgs(crossed, "V24")
    assert '"work"' in warning and "660 bytes" in warning and "per_node 600" in warning, warning
    assert "work: [part-1, part-2, part-3]" in (rp.leader / TEAM).read_text("utf-8")
    still = _json(_skill(rp, "add", "part-4@src", "--node", "work"))
    [again] = _msgs(still, "V24")
    assert '"work"' in again and "880 bytes" in again, again
    assert _msgs(_json(_skill(rp, "add", "part-5@src", "--node", "plan")), "V24") == []
    assert _msgs(_json(_skill(rp, "check")), "V24") == [again]
    # The staging layer's rule, which the source path now shares: attach crossing on another node.
    for i in (1, 2, 3):
        _place(rp, f"local-{i}", _md(f"local-{i}", size=220), tier="local-skills")
    assert _msgs(_json(_skill(rp, "add", ".agent-flow/local-skills/local-1", "--node", "review")), "V24") == []
    assert _msgs(_json(_skill(rp, "attach", "local-2", "--node", "review")), "V24") == []
    [review] = _msgs(_json(_skill(rp, "attach", "local-3", "--node", "review")), "V24")
    assert '"review"' in review and "660 bytes" in review, review


# --- B. several subjects ------------------------------------------------------------------------


def test_bundle_add_from_sources_is_all_or_nothing(af_bin: Path, tmp_path: Path):
    """원장 #64 — 유지(검증되지 않은 source는 fail-closed) — 설계 skill-sources §16 B1(규칙 1: subject 하나라도 오류면 rc 2, `team.yaml`·`team-skills/`·기록·journal·staging 쓰기 0; 캐시에 받은 객체만 남을 수 있다)."""
    first = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta")})
    second = _upstream(tmp_path, {"gamma": _md("gamma")}, name="second")
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", first), ("other", second)))
    cases = [
        (("alpha@src", "nothere@src", "beta@src"), "nothere"),  # no such skill directory in the source
        (("alpha@src", "gamma@other"), f"file://{second}"),  # the second source cannot be fetched
    ]
    for subjects, named in cases:
        if named.startswith("file://"):
            second.rename(tmp_path / "gone")
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", "work"), 2)
        assert refused["errors"] and any(named in e["message"] for e in refused["errors"]), refused["errors"]
        assert _everything(rp) == before, subjects
        assert not _copy(rp, "alpha").exists() and not _record(rp).exists()
        assert all(line["state"] != "intent" or line["op"] != "add" for line in _journal(rp))


def test_bundle_add_of_paths_is_all_or_nothing(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B1(규칙 1, path 형태: subject 하나라도 오류면 rc 2, staging entry 0·그 밖 쓰기 0; 오류는 그 subject를 말한다)."""
    rp = _repo(af_bin, tmp_path, "r")
    good = _place(rp, "good", _md("good"), tier="local-skills")
    bad = _place(rp, "Bad_Name", "# bad\n", tier="local-skills")
    for subjects, code, named in [((good, bad), "V28", "Bad_Name"),
                                  ((good, ".agent-flow/local-skills/missing"), "V22", "missing")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", "work"), 2)
        assert any(e["code"] == code and named in e["message"] for e in refused["errors"]), refused["errors"]
        assert refused["ops"] == [] and "staged" not in refused
        assert _everything(rp) == before and _staging(rp) == []


def test_bundle_add_from_sources_fetches_each_source_once_and_writes_once(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B2(규칙 2: source마다 fetch 한 번 — 같은 source의 subject 둘도 한 번; `team.yaml`은 한 트랜잭션의 한 step; journal intent·committed 한 쌍)."""
    first = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta")})
    second = _upstream(tmp_path, {"gamma": _md("gamma")}, name="second")
    wrapper, log = sh.git_wrapper(tmp_path)
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", first), ("other", second)),
               install_args=("--toolchain", f"git={wrapper}"))
    calls, lines = len(sh.git_log(log)), len(_journal(rp))
    out = _json(_skill(rp, "add", "beta@src", "gamma@other", "alpha@src", "--node", "work"))
    fetches = [c["argv"] + " " for c in sh.git_log(log)[calls:] if c["sub"] == "fetch"]
    assert [sum(f"file://{u} " in a for a in fetches) for u in (first, second)] == [1, 1], fetches
    assert len(fetches) == 2
    assert sorted(f["source"] for f in out["fetched"]) == ["other", "src"]
    new = _journal(rp)[lines:]
    assert [line["state"] for line in new] == ["intent", "committed"], new
    assert new[0]["op"] == "add" and new[0]["txn"] == new[1]["txn"] == out["journal"]["txn"]
    assert [s["path"] for s in new[0]["steps"]].count(TEAM) == 1
    assert [f["path"] for f in out["files"]] == [TEAM]


def test_bundle_add_of_paths_appends_its_entries_in_one_cas(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B2′(규칙 2, path 형태: entry 전부를 미리 본 digest 하나의 CAS 한 번으로 — 새 entry는 모두 같은 `expected_declaration_digest`, 인자 순서의 seq)."""
    rp = _repo(af_bin, tmp_path, "r")
    first, one, two = (_place(rp, n, _md(n), tier="local-skills") for n in ("first", "one", "two"))
    _json(_skill(rp, "add", first, "--node", "work"))
    out = _json(_skill(rp, "add", two, one, "--node", "work"))
    entries = _staging(rp)
    assert [e["seq"] for e in entries] == [1, 2, 3] and out["staged"] == [2, 3]
    assert [e["name"] for e in entries] == ["first", "two", "one"]
    assert {e["expected_declaration_digest"] for e in entries[1:]} == {out["expected_declaration_digest"]}
    assert entries[0]["expected_declaration_digest"] != out["expected_declaration_digest"]


def test_bundle_add_from_sources_equals_the_single_adds_in_argument_order(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B3(규칙 3: 여러 subject 명령 = 단일 명령을 인자 순서대로 — `team.yaml` 바이트·자료화 사본·기록·노드 집합·다음 `start`의 pin; 이름 순이 아니다)."""
    first = _upstream(tmp_path, {"zeta": _md("zeta"), "alpha": _md("alpha")},
                      extra={"skills/zeta/references/notes.md": "- zeta notes\n"})
    second = _upstream(tmp_path, {"mid": _md("mid")}, name="second")
    sources = (("src", first), ("other", second))
    bundle = _repo(af_bin, tmp_path, "bundle", sources=sources)
    single = _repo(af_bin, tmp_path, "single", sources=sources)
    order = ("zeta@src", "mid@other", "alpha@src")
    _json(_skill(bundle, "add", *order, "--node", "work"))
    for subject in order:
        _json(_skill(single, "add", subject, "--node", "work"))
    assert _team_bytes(bundle) == _team_bytes(single)
    assert "work: [zeta, mid, alpha]" in (bundle.leader / TEAM).read_text("utf-8")
    names = ("zeta", "mid", "alpha")
    assert _settled(bundle, names) == _settled(single, names)
    assert _nodes(bundle) == _nodes(single)
    assert _pin(bundle) == _pin(single)


def test_bundle_add_of_paths_equals_the_single_adds_in_argument_order(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B3(규칙 3, path 형태: staging entry는 `seq`·`ts`·`expected_declaration_digest`를 빼고 같다 — 마지막은 한 CAS의 증거라 다르다(§16.5 2); 노드 집합·다음 `start`의 pin도 같다)."""
    bundle = _repo(af_bin, tmp_path, "bundle")
    single = _repo(af_bin, tmp_path, "single")
    paths = []
    for rp in (bundle, single):
        paths = [_place(rp, n, _md(n), tier=t) for n, t in (("zeta", "local-skills"), ("mid", "project-skills"),
                                                          ("alpha", "local-skills"))]
        sh.commit_all(rp, "placements")
    _json(_skill(bundle, "add", *paths, "--node", "work"))
    for path in paths:
        _json(_skill(single, "add", path, "--node", "work"))

    def entries(rp: bh.Repo) -> list[dict]:
        return [{k: v for k, v in e.items() if k not in ("seq", "ts", "expected_declaration_digest")}
                for e in _staging(rp)]

    assert entries(bundle) == entries(single) and [e["name"] for e in entries(bundle)] == ["zeta", "mid", "alpha"]
    assert _nodes(bundle) == _nodes(single)
    assert _pin(bundle) == _pin(single)


# Single-subject regression pins (rule 4). Masked: the tmp root, the upstream commit, the
# digests of `team.yaml` and of the record (they hold the tmp path), `ts`; and, relation-
# preserving (equal values share a label), the kit-derived `treatment` digests and
# `hook_estimate_bytes` — they follow the kit build, not the skill-change code.

class _Labels:
    def __init__(self) -> None:
        self.seen: dict[tuple[str, str], str] = {}

    def __call__(self, kind: str, value: str) -> str:
        key = (kind, value)
        if key not in self.seen:
            self.seen[key] = f"<{kind}{sum(1 for k in self.seen if k[0] == kind) + 1}>"
        return self.seen[key]


def _mask(text: str, subs: dict[str, str], labels: _Labels) -> str:
    for raw, label in subs.items():
        text = text.replace(raw, label)
    text = re.sub(r'"ts":"\d{4}-\d\d-\d\dT\d\d:\d\d:\d\dZ"', '"ts":"<TS>"', text)
    text = re.sub(r'"treatment":\{"after":"([0-9a-f]{64})","before":"([0-9a-f]{64})"\}',
                  lambda m: f'"treatment":{{"after":"{labels("T", m[1])}","before":"{labels("T", m[2])}"}}', text)
    return re.sub(r'"hook_estimate_bytes":(\d+)', lambda m: f'"hook_estimate_bytes":"{labels("H", m[1])}"', text)


SEC_REVIEW = "---\nname: sec-review\ndescription: security review rules\n---\n# Security review\n\nCheck every input.\n"


def _observe_single_from(af_bin: Path, tmp_path: Path) -> dict:
    upstream = _upstream(tmp_path, {"sec-review": SEC_REVIEW},
                         extra={"skills/sec-review/references/checklist.md": "- inputs\n"})
    commit = lf.git(upstream, "rev-parse", "HEAD")
    rp = _repo(af_bin, tmp_path, "r", sources=(("sec", upstream),))
    team0 = _team_bytes(rp) or b""
    dry = _skill(rp, "add", "sec-review@sec", "--node", "work", "--dry-run")
    real = _skill(rp, "add", "sec-review@sec", "--node", "work")
    team1, record = _team_bytes(rp) or b"", _record(rp).read_bytes()
    subs = {str(tmp_path): "<TMP>", commit: "<COMMIT>", _sha(team0): "<TEAM0>", _sha(team1): "<TEAM1>",
            _sha(record): "<RECORD>"}
    labels = _Labels()
    return {
        "dry": [dry.returncode, _mask(dry.stdout, subs, labels), dry.stderr],
        "real": [real.returncode, _mask(real.stdout, subs, labels), real.stderr],
        "team.yaml": _mask(team1.decode(), subs, labels),
        "copy": {p: b.decode() for p, b in _tree(_copy(rp, "sec-review")).items()},
        "record": _mask(record.decode(), subs, labels),
        "journal": _mask("\n".join(_journal_path(rp).read_text("utf-8").splitlines()[-2:]), subs, labels),
    }


def _observe_single_path(af_bin: Path, tmp_path: Path) -> dict:
    rp = _repo(af_bin, tmp_path, "r")
    path = _place(rp, "mine", "# mine\n\nKeep it short.\n")
    sh.commit_all(rp, "placement")
    dry = _skill(rp, "add", path, "--node", "work", "--dry-run")
    real = _skill(rp, "add", path, "--node", "work")
    subs = {str(tmp_path): "<TMP>"}
    labels = _Labels()
    staging = (rp.common / "agent-flow" / "skills-staging.json").read_text("utf-8")
    return {
        "dry": [dry.returncode, _mask(dry.stdout, subs, labels), dry.stderr],
        "real": [real.returncode, _mask(real.stdout, subs, labels), real.stderr],
        "staging": _mask(staging, subs, labels),
    }


GOLDEN_SINGLE_FROM: dict = {
    'dry': [
        0,
        (
            '{"applies":"preview","change":"skill","composition":"core-stage1@1","dry_run":true'
            ',"errors":[],"fetched":[],"files":[{"after":"<TEAM1>","before":"<TEAM0>","path":".'
            'agent-flow/team.yaml"}],"journal":{"resumed":null,"txn":null},"materialized":[{"di'
            'gest":"377e6a0de7de69a5da99184db00111e0f7c41a8f40a5b583c2be24dd02bddc25","files":2'
            ',"name":"sec-review","path":".agent-flow/team-skills/sec-review","status":"created'
            '"}],"note":"설치 등급 — 활성 run 0일 때만; 다음 `af start`부터 이 pin이 쓰인다","ops":[{"commit":"<C'
            'OMMIT>","digest":"377e6a0de7de69a5da99184db00111e0f7c41a8f40a5b583c2be24dd02bddc25'
            '","name":"sec-review","node":"work","op":"add","path":"skills/sec-review","source"'
            ':"sec"}],"preview":"add: team.yaml 변경 · 사본 1 — preview (네트워크·쓰기 0)","resolved":{"a'
            'fter":{"work":[{"bytes":98,"cause":"attached:team","name":"sec-review","sha256":"4'
            'c0ad4ae0b9018ef0d497242cb195ce3812d7fec0bc1185416f5609d0845b9bb","tier":"team"}]},'
            '"before":{}},"treatment":{"after":"<T1>","before":"<T2>"},"verb":"add","warnings":'
            '[]}\n'
        ),
        '',
    ],
    'real': [
        0,
        (
            '{"applies":"now","change":"skill","composition":"core-stage1@1","dry_run":false,"e'
            'rrors":[],"fetched":[{"commit":"<COMMIT>","kind":"git","source":"sec","url":"file:'
            '//<TMP>/upstream"}],"files":[{"after":"<TEAM1>","before":"<TEAM0>","path":".agent-'
            'flow/team.yaml"}],"journal":{"resumed":null,"txn":2},"materialized":[{"digest":"37'
            '7e6a0de7de69a5da99184db00111e0f7c41a8f40a5b583c2be24dd02bddc25","files":2,"name":"'
            'sec-review","path":".agent-flow/team-skills/sec-review","status":"created"}],"note'
            '":"설치 등급 — 활성 run 0일 때만; 다음 `af start`부터 이 pin이 쓰인다","ops":[{"commit":"<COMMIT>","'
            'digest":"377e6a0de7de69a5da99184db00111e0f7c41a8f40a5b583c2be24dd02bddc25","name":'
            '"sec-review","node":"work","op":"add","path":"skills/sec-review","source":"sec"}],'
            '"preview":"add: team.yaml 변경 · 사본 1 — applied (team.yaml 변경은 commit·PR로 공유)","reso'
            'lved":{"after":{"work":[{"bytes":98,"cause":"attached:team","name":"sec-review","s'
            'ha256":"4c0ad4ae0b9018ef0d497242cb195ce3812d7fec0bc1185416f5609d0845b9bb","tier":"'
            'team"}]},"before":{}},"treatment":{"after":"<T1>","before":"<T2>"},"verb":"add","w'
            'arnings":[]}\n'
        ),
        '',
    ],
    'team.yaml': (
        'schema: 1\n'
        'skill_sources:\n'
        '  - {id: sec, kind: git, url: "file://<TMP>/upstream", ref: main}\n'
        'skills:\n'
        '  - {name: sec-review, source: sec, path: skills/sec-review, commit: <COMMIT>, digest:'
        ' 377e6a0de7de69a5da99184db00111e0f7c41a8f40a5b583c2be24dd02bddc25}\n'
        'attach:\n'
        '  core-stage1@1:\n'
        '    work: [sec-review]\n'
    ),
    'copy': {
        'SKILL.md': (
            '---\n'
            'name: sec-review\n'
            'description: security review rules\n'
            '---\n'
            '# Security review\n'
            '\n'
            'Check every input.\n'
        ),
        'references/checklist.md': '- inputs\n',
    },
    'record': (
        '{\n'
        '  "schema": 1,\n'
        '  "skills": {\n'
        '    "sec-review": {\n'
        '      "commit": "<COMMIT>",\n'
        '      "digest": "377e6a0de7de69a5da99184db00111e0f7c41a8f40a5b583c2be24dd02bddc25",\n'
        '      "files": [\n'
        '        [\n'
        '          "SKILL.md",\n'
        '          "4c0ad4ae0b9018ef0d497242cb195ce3812d7fec0bc1185416f5609d0845b9bb"\n'
        '        ],\n'
        '        [\n'
        '          "references/checklist.md",\n'
        '          "42189800edfb639c60cd17c12d249633ee34c433c43a3a50a886a6bd0c24d288"\n'
        '        ]\n'
        '      ],\n'
        '      "kind": "git",\n'
        '      "path": "skills/sec-review",\n'
        '      "source": "sec",\n'
        '      "url": "file://<TMP>/upstream"\n'
        '    }\n'
        '  }\n'
        '}\n'
    ),
    'journal': (
        '{"by":{"channel":"cli","principal":"human","run":null,"session_id":null},"fetched":[{"'
        'commit":"<COMMIT>","kind":"git","source":"sec","url":"file://<TMP>/upstream"}],"op":"a'
        'dd","resumes":null,"state":"intent","steps":[{"after_digest":"<TEAM1>","before_digest"'
        ':"<TEAM0>","path":".agent-flow/team.yaml"},{"after_digest":"4c0ad4ae0b9018ef0d497242cb'
        '195ce3812d7fec0bc1185416f5609d0845b9bb","before_digest":null,"path":".agent-flow/team-'
        'skills/sec-review/SKILL.md"},{"after_digest":"42189800edfb639c60cd17c12d249633ee34c433'
        'c43a3a50a886a6bd0c24d288","before_digest":null,"path":".agent-flow/team-skills/sec-rev'
        'iew/references/checklist.md"},{"after_digest":"<RECORD>","before_digest":null,"path":"'
        '.git/agent-flow/team-skills.json"}],"ts":"<TS>","txn":2,"warnings":[]}\n'
        '{"state":"committed","ts":"<TS>","txn":2}'
    ),
}


GOLDEN_SINGLE_PATH: dict = {
    'dry': [
        0,
        (
            '{"active_runs":[],"applies":"preview","budget":{"after":{"work":23},"before":{},"p'
            'er_node":131072,"per_skill":32768},"change":"skill","composition":"core-stage1@1",'
            '"dry_run":true,"errors":[],"expected_declaration_digest":"58880e28ebe03e59472912b0'
            'e5bb2965322f5277f16238213146b9c50de44a45","hook_estimate_basis":{"full_delivery_gu'
            'aranteed":false,"kind":"lower_bound","spec":"not_supplied","variable_suffix":"excl'
            'uded"},"note":"진행 중 run의 pin은 불변 — 다음 `af start`부터(staged)","ops":[{"by":"human","'
            'composition":"core-stage1@1","content_digest":"cd11ac613abb434d338409208d5ed9f652b'
            '147a4298f6d425eff410157d5ca37","name":"mine","node":"work","op":"add","path":".age'
            'nt-flow/project-skills/mine","scope":"local","ts":"<TS>"}],"preview":"work에 mine@c'
            'd11ac61(project, 23 B) 추가 — 다음 run부터; preview","render_preview":{"after":{"plan":{'
            '"form":"inline","hook_estimate_bytes":"<H1>"},"review":{"form":"inline","hook_esti'
            'mate_bytes":null},"work":{"form":"inline","hook_estimate_bytes":"<H2>"}},"before":'
            '{"plan":{"form":"inline","hook_estimate_bytes":"<H1>"},"review":{"form":"inline","'
            'hook_estimate_bytes":null},"work":{"form":"inline","hook_estimate_bytes":"<H3>"}}}'
            ',"resolved":{"after":{"work":[{"bytes":23,"cause":"attached:local","name":"mine","'
            'sha256":"cd11ac613abb434d338409208d5ed9f652b147a4298f6d425eff410157d5ca37","tier":'
            '"project"}]},"before":{}},"treatment":{"after":"<T1>","before":"<T2>"},"verb":"add'
            '","warnings":[]}\n'
        ),
        '',
    ],
    'real': [
        0,
        (
            '{"active_runs":[],"applies":"staged","budget":{"after":{"work":23},"before":{},"pe'
            'r_node":131072,"per_skill":32768},"change":"skill","composition":"core-stage1@1","'
            'dry_run":false,"errors":[],"expected_declaration_digest":"58880e28ebe03e59472912b0'
            'e5bb2965322f5277f16238213146b9c50de44a45","hook_estimate_basis":{"full_delivery_gu'
            'aranteed":false,"kind":"lower_bound","spec":"not_supplied","variable_suffix":"excl'
            'uded"},"note":"진행 중 run의 pin은 불변 — 다음 `af start`부터(staged)","ops":[{"by":"human","'
            'composition":"core-stage1@1","content_digest":"cd11ac613abb434d338409208d5ed9f652b'
            '147a4298f6d425eff410157d5ca37","name":"mine","node":"work","op":"add","path":".age'
            'nt-flow/project-skills/mine","scope":"local","ts":"<TS>"}],"preview":"work에 mine@c'
            'd11ac61(project, 23 B) 추가 — 다음 run부터; staged","render_preview":{"after":{"plan":{"'
            'form":"inline","hook_estimate_bytes":"<H1>"},"review":{"form":"inline","hook_estim'
            'ate_bytes":null},"work":{"form":"inline","hook_estimate_bytes":"<H2>"}},"before":{'
            '"plan":{"form":"inline","hook_estimate_bytes":"<H1>"},"review":{"form":"inline","h'
            'ook_estimate_bytes":null},"work":{"form":"inline","hook_estimate_bytes":"<H3>"}}},'
            '"resolved":{"after":{"work":[{"bytes":23,"cause":"attached:local","name":"mine","s'
            'ha256":"cd11ac613abb434d338409208d5ed9f652b147a4298f6d425eff410157d5ca37","tier":"'
            'project"}]},"before":{}},"staged":[1],"treatment":{"after":"<T1>","before":"<T2>"}'
            ',"verb":"add","warnings":[]}\n'
        ),
        '',
    ],
    'staging': (
        '{"entries":[{"by":"human","composition":"core-stage1@1","content_digest":"cd11ac613abb'
        '434d338409208d5ed9f652b147a4298f6d425eff410157d5ca37","expected_declaration_digest":"5'
        '8880e28ebe03e59472912b0e5bb2965322f5277f16238213146b9c50de44a45","name":"mine","node":'
        '"work","op":"add","path":".agent-flow/project-skills/mine","scope":"local","seq":1,"ts'
        '":"<TS>"}],"schema":1}\n'
    ),
}


def test_single_subject_add_from_a_source_is_unchanged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B4(규칙 4: 단일 subject `add <name>@<source>`는 stdout 바이트(가림 뒤)·`team.yaml`·사본·기록·journal이 그대로 — 세 경고가 걸리지 않는 경우)."""
    assert _observe_single_from(af_bin, tmp_path) == GOLDEN_SINGLE_FROM


def test_single_subject_add_of_a_path_is_unchanged(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B4(규칙 4: 단일 subject `add <path>`는 stdout 바이트(가림 뒤)·staging 파일이 그대로 — 세 경고가 걸리지 않는 경우)."""
    assert _observe_single_path(af_bin, tmp_path) == GOLDEN_SINGLE_PATH


def test_bundle_add_refuses_mixed_forms_as_usage(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B5a(규칙 5: 두 형태를 섞으면 순서와 무관하게 rc 2 usage·쓰기 0 — 거부 이유는 섞음이지 개수가 아니다: 한 형태의 여러 subject는 받는다)."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta")})
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),))
    one, two = _place(rp, "one", _md("one")), _place(rp, "two", _md("two"))
    sh.commit_all(rp, "placements")
    before = _everything(rp)
    for subjects in [("alpha@src", one), (one, "alpha@src"), (one, "beta@src", two)]:
        _usage(_skill(rp, "add", *subjects, "--node", "work"))
        assert _everything(rp) == before, subjects
    _json(_skill(rp, "add", "alpha@src", "beta@src", "--node", "work"))
    _json(_skill(rp, "add", one, two, "--node", "work"))


def test_bundle_add_refuses_path_option_with_several_sources_as_usage(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B5b(규칙 5: `--path <dir>`은 `name@source` 하나의 디렉터리만 정한다 — 둘 이상과 함께면 rc 2 usage·쓰기 0; 하나와는 그대로, `--path` 없는 여러 subject는 받는다)."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta")})
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),))
    before = _everything(rp)
    for args in [("alpha@src", "beta@src", "--path", "skills/alpha"),
                 ("alpha@src", "beta@src", "--node", "work", "--path", "skills/alpha", "--dry-run")]:
        _usage(_skill(rp, "add", *args))
        assert _everything(rp) == before, args
    assert _json(_skill(rp, "add", "alpha@src", "--path", "skills/alpha", "--dry-run"))["errors"] == []
    assert _json(_skill(rp, "add", "alpha@src", "beta@src", "--dry-run"))["errors"] == []


def test_bundle_add_refuses_the_same_subject_twice_as_usage(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B5c(규칙 5: 같은 subject(같은 스킬 이름 — `name@source`의 이름, path의 마지막 구성요소)가 두 번이면 rc 2 usage·쓰기 0; 다른 이름 둘은 받는다)."""
    first = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta")})
    second = _upstream(tmp_path, {"alpha": _md("alpha")}, name="second")
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", first), ("other", second)))
    one = _place(rp, "one", _md("one"))
    also_one = _place(rp, "one", _md("one"), tier="local-skills")
    sh.commit_all(rp, "placements")
    before = _everything(rp)
    for subjects in [("alpha@src", "alpha@src"), ("alpha@src", "alpha@other"), (one, one), (one, also_one)]:
        _usage(_skill(rp, "add", *subjects, "--node", "work"))
        assert _everything(rp) == before, subjects
    assert _json(_skill(rp, "add", "alpha@src", "beta@src", "--dry-run"))["errors"] == []


def test_bundle_add_refuses_the_whole_command_when_a_subject_is_already_there(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B6a(규칙 6: 이미 선언된 이름 V28(`name@source`) · 그 노드에 이미 붙은 이름 V25(path)이면 명령 전체 rc 2·쓰기 0, 오류는 그 subject만 말한다)."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta"), "dup": _md("dup")})
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),))
    _json(_skill(rp, "add", "dup@src", "--node", "work"))
    old, new = (_place(rp, n, _md(n), tier="local-skills") for n in ("old", "new"))
    _json(_skill(rp, "add", old, "--node", "plan"))
    sh.commit_all(rp, "declared")
    for subjects, node, code, named in [(("alpha@src", "dup@src", "beta@src"), "work", "V28", "dup"),
                                        ((new, old), "plan", "V25", "old")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", node), 2)
        assert _codes(refused["errors"]) == [code] and f'"{named}"' in refused["errors"][0]["message"], refused
        assert _everything(rp) == before, subjects


def test_a_missing_composition_is_refused_with_one_v25_whatever_the_number_of_subjects(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B4·B8(단일 subject 출력 불변 · subject마다 오류 하나): `--node`에 없는 `--composition`은 V25 하나 — `add_from`이 이미 낸 것을 `finish`의 해석이 다시 내지 않는다; rc 2·쓰기 0."""
    upstream = _upstream(tmp_path, {"aa": _md("aa"), "bb": _md("bb")})
    rp = _repo(af_bin, tmp_path, "r", sources=(("s", upstream),))
    for subjects in [("aa@s",), ("aa@s", "bb@s")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", "work", "--composition", "core-stage1@99"), 2)
        assert _codes(refused["errors"]) == ["V25"], (subjects, refused["errors"])
        assert 'no composition "core-stage1@99"' in refused["errors"][0]["message"], refused
        assert _everything(rp) == before, subjects


def test_bundle_add_refuses_the_whole_command_when_a_subject_shadows_a_team_declaration(af_bin: Path,
                                                                                        tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B6b(규칙 6 · r1 §2.1 D-S1: 팀 선언 이름을 local 사본이 가리면 V23 — 어느 subject든 명령 전체 rc 2·쓰기 0, 오류는 그 subject를 말한다)."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "house-rules": _md("house-rules")})
    team = "schema: 1\nskills:\n  - {name: tr, source: repo, path: .agent-flow/project-skills/tr}\n"
    rp = sh.setup(af_bin, tmp_path / "r")
    _place(rp, "tr", _md("tr"))
    sh.team(rp, team)
    _json(_skill(rp, "source", "add", "src", "--kind", "git", "--url", f"file://{upstream}", "--ref", "main"))
    _place(rp, "house-rules", "# local house rules\n", tier="local-skills")
    ok, shadow = _place(rp, "ok", _md("ok"), tier="local-skills"), _place(rp, "tr", "# local tr\n", tier="local-skills")
    sh.commit_all(rp, "placements")
    for subjects, named in [(("alpha@src", "house-rules@src"), "house-rules"), ((ok, shadow), "tr")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", "work"), 2)
        assert _codes(refused["errors"]) == ["V23"] and f'"{named}"' in refused["errors"][0]["message"], refused
        assert _everything(rp) == before, subjects


def test_bundle_add_refuses_the_whole_command_when_a_subject_overflows_per_skill(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B6c(규칙 6 · r1 §8.1 V24: subject 하나의 주입 바이트가 per_skill을 넘으면 명령 전체 rc 2·쓰기 0, 오류는 그 subject를 말한다)."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "big": _md("big", size=500)})
    rp = _repo(af_bin, tmp_path, "r", team=SMALL, sources=(("src", upstream),))
    small = _place(rp, "small", _md("small"), tier="local-skills")
    large = _place(rp, "large", _md("large", size=500), tier="local-skills")
    sh.commit_all(rp, "placements")
    for subjects, named in [(("alpha@src", "big@src"), "big"), ((small, large), "large")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", "work"), 2)
        assert _codes(refused["errors"]) == ["V24"] and f'"{named}"' in refused["errors"][0]["message"], refused
        assert "per_skill" in refused["errors"][0]["message"]
        assert _everything(rp) == before, subjects


def test_bundle_add_warns_per_subject_and_judges_per_node_once_on_the_final_set(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B7(규칙 7: W-S2·W-S8은 subject마다, V24 per_node는 노드마다 한 번 끝 집합에서 — 셋째 subject에서 넘고 넷째가 더해도 하나(880 B); 같은 명령의 다른 subject가 채운 frontmatter `requires`는 경고가 아니다)."""
    upstream = _upstream(tmp_path, {
        "needs-x": _md("needs-x", requires=("helper-x",), size=220),
        "agent-flow": _md("agent-flow", size=220),
        "needs-z": _md("needs-z", requires=("needs-x",), size=220),
        "plain": _md("plain", size=220),
    })
    rp = _repo(af_bin, tmp_path, "r", team=SMALL, sources=(("src", upstream),))
    out = _json(_skill(rp, "add", "needs-z@src", "agent-flow@src", "needs-x@src", "plain@src", "--node", "work"))
    assert sorted(_codes(out["warnings"])) == ["V24", "W-S2", "W-S8"], out["warnings"]
    [per_node] = _msgs(out, "V24")
    assert '"work"' in per_node and "880 bytes" in per_node, per_node
    [w_s8] = _msgs(out, "W-S8")
    assert '"needs-x"' in w_s8 and "helper-x" in w_s8
    assert HIDES_KIT.match(_msgs(out, "W-S2")[0])
    paths = [_place(rp, "p-one", _md("p-one", requires=("helper-p",), size=220)),
             _place(rp, "p-two", _md("p-two", requires=("helper-q",), size=220)),
             _place(rp, "p-three", _md("p-three", requires=("p-one",), size=220)),
             _place(rp, "p-four", _md("p-four", size=220))]
    sh.commit_all(rp, "placements")
    staged = _json(_skill(rp, "add", *paths, "--node", "plan"))
    assert sorted(_codes(staged["warnings"])) == ["V24", "W-S8", "W-S8"], staged["warnings"]
    per_subject = _msgs(staged, "W-S8")
    for name, missing in (("p-one", "helper-p"), ("p-two", "helper-q")):
        assert sum(f'"{name}"' in m and missing in m for m in per_subject) == 1, (name, per_subject)
    assert not any('"p-three"' in m for m in per_subject)
    [plan] = _msgs(staged, "V24")
    assert '"plan"' in plan and "880 bytes" in plan, plan


def test_bundle_add_reports_one_skill_change_line_in_the_single_subject_shape(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B8(규칙 8: 한 줄 `SkillChange`, 단일 subject와 같은 키 — `ops[]`는 subject마다 인자 순서, `fetched[]`는 받은 source마다, `materialized[]`는 subject마다, `files[]`는 `team.yaml` 하나, `journal.txn` 하나; path 형태는 `ops[]`·`staged[]`가 subject마다, `preview`가 모든 subject를 말한다)."""
    first = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta"), "solo": _md("solo")})
    second = _upstream(tmp_path, {"gamma": _md("gamma")}, name="second")
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", first), ("other", second)))
    one, two, alone = (_place(rp, n, _md(n), tier="local-skills") for n in ("one", "two", "alone"))
    sh.commit_all(rp, "placements")
    single = _json(_skill(rp, "add", "solo@src", "--node", "plan", "--dry-run"))
    out = _json(_skill(rp, "add", "beta@src", "gamma@other", "alpha@src", "--node", "work"))
    assert set(out) == set(single) and out["verb"] == "add" and out["applies"] == "now"
    assert [(o["op"], o["name"], o["source"], o["node"]) for o in out["ops"]] == [
        ("add", "beta", "src", "work"), ("add", "gamma", "other", "work"), ("add", "alpha", "src", "work")]
    assert all(set(o) == set(single["ops"][0]) for o in out["ops"])
    assert sorted(f["source"] for f in out["fetched"]) == ["other", "src"]
    assert sorted((m["name"], m["status"]) for m in out["materialized"]) == [
        ("alpha", "created"), ("beta", "created"), ("gamma", "created")]
    assert [f["path"] for f in out["files"]] == [TEAM] and isinstance(out["journal"]["txn"], int)
    single = _json(_skill(rp, "add", alone, "--node", "plan", "--dry-run"))
    staged = _json(_skill(rp, "add", two, one, "--node", "review"))
    assert set(staged) == set(single) | {"staged"} and staged["verb"] == "add"
    assert [o["name"] for o in staged["ops"]] == ["two", "one"]
    assert all(set(o) == set(single["ops"][0]) for o in staged["ops"])
    assert len(staged["staged"]) == 2
    assert "two" in staged["preview"] and "one" in staged["preview"], staged["preview"]


def _kill_after_team_yaml(rp: bh.Repo, before: dict) -> int:
    """Leave the files as a process killed right after the first step of its last transaction (`team.yaml`)
    would: the later steps undone from `before`, empty copy directories gone, no end line. Returns the txn."""
    path = _journal_path(rp)
    lines = path.read_text("utf-8").splitlines()
    intent, end = json.loads(lines[-2]), json.loads(lines[-1])
    assert intent["state"] == "intent" and end["state"] == "committed" and end["txn"] == intent["txn"]
    assert intent["steps"][0]["path"] == TEAM, intent["steps"]
    for step in intent["steps"][1:]:
        target = rp.leader / step["path"]
        old = before.get(step["path"])
        if old is None:
            target.unlink()
        else:
            target.write_bytes(old[1])
    copies = rp.leader / ".agent-flow" / "team-skills"
    for directory in sorted((p for p in copies.rglob("*") if p.is_dir()), key=lambda p: -len(p.parts)):
        if not any(directory.iterdir()):
            directory.rmdir()
    path.write_text("\n".join(lines[:-1]) + "\n", encoding="utf-8")
    return intent["txn"]


def test_a_bundle_add_killed_after_team_yaml_recovers_like_a_single_add(af_bin: Path, tmp_path: Path):
    """원장 #223 — 유지(post-crash 복구는 소유 기록으로) · #157 — 유지 — 설계 skill-sources §16 B9(규칙 9: 트랜잭션은 `team.yaml` → 사본 → 기록 순이라 끊기는 자리는 `team.yaml` 뒤다; 거기서 죽은 여러 subject `add`는 죽은 단일 `add`와 같은 상태 — `check` rc 2 "skills out of sync"가 subject마다, 같은 `add` 재실행은 V28·쓰기 0·`journal.resumed`, `af skill sync`가 열린 txn을 이어 받아 끊기지 않은 실행의 끝 상태로; 사람이 runtime root를 고치는 단계 0, INV-9). fault-injection hook이 없어(`txn::NO_ROLLBACK`은 cfg(test)) journal 자신의 intent `steps`로 그 상태를 만든다."""
    upstream = _upstream(tmp_path, {"zeta": _md("zeta"), "alpha": _md("alpha")},
                         extra={"skills/zeta/references/notes.md": "- zeta notes\n"})
    single = _repo(af_bin, tmp_path, "single", sources=(("src", upstream),))
    bundle = _repo(af_bin, tmp_path, "bundle", sources=(("src", upstream),))
    _json(_skill(single, "add", "zeta@src", "--node", "work"))
    names = ("zeta", "alpha")
    ends = {}
    for label, rp, subjects in (("single", single, ("alpha@src",)), ("bundle", bundle, ("zeta@src", "alpha@src"))):
        before = ih.tree_state(rp.leader)
        _json(_skill(rp, "add", *subjects, "--node", "work"))
        settled = _settled(rp, names)
        txn = _kill_after_team_yaml(rp, before)
        killed = [s.split("@")[0] for s in subjects]
        checked = _json(_skill(rp, "check"), 2)
        for name in killed:
            assert any(f'"{name}"' in e["message"] and "skills out of sync" in e["message"]
                       for e in checked["errors"]), (label, checked["errors"])
        frozen = _everything(rp)
        again = _json(_skill(rp, "add", *subjects, "--node", "work"), 2)
        assert set(_codes(again["errors"])) == {"V28"}, (label, again["errors"])
        assert all(any(f'"{n}"' in e["message"] for e in again["errors"]) for n in killed), label
        assert again["journal"]["resumed"] == txn and _everything(rp) == frozen, label
        synced = _json(_skill(rp, "sync"))
        assert synced["journal"]["resumed"] == txn, label
        assert sorted(m["name"] for m in synced["materialized"] if m["status"] == "created") == sorted(killed)
        assert _settled(rp, names) == settled, label
        assert _journal(rp)[-1]["state"] == "committed"
        ends[label] = settled
    assert ends["bundle"] == ends["single"]


def test_bundle_add_dry_run_writes_nothing_and_previews_the_real_change(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 skill-sources §16 B10(`--dry-run`: 캐시만 읽고 fetch 0·쓰기 0(캐시 포함), 미리보기는 실제 실행과 같은 `ops`·`materialized`·`resolved`·`treatment`·`files`; path 형태는 staging 쓰기 0, `ops`는 `ts`만 다르다)."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "beta": _md("beta")})
    wrapper, log = sh.git_wrapper(tmp_path)
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),), install_args=("--toolchain", f"git={wrapper}"))
    one, two = (_place(rp, n, _md(n), tier="local-skills") for n in ("one", "two"))
    sh.commit_all(rp, "placements")
    full = ih.tree_state(rp.tmp)
    calls = len(sh.git_log(log))
    dry = _json(_skill(rp, "add", "beta@src", "alpha@src", "--node", "work", "--dry-run"))
    assert [c for c in sh.git_log(log)[calls:] if c["sub"] == "fetch"] == []
    assert ih.tree_state(rp.tmp) == full
    assert dry["applies"] == "preview" and dry["fetched"] == [] and dry["journal"]["txn"] is None
    real = _json(_skill(rp, "add", "beta@src", "alpha@src", "--node", "work"))
    for key in ("composition", "ops", "materialized", "resolved", "treatment", "files", "warnings", "errors"):
        assert dry[key] == real[key], key
    dry = _json(_skill(rp, "add", two, one, "--node", "plan", "--dry-run"))
    assert _staging(rp) == [] and "staged" not in dry
    real = _json(_skill(rp, "add", two, one, "--node", "plan"))

    def ops(out: dict) -> list[dict]:
        return [{k: v for k, v in o.items() if k != "ts"} for o in out["ops"]]

    assert ops(dry) == ops(real) and [o["name"] for o in ops(real)] == ["two", "one"]
    assert dry["resolved"] == real["resolved"] and dry["treatment"] == real["treatment"]
