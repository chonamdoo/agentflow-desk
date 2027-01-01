"""Review follow-ups of `af skill add` with several subjects (design proposal skill-sources §16.3, 2026-11-13).

* A refused command reports every error it finds: a subject's own error does
  not hide the end-set errors (V24 per_skill, V23) of the subjects that did
  resolve; still rc 2 and zero writes.
* A refused command is one shape in both forms: `ops: []`, and no
  after-state warnings (W-S8, after-minus-before) for a state never written.
* W-S8 reads an unindented block list (valid YAML) and names a missing skill
  once however often the list repeats it.

Fixtures are local (git upstreams over `file://`); no network, no model.
"""

from __future__ import annotations

from pathlib import Path

import start_helpers as sh
from test_skill_bundle_add import (SMALL, _codes, _everything, _json, _md, _msgs, _place, _repo, _skill,
                                   _upstream)


def test_a_subjects_own_error_does_not_hide_the_end_set_errors_of_the_others(af_bin: Path, tmp_path: Path):
    """설계 skill-sources §16.3(오류는 subject마다 하나씩 모은다 — 첫 오류에서 멈추지 않는다): 없는 subject(V22 · 받을 수 없는 이름)가 있어도 풀린 subject의 끝 집합 오류(V24 per_skill)를 함께 말한다; rc 2·쓰기 0."""
    upstream = _upstream(tmp_path, {"alpha": _md("alpha"), "big": _md("big", size=500)})
    rp = _repo(af_bin, tmp_path, "r", team=SMALL, sources=(("src", upstream),))
    large = _place(rp, "large", _md("large", size=500), tier="local-skills")
    sh.commit_all(rp, "placements")
    for subjects, missing in [((".agent-flow/local-skills/missing-dir", large), "missing-dir"),
                              (("nosuch@src", "big@src"), "nosuch")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", *subjects, "--node", "plan"), 2)
        messages = [e["message"] for e in refused["errors"]]
        assert any(missing in m for m in messages), refused["errors"]
        [over] = [e for e in refused["errors"] if e["code"] == "V24"]
        assert "per_skill" in over["message"] and ('"large"' in over["message"] or '"big"' in over["message"])
        assert _everything(rp) == before, subjects


def test_a_refused_command_has_no_ops_and_no_after_state_warnings(af_bin: Path, tmp_path: Path):
    """설계 skill-sources §16.3·B1(거부된 명령 = `ops: []`, 쓰이지 않을 상태의 W-S8·after−before 경고는 내지 않는다; 오류는 그대로) — 두 형태가 같은 모양."""
    upstream = _upstream(tmp_path, {"needs-x": _md("needs-x", requires=("x",))})
    rp = _repo(af_bin, tmp_path, "r", sources=(("src", upstream),))
    needs = _place(rp, "needs-y", _md("needs-y", requires=("y",)), tier="local-skills")
    sh.commit_all(rp, "placements")
    refused = _json(_skill(rp, "add", "needs-x@src", "nosuch@src", "--node", "work"), 2)
    assert refused["errors"] and refused["ops"] == [] and _msgs(refused, "W-S8") == [], refused
    refused = _json(_skill(rp, "add", needs, ".agent-flow/local-skills/missing", "--node", "work"), 2)
    assert _codes(refused["errors"]) == ["V22"] and refused["ops"] == [], refused
    assert refused["warnings"] == [], refused["warnings"]


def test_w_s8_reads_an_unindented_block_list_and_names_a_skill_once(af_bin: Path, tmp_path: Path):
    """설계 skill-sources §16.3 A2(W-S8: frontmatter `requires`의 flow·블록 목록; 블록 목록은 들여쓰기 없이도 유효한 YAML): `- a` 줄이 키와 같은 열이어도 경고하고, 같은 이름이 되풀이돼도 메시지에 한 번만 나온다."""
    rp = _repo(af_bin, tmp_path, "r")
    flat = _place(rp, "flat", "---\nname: flat\ndescription: flat rules\nrequires:\n- helper-a\n- helper-b\n---\n# flat\n",
                  tier="local-skills")
    twice = _place(rp, "twice", _md("twice", requires=("helper-a", "helper-a")), tier="local-skills")
    sh.commit_all(rp, "placements")
    [warning] = _msgs(_json(_skill(rp, "add", flat, "--node", "work")), "W-S8")
    assert "helper-a" in warning and "helper-b" in warning, warning
    [warning] = _msgs(_json(_skill(rp, "add", twice, "--node", "plan")), "W-S8")
    assert warning.count("helper-a") == 1, warning
