"""Guards for U23-a reserved key `af-judge-rules.json` isolation and export integrity."""

from __future__ import annotations

import hashlib
import json
import tarfile
from pathlib import Path

import boundary_helpers as bh
import guard_index
import start_helpers as sh

RESERVED_KEY = "af-judge-rules.json"
REPO_ROOT = Path(__file__).resolve().parent.parent


def test_graph_prompts_consumers_match_fixed_enumeration():
    """원장 해당 없음 — #149 U23-a 조건 2(정적 소비처 guard): `crates/`의 `.prompts` 소비처는 열거된 목록 밖 새 순회·조회가 없다."""
    assert guard_index.unexpected_graph_prompts_consumers() == []


def test_composition_prompt_ref_rejects_reserved_key(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U23-a 조건 1(lint RED): composition의 `prompt_ref`가 예약 키 `af-judge-rules.json`이면 거부된다."""
    src = (REPO_ROOT / "assets" / "compositions" / "core-stage1" / "1.yaml").read_text(encoding="utf-8")
    assert "prompts/work.md" in src
    bad = sh.write(tmp_path / "bad-comp.yaml", src.replace("prompts/work.md", RESERVED_KEY))
    proc = sh.af(bh.Repo(tmp=tmp_path, home=tmp_path, leader=tmp_path, af_bin=af_bin),
                 "decl", "check", "composition", str(bad), binary=af_bin)
    assert proc.returncode == 2, proc.stdout + proc.stderr
    assert RESERVED_KEY in (proc.stdout + proc.stderr)


def test_reserved_key_excluded_from_render_treatment_and_included_in_export(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 U23-a 조건 5 + treatment 불변: 예약 키는 render·treatment·`render.emitted`에 섞이지 않고, export tar에 원장 pin과 같은 sha256으로 포함되며 `replay --export`가 reproduced다."""
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": "pass\n"})
    spec = sh.spec_file(rp)
    body, _ = sh.ok_start(rp, "--spec", str(spec))
    run = body["run"]
    ws = sh.ws_of(body)
    bundle_pinned = sh.one(rp, run, "bundle.pinned")
    prompts = bundle_pinned["graph"]["prompts"]
    assert RESERVED_KEY in prompts
    pinned_sha = prompts[RESERVED_KEY]

    bundle_file = rp.common / "agent-flow" / "runs" / run / "bundle" / RESERVED_KEY
    assert bundle_file.is_file()
    raw = bundle_file.read_bytes()
    assert hashlib.sha256(raw).hexdigest() == pinned_sha
    parsed = json.loads(raw)
    assert parsed["version"] == 1 and len(parsed["digest"]) == 64

    skill_check = sh.af(rp, "skill", "check")
    assert skill_check.returncode == 0, skill_check.stdout + skill_check.stderr
    check_doc = json.loads(skill_check.stdout)
    treatments = check_doc.get("treatments") or {}
    if "core-stage1@1" in treatments:
        assert treatments["core-stage1@1"] == bundle_pinned["graph"]["treatment_digest"]

    cont = sh.cont(rp, run)
    assert cont.returncode == 0, cont.stdout + cont.stderr
    emitted = sh.of_type(rp, run, "render.emitted")
    assert emitted
    for rec in emitted:
        pref = rec["payload"]["prompt_ref"]
        assert pref["ref"] != RESERVED_KEY
        assert pref["sha256"] != pinned_sha
        render_rel = rec["payload"]["render_ref"]["path"]
        render_body = (rp.common / "agent-flow" / render_rel).read_text(encoding="utf-8")
        assert parsed["digest"] not in render_body

    out_tar = tmp_path / "run-export.tar"
    exp = sh.af(rp, "export", "--run", run, "--out", str(out_tar))
    assert exp.returncode == 0, exp.stdout + exp.stderr
    with tarfile.open(out_tar, "r") as tf:
        members = {m.name: m for m in tf.getmembers()}
        target_name = next((n for n in members if n.endswith(f"bundle/{RESERVED_KEY}")), None)
        assert target_name is not None, sorted(members)
        data = tf.extractfile(members[target_name]).read()
        assert hashlib.sha256(data).hexdigest() == pinned_sha

    rep = sh.af(rp, "replay", "--export", str(out_tar))
    assert rep.returncode == 0, rep.stdout + rep.stderr
    assert json.loads(rep.stdout)["verdict"] == "reproduced"
