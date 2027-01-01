"""Index-form skills (design §32.x `feat/1b-skill-index`, agentFlow#102 3번).

A node whose attached skills inject more than the kit inline bound renders
an index of the pinned skill directory copies instead of their bodies; the
paths stay in the variable suffix; a host `Read` of a pinned file is a
`skill.read` observation (never a completion proof or a `next()` input)."""

from __future__ import annotations

import hashlib
import json
import shutil
from pathlib import Path

import pytest

import boundary_helpers as bh
import start_helpers as sh

INLINE_MAX = 4096
HOOK_CAP = 10_000


def _sha(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def _skill(rp, name: str, body: str, *, manifest: str | None = None, files: dict | None = None) -> Path:
    d = rp.leader / ".agent-flow" / "local-skills" / name
    d.mkdir(parents=True, exist_ok=True)
    (d / "SKILL.md").write_text(body, encoding="utf-8")
    for rel, text in (files or {}).items():
        (d / rel).parent.mkdir(parents=True, exist_ok=True)
        (d / rel).write_text(text, encoding="utf-8")
    if manifest is not None:
        (d / "manifest.yaml").write_text(manifest, encoding="utf-8")
    return d


def _declare(rp, names: list[str], node: str = "work") -> None:
    text = "skills:\n" + "".join(
        f"  - name: {n}\n    source: path\n    path: .agent-flow/local-skills/{n}\n" for n in names)
    text += f"attach:\n  core-stage1@1:\n    {node}: [" + ", ".join(names) + "]\n"
    sh.write(rp.leader / ".agent-flow" / "skills.local.yaml", text)


def _bundle(rp, run: str) -> Path:
    return rp.common / "agent-flow" / "runs" / run / "bundle"


def _owner_render(rp, run: str, ws: Path) -> str:
    plain = sh.af(rp, "continue", "--run", run, cwd=ws)
    owner = sh.bind_output(rp, plain, f"af continue --run {run}", ws, "sess-owner")
    assert owner.returncode == 0, owner.stderr
    return json.loads(owner.stdout)["hookSpecificOutput"]["additionalContext"]


def _body(tag: str, size: int) -> str:
    line = f"{tag} rule line for the index form\n"
    return f"# {tag}\n" + line * (size // len(line))


def test_a_node_over_the_inline_bound_renders_an_index_of_its_pinned_skill_directory(af_bin: Path, tmp_path: Path):
    """원장 #223 — 변경(index 노드의 `inject`는 필수 읽기 목록으로 전달) / #224 — 유지(사본 변조는 다른 정의로 대체하지 않는다) — 설계 §32.x `feat/1b-skill-index`: 주입 바이트 합이 4096 B를 넘는 노드는 `skills_form{work: index}`로 pin되고, SKILL.md·inject·동반 파일이 `bundle/skills/<name>/<path>`로 상대 배치 그대로 복사·pin되며(심볼릭 링크·manifest.yaml 제외, `W-SKILL-FILES`), P3에는 본문 대신 index 블록이, S6에는 실제 사본을 가리키는 경로가 들어간다; 동반 파일 사본 변조는 `bundle_invalid`."""
    rp = sh.setup(af_bin, tmp_path)
    body = _body("BIGBODY", 6000)
    rules, guide = "# rules\nINJECT-RULE\n", "# guide\nGUIDE-TEXT\n"
    d = _skill(rp, "big", body, manifest="name: big\ninject: [SKILL.md, rules.md]\n",
               files={"rules.md": rules, "references/guide.md": guide})
    (d / "references" / "elsewhere.md").symlink_to(d / "rules.md")
    _declare(rp, ["big"])
    out, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = out["run"], sh.ws_of(out)
    pinned = sh.one(rp, run, "bundle.pinned")
    assert pinned["skills_form"] == {"work": "index"}
    assert pinned["skills"]["big"]["files"] == [
        {"path": "references/guide.md", "sha256": _sha(guide), "bytes": len(guide.encode())}]
    assert pinned["skills"]["big"]["skipped"] == [{"path": "references/elsewhere.md", "reason": "symlink"}]
    assert "W-SKILL-FILES" in [b["code"] for b in out["banners"]]
    tree = _bundle(rp, run) / "skills" / "big"
    assert (tree / "SKILL.md").read_text() == body
    assert (tree / "rules.md").read_text() == rules
    assert (tree / "references" / "guide.md").read_text() == guide
    assert not (tree / "manifest.yaml").exists()
    sh.to_work(rp, run, ws=ws)
    context = _owner_render(rp, run, ws)
    assert f"<<<skill-index big {_sha(body)[:12]} {len(body.encode())}>>>" in context
    assert f"inject rules.md {len(rules.encode())}\n" in context
    assert f"file references/guide.md {len(guide.encode())}\n" in context
    assert "BIGBODY rule line" not in context and "INJECT-RULE" not in context
    line = next(x for x in context.splitlines() if x.startswith("skill files: "))
    base = Path(line[len("skill files: "):].rstrip("/"))
    assert "read big/SKILL.md big/rules.md" in context
    assert (base / "big" / "SKILL.md").read_text() == body
    emitted = [r["payload"] for r in sh.records(rp, run) if r["type"] == "render.emitted"][-1]
    assert emitted["skills"][0]["form"] == "index"
    assert emitted["budget"]["used"] == len(body.encode()) + len(rules.encode())
    (tree / "references" / "guide.md").write_text("tampered\n", encoding="utf-8")
    result = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.report(result)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}


def test_skills_within_the_inline_bound_keep_the_inline_bytes(af_bin: Path, tmp_path: Path):
    """원장 #223 — 유지 — 설계 §32.x `feat/1b-skill-index`: 주입 바이트 합이 4096 B 이하인 노드는 `skills_form`·`files`·`bundle/skills/` 없이 지금까지와 같은 inline P3를 받는다."""
    rp = sh.setup(af_bin, tmp_path)
    body = _body("SMALLBODY", 3000)
    _skill(rp, "small", body)
    _declare(rp, ["small"])
    out, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = out["run"], sh.ws_of(out)
    pinned = sh.one(rp, run, "bundle.pinned")
    assert "skills_form" not in pinned and "files" not in pinned["skills"]["small"]
    assert not (_bundle(rp, run) / "skills").exists()
    sh.to_work(rp, run, ws=ws)
    context = _owner_render(rp, run, ws)
    assert body in context and "<<<skill-index" not in context


def test_a_baseline_sized_skill_set_starts_at_the_default_budget_and_fits_the_hook(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-index`(기준선 A 수용 조건 1·2): 12개 × 8 KB(≈96 KB) 스킬을 붙여도 기본 예산(8000 est_tokens)에서 `start`가 V27로 거부하지 않고, 1단계 Claude bind 출력이 hook 상한(10,000 B) 안의 전체 render(`scope: full`)이며 12개 index 블록을 모두 담는다."""
    rp = sh.setup(af_bin, tmp_path)
    names = [f"skill-{k:02d}" for k in range(12)]
    for n in names:
        _skill(rp, n, _body(n.upper(), 8000))
    _declare(rp, names)
    out, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = out["run"], sh.ws_of(out)
    assert "W-HOOK" not in [b["code"] for b in out["banners"]], out["banners"]
    sh.to_work(rp, run, ws=ws)
    context = _owner_render(rp, run, ws)
    assert len(context.encode()) <= HOOK_CAP, len(context.encode())
    assert all(f"<<<skill-index {n} " in context for n in names)
    sh.af(rp, "continue", "--run", run, cwd=ws)
    [submitted] = [r["payload"] for r in sh.records(rp, run) if r["type"] == "render.submitted"]
    assert submitted["scope"] == "full"


def _status_row(rp, run: str) -> dict:
    result = sh.af(rp, "status")
    return next(r for r in json.loads(result.stdout.splitlines()[0])["runs"] if r["run"] == run)


def _read(rp, ws: Path, path: Path, session: str = "sess-owner", content: str | None = None, **window) -> None:
    # The PostToolUse Read payload shape measured on Claude Code 2.1.318 (2026-11-04 probe).
    text = path.read_text(encoding="utf-8") if content is None and path.is_file() else (content or "")
    lines = text.count("\n") + 1
    start = window.get("offset", 1)
    shown = min(window.get("limit", lines), lines - start + 1)
    payload = {"session_id": session, "cwd": str(ws), "tool_name": "Read", "hook_event_name": "PostToolUse",
               "tool_use_id": "toolu_r", "tool_input": {"file_path": str(path), **window},
               "tool_response": {"type": "text", "file": {"filePath": str(path), "content": text,
                                                          "startLine": start, "numLines": shown,
                                                          "totalLines": lines}}}
    assert bh.hook(rp, "spool-command-run", payload, cwd=ws).returncode == 0


def test_a_host_read_of_a_pinned_skill_file_is_an_observation_only(af_bin: Path, tmp_path: Path):
    """원장 #181 — 유지(열람 관측은 완료 증거·`next()` 입력이 아니다) / #232 — 유지(owner 세션에만 귀속) — 설계 §32.x `feat/1b-skill-index`: owner 세션의 Claude `Read`가 이 run의 `bundle/skills/` 아래 pin된 파일이면 다음 `continue`가 `skill.read{skill, file, sha256, offset, limit, coverage}`를 남기고(host 보고 범위가 1행~끝이고 반환 내용 digest가 pin과 같으면 `full`, 범위 지정·다른 바이트 = `partial`), bundle 밖·다른 세션·pin 밖 파일은 기록하지 않으며, Decision은 읽기와 무관하고 `af status`가 `skills_read`로 표시만 한다."""
    rp = sh.setup(af_bin, tmp_path)
    body = _body("READBODY", 6000)
    _skill(rp, "big", body, files={"references/guide.md": "# guide\n"})
    _declare(rp, ["big"])
    out, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = out["run"], sh.ws_of(out)
    sh.to_work(rp, run, ws=ws)
    _owner_render(rp, run, ws)
    tree = _bundle(rp, run) / "skills" / "big"
    before = sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"]
    assert _status_row(rp, run)["skills_read"] == {"big": "unobserved"}
    # #102 P3c (#12 O-09): a full submission of an index render is not the body.
    assert _status_row(rp, run)["render"]["skill_bodies"] == "pointers"
    _read(rp, ws, tree / "SKILL.md")
    _read(rp, ws, tree / "references" / "guide.md", offset=1, limit=1)
    _read(rp, ws, rp.leader / ".agent-flow" / "local-skills" / "big" / "SKILL.md")
    _read(rp, ws, tree / "SKILL.md", session="sess-stranger")
    _read(rp, ws, tree / "SKILL.md", content="not the pinned bytes\n")
    after = sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"]
    assert after == before
    reads = [r["payload"] for r in sh.records(rp, run) if r["type"] == "skill.read"]
    assert [(r["skill"], r["file"], r["coverage"], r["offset"], r["limit"]) for r in reads] == [
        ("big", "SKILL.md", "full", None, None), ("big", "references/guide.md", "partial", 1, 1),
        ("big", "SKILL.md", "partial", None, None)]  # returned bytes are not the pin
    assert reads[0]["sha256"] == _sha(body)
    assert _status_row(rp, run)["skills_read"] == {"big": "full"}
    # L-A (#12): a compaction after the read leaves it stale until read again.
    compact = {"session_id": "sess-owner", "cwd": str(ws), "hook_event_name": "SessionStart",
               "source": "compact", "transcript_path": str(rp.tmp / "transcript.jsonl")}
    assert bh.hook(rp, "session-render", compact, cwd=ws).returncode == 0
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert any(r["type"] == "session.generation" for r in sh.records(rp, run))
    assert _status_row(rp, run)["skills_read"] == {"big": "read_before_compact"}
    _read(rp, ws, tree / "SKILL.md")
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert _status_row(rp, run)["skills_read"] == {"big": "full"}


@pytest.mark.parametrize("relative", ["skills", "skills/big", "skills/big/references"])
def test_index_bundle_refuses_symlinked_intermediate_directory(
    af_bin: Path, tmp_path: Path, relative: str,
):
    """원장 #140/#224 유지: 동일 pin 바이트도 중간 symlink는 허용하지 않는다.

    The external directory deliberately contains byte-identical pinned files;
    a digest-only check cannot serve as the path containment oracle.
    """
    rp = sh.setup(af_bin, tmp_path)
    _skill(rp, "big", _body("PINNED", 6000), files={"references/deep/guide.md": "# guide\n"})
    _declare(rp, ["big"])
    out, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = out["run"], sh.ws_of(out)
    sh.to_work(rp, run, ws=ws)
    _owner_render(rp, run, ws)
    target = _bundle(rp, run) / relative
    external = tmp_path / "external-copy"
    shutil.copytree(target, external)
    target.rename(target.with_name(target.name + ".saved"))
    target.symlink_to(external, target_is_directory=True)
    before = {str(p.relative_to(external)): p.read_bytes() for p in external.rglob("*") if p.is_file()}
    result = sh.af(rp, "continue", "--run", run, cwd=ws)
    assert sh.report(result)["decision"] == {"decision": "blocked", "reason": "bundle_invalid"}, result.stdout
    assert {str(p.relative_to(external)): p.read_bytes() for p in external.rglob("*") if p.is_file()} == before


@pytest.mark.parametrize("missing_or_invalid", [
    "response", "content", "range", "zero_start", "zero_total", "short_range", "changed_content",
])
def test_full_skill_read_needs_returned_bytes_and_complete_reported_range(
    af_bin: Path, tmp_path: Path, missing_or_invalid: str,
):
    """원장 #181/#232 유지: request/default 파일 크기는 반환 관측이 아니다.

    Missing/truncated/inconsistent host reports stay conservatively non-full;
    the observation cannot advance a Decision. A later valid report is the
    positive control, and an uncertain report cannot erase that observation.
    """
    rp = sh.setup(af_bin, tmp_path)
    body = _body("RETURNED", 6000)
    _skill(rp, "big", body)
    _declare(rp, ["big"])
    out, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = out["run"], sh.ws_of(out)
    sh.to_work(rp, run, ws=ws)
    _owner_render(rp, run, ws)
    path = _bundle(rp, run) / "skills/big/SKILL.md"
    before = sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"]
    lines = body.count("\n") + 1
    returned = {"filePath": str(path), "content": body,
                "startLine": 1, "numLines": lines, "totalLines": lines}
    if missing_or_invalid == "content":
        returned.pop("content")
    elif missing_or_invalid == "range":
        for key in ["startLine", "numLines", "totalLines"]:
            returned.pop(key)
    elif missing_or_invalid == "zero_start":
        returned["startLine"] = 0
    elif missing_or_invalid == "zero_total":
        returned.update(numLines=0, totalLines=0)
    elif missing_or_invalid == "short_range":
        returned["numLines"] = 1
    elif missing_or_invalid == "changed_content":
        returned["content"] = "not pinned\n"
    payload = {"session_id": "sess-owner", "cwd": str(ws), "tool_name": "Read",
               "hook_event_name": "PostToolUse", "tool_use_id": "toolu_unknown",
               "tool_input": {"file_path": str(path)}}
    if missing_or_invalid != "response":
        payload["tool_response"] = {"type": "text", "file": returned}
    assert bh.hook(rp, "spool-command-run", payload, cwd=ws).returncode == 0
    after = sh.report(sh.af(rp, "continue", "--run", run, cwd=ws))["decision"]
    assert after == before
    reads = [r["payload"] for r in sh.records(rp, run) if r["type"] == "skill.read"]
    assert len(reads) == 1 and reads[0]["coverage"] == "partial", reads
    assert _status_row(rp, run)["skills_read"] == {"big": "partial"}
    _read(rp, ws, path)
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert _status_row(rp, run)["skills_read"] == {"big": "full"}
    assert bh.hook(rp, "spool-command-run", payload, cwd=ws).returncode == 0
    sh.af(rp, "continue", "--run", run, cwd=ws)
    assert _status_row(rp, run)["skills_read"] == {"big": "full"}
