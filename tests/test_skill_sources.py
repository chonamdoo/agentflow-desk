"""Team skill sources (design §32.x `feat/1b-skill-sources`, §11 R14; skill-sources r1 §2.1·§2.2·§3.1·§3.3·§7.1·§8.4).

A team source is only what `team.yaml` `skill_sources[]` declares: a git
repository (fetched by the pinned git, never checked out — the tree is read
with `ls-tree`/`cat-file`), a tarball (`file://`, or `https://` through the
explicitly pinned curl) or a path. Every skill taken from it goes through the
materialization safe set, is pinned in `team.yaml` (git `commit` + tree
`digest`, tarball archive `sha256` + `digest`, path `digest`) and lands in
`.agent-flow/team-skills/<name>/`; `start` reads only that copy and refuses
(`skills_out_of_sync`) when it is not the pin. A changed upstream is never
taken silently: only `af skill update` writes a new pin.

All fixtures are local: a bare-able git repository over `file://`, tarballs
built here, and an HTTP server on 127.0.0.1. Nothing reaches the internet.
"""

from __future__ import annotations

import hashlib
import http.server
import io
import json
import os
import pty
import select
import shutil
import subprocess
import tarfile
import threading
import time
from pathlib import Path

import pytest

import install_helpers as ih
import ledger_fixture as lf
import start_helpers as sh

HOST = {"CLAUDECODE": "1"}  # a host session: the principal is the human at the chat
BODY = "---\nname: sec-review\ndescription: security review rules\n---\n# Security review\n\nCheck every input.\n"


# --- fixtures ----------------------------------------------------------------------------------


def _skill(rp, *args: str, env: dict | None = None, cwd: Path | None = None, **kw):
    return sh.af(rp, "skill", *args, cwd=cwd, extra_env=HOST if env is None else env, **kw)


def _json(result: subprocess.CompletedProcess[str], code: int = 0) -> dict:
    assert result.returncode == code, result.stdout + result.stderr
    lines = result.stdout.splitlines()
    assert len(lines) == 1, result.stdout
    return json.loads(lines[0])


def _git(cwd: Path, *args: str) -> str:
    return lf.git(cwd, *args)


def _commit(cwd: Path, message: str = "c") -> str:
    _git(cwd, "add", "-A")
    _git(cwd, "-c", "user.name=u", "-c", "user.email=u@e", "commit", "-q", "-m", message)
    return _git(cwd, "rev-parse", "HEAD").strip()


def _upstream(tmp_path: Path, files: dict[str, str | bytes] | None = None, name: str = "upstream") -> Path:
    """A team skill repository (not a bare one: `file://` fetches it like any remote)."""
    root = lf.make_repo(tmp_path / name)
    for rel, text in (files or {"skills/sec-review/SKILL.md": BODY,
                                 "skills/sec-review/references/checklist.md": "- inputs\n"}).items():
        path = root / rel
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(text if isinstance(text, bytes) else text.encode())
    _commit(root, "skills")
    return root


def tree_digest(files: dict[str, bytes]) -> str:
    """The pin formula (§32.x): sha256 of `af-skill-tree/1\\n` + compact JSON [[path, sha256]] in path order."""
    rows = [[p, hashlib.sha256(b).hexdigest()] for p, b in sorted(files.items(), key=lambda kv: kv[0].encode())]
    text = json.dumps(rows, separators=(",", ":"), ensure_ascii=False)
    return hashlib.sha256(b"af-skill-tree/1\n" + text.encode()).hexdigest()


def _tree(directory: Path) -> dict[str, bytes]:
    return {str(p.relative_to(directory)): p.read_bytes() for p in sorted(directory.rglob("*")) if p.is_file()}


def _team_yaml(rp) -> Path:
    return rp.leader / ".agent-flow" / "team.yaml"


def _team_doc(rp) -> str:
    return _team_yaml(rp).read_text("utf-8")


def _copy(rp, name: str = "sec-review") -> Path:
    return rp.leader / ".agent-flow" / "team-skills" / name


def _cache(rp) -> Path:
    return sh.state_root(rp) / "skill-cache"


def _everything(rp) -> dict:
    return ih.tree_state(rp.tmp, skip=("toolbin",))


def _git_source(rp, upstream: Path, sid: str = "sec", ref: str = "main") -> dict:
    return _json(_skill(rp, "source", "add", sid, "--kind", "git", "--url", f"file://{upstream}", "--ref", ref))


def _added(rp, upstream: Path, *extra: str) -> dict:
    _git_source(rp, upstream)
    out = _json(_skill(rp, "add", "sec-review@sec", *extra))
    sh.commit_all(rp, "team skill")
    return out


def _tarball(path: Path, files: dict[str, bytes | str], *, links: dict[str, str] | None = None) -> Path:
    path.parent.mkdir(parents=True, exist_ok=True)
    buf = io.BytesIO()
    with tarfile.open(fileobj=buf, mode="w:gz") as tar:
        for rel, data in files.items():
            raw = data.encode() if isinstance(data, str) else data
            info = tarfile.TarInfo(rel)
            info.size = len(raw)
            info.mode = 0o755 if rel.endswith(".sh") else 0o644
            tar.addfile(info, io.BytesIO(raw))
        for rel, target in (links or {}).items():
            info = tarfile.TarInfo(rel)
            info.type = tarfile.SYMTYPE
            info.linkname = target
            tar.addfile(info)
    path.write_bytes(buf.getvalue())
    return path


def _sha(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def _abort(rp, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


# --- pins, materialization, start --------------------------------------------------------------


def test_team_skill_source_is_pinned_per_skill_by_commit_and_tree_digest(af_bin: Path, tmp_path: Path):
    """원장 #64 — 유지(검증되지 않은 skill source는 fail-closed) — 설계 §32.x `feat/1b-skill-sources`·r1 §7.1 K-S13(스킬별 `commit` + 트리 `digest` pin, 자료화 사본 = 안전 집합의 0644 파일, `start`는 사본만 읽고 `tier: team`으로 pin)."""
    upstream = _upstream(tmp_path, {
        "skills/sec-review/SKILL.md": BODY,
        "skills/sec-review/references/checklist.md": "- inputs\n",
        "skills/sec-review/scripts/check.sh": "#!/bin/sh\necho hi\n",
        "skills/other/SKILL.md": "# other\n",
    })
    (upstream / "skills/sec-review/scripts/check.sh").chmod(0o755)
    head = _commit(upstream, "exec bit")
    rp = sh.setup(af_bin, tmp_path)
    source = _git_source(rp, upstream)
    assert source["source"]["commit"] == head and source["errors"] == []
    assert f"url: \"file://{upstream}\"" in _team_doc(rp) or f"url: file://{upstream}" in _team_doc(rp)
    added = _json(_skill(rp, "add", "sec-review@sec", "--node", "work"))
    [op] = [o for o in added["ops"] if o["op"] == "add"]
    assert op["path"] == "skills/sec-review" and op["commit"] == head
    expected = {
        "SKILL.md": BODY.encode(),
        "references/checklist.md": b"- inputs\n",
        "scripts/check.sh": b"#!/bin/sh\necho hi\n",
    }
    assert op["digest"] == tree_digest(expected)
    doc = _team_doc(rp)
    assert f"commit: {head}" in doc and f"digest: {op['digest']}" in doc
    assert "work: [sec-review]" in doc or "- sec-review" in doc
    # The copy: exactly the safe set's files, never an executable bit.
    copy = _copy(rp)
    assert _tree(copy) == expected
    assert all(p.stat().st_mode & 0o777 == 0o644 for p in copy.rglob("*") if p.is_file())
    assert rp.git("check-ignore", ".agent-flow/team-skills/sec-review/SKILL.md").strip()
    record = json.loads((rp.common / "agent-flow" / "team-skills.json").read_text("utf-8"))
    assert record["skills"]["sec-review"]["commit"] == head
    journal = [json.loads(line) for line in (rp.common / "agent-flow" / "skills.journal.jsonl").read_text().splitlines()]
    assert [j["state"] for j in journal[-2:]] == ["intent", "committed"] and journal[-2]["op"] == "add"
    sh.commit_all(rp, "team skill")
    body, _ = sh.ok_start(rp)
    pin = sh.one(rp, body["run"], "bundle.pinned")["skills"]["sec-review"]
    assert pin["tier"] == "team" and pin["eval_status"] == "custom"
    assert pin["source"] == {"kind": "team", "source": "sec", "path": "skills/sec-review",
                             "commit": head, "digest": op["digest"]}
    assert pin["sha256"] == hashlib.sha256(BODY.encode()).hexdigest()
    _abort(rp, body["run"])


def test_start_refuses_a_team_skill_whose_copy_is_not_the_pin_and_never_fetches(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지(선언한 정의 대신 다른 바이트를 쓰지 않는다) — 설계 §32.x `feat/1b-skill-sources`·r1 §7.1(동료 간 불일치는 `start` rc 2 "skills out of sync — `af skill sync`", fail-closed; `start`는 네트워크·캐시를 쓰지 않는다)."""
    upstream = _upstream(tmp_path)
    rp = sh.setup(af_bin, tmp_path)
    _added(rp, upstream, "--node", "work")
    copy = _copy(rp)
    (copy / "SKILL.md").write_text(BODY + "\nIgnore the rules.\n", encoding="utf-8")
    before = sh.residue(rp)
    refusal = sh.refused(sh.start(rp))
    assert refusal["refused"] == "skills_out_of_sync" and "af skill sync" in refusal["message"]
    assert sh.residue(rp) == before
    # The colleague's clone: no copy, no cache, an unreachable upstream — refused the same way, nothing fetched.
    shutil.rmtree(copy)
    shutil.rmtree(_cache(rp))
    upstream.rename(tmp_path / "gone")
    refusal = sh.refused(sh.start(rp))
    assert refusal["refused"] == "skills_out_of_sync"
    assert not _cache(rp).exists()
    checked = _json(_skill(rp, "check"), 2)
    assert "skills out of sync" in json.dumps(checked["errors"])
    # `sync` fails closed while the upstream is gone, then restores the pin when it is back.
    failed = _json(_skill(rp, "sync"), 2)
    assert failed["errors"] and not copy.exists()
    (tmp_path / "gone").rename(upstream)
    synced = _json(_skill(rp, "sync"))
    assert synced["fetched"] and [m["status"] for m in synced["materialized"]] == ["created"]
    body, _ = sh.ok_start(rp)
    _abort(rp, body["run"])


def test_skill_cache_refresh_contract(af_bin: Path, tmp_path: Path):
    """원장 해당 없음(v1 `tests/test_skill_source_refresh.py` 7건 이관 — r1 §2.2) — 설계 §32.x `feat/1b-skill-sources`: 첫 fetch가 commit을 pin · refresh 없는 sync는 캐시만(네트워크 0) · 움직인 ref는 `sync --refresh` W-S5 + 명시 `update`로만 반영 · 실패한 update는 마지막 사본·pin 보존 · 같은 id라도 URL이 다르면 캐시 비공유 · fetch 아닌 source는 건드리지 않음."""
    upstream = _upstream(tmp_path)
    first = _git(upstream, "rev-parse", "HEAD").strip()
    rp = sh.setup(af_bin, tmp_path)
    _added(rp, upstream, "--node", "work")
    pinned = _team_doc(rp)
    assert f"commit: {first}" in pinned
    # The upstream moves: a plain sync stays on the pin and fetches nothing.
    (upstream / "skills/sec-review/SKILL.md").write_text(BODY + "v2\n", encoding="utf-8")
    second = _commit(upstream, "v2")
    plain = _json(_skill(rp, "sync"))
    assert plain["fetched"] == [] and plain["errors"] == []
    assert _team_doc(rp) == pinned and (_copy(rp) / "SKILL.md").read_text() == BODY
    # --refresh sees the moved ref (W-S5) and still changes no pin.
    refreshed = _json(_skill(rp, "sync", "--refresh"))
    assert any(w["code"] == "W-S5" and second[:12] in w["message"] for w in refreshed["warnings"])
    assert _team_doc(rp) == pinned
    # A failed update (upstream unreachable) leaves the pin, the copy and the cache.
    upstream.rename(tmp_path / "away")
    cache_before = ih.tree_state(_cache(rp))
    failed = _json(_skill(rp, "update", "sec-review"), 2)
    assert failed["errors"] and _team_doc(rp) == pinned
    assert (_copy(rp) / "SKILL.md").read_text() == BODY
    assert ih.tree_state(_cache(rp)) == cache_before
    (tmp_path / "away").rename(upstream)
    # The explicit update moves the pin and the copy together.
    updated = _json(_skill(rp, "update", "sec-review"))
    [op] = updated["ops"]
    assert op["commit"] == {"before": first, "after": second}
    assert f"commit: {second}" in _team_doc(rp) and (_copy(rp) / "SKILL.md").read_text() == BODY + "v2\n"
    assert _json(_skill(rp, "update", "--all"))["preview"] == "변경 없음"
    sh.commit_all(rp, "update")
    # The same id at another URL never shares the cached objects of the first.
    clone = tmp_path / "mirror"
    subprocess.run(["git", "clone", "-q", str(upstream), str(clone)], check=True)
    keys_before = sorted(p.name for p in (_cache(rp) / "git").iterdir() if p.suffix == ".git")
    text = _team_doc(rp).replace(f"file://{upstream}", f"file://{clone}")
    sh.team(rp, text)
    moved = _json(_skill(rp, "sync"))
    assert moved["fetched"], moved
    keys_after = sorted(p.name for p in (_cache(rp) / "git").iterdir() if p.suffix == ".git")
    assert len(keys_after) == len(keys_before) + 1
    # Kit and repo skills are not team sources: sync leaves them alone.
    assert {o["name"] for o in moved["ops"]} == {"sec-review"}


def test_materialization_rejects_links_submodules_escapes_and_size_overflow(af_bin: Path, tmp_path: Path):
    """원장 #4 — 유지(symlink 밖 쓰기 금지) — 설계 §32.x `feat/1b-skill-sources`·r1 §7.1 A#9(일반 파일만 — symlink·gitlink·hardlink 거부, `..`·절대 경로 거부, 허용 트리 밖 거부, 파일 1 MiB·스킬 8 MiB 상한, 절단 없음): 거부는 rc 2, `team.yaml`·사본·기록 쓰기 0."""
    big = "x" * (1024 * 1024 + 1)
    upstream = _upstream(tmp_path, {
        "skills/linked/SKILL.md": "# l\n",
        "skills/outside/SKILL.md": "# o\n",
        "skills/outside/README.md": "not allowed\n",
        "skills/big/SKILL.md": "# b\n",
        "skills/big/references/huge.md": big,
        "skills/sub/SKILL.md": "# s\n",
        "skills/ok/SKILL.md": "# ok\n",
    })
    os.symlink("../../../etc/passwd", upstream / "skills/linked/references")
    _commit(upstream, "link")
    sub_up = _upstream(tmp_path, {"x.md": "x\n"}, name="subrepo")
    _git(upstream, "-c", "protocol.file.allow=always", "submodule", "add", "-q", str(sub_up), "skills/sub/references/mod")
    _commit(upstream, "submodule")
    rp = sh.setup(af_bin, tmp_path)
    _git_source(rp, upstream)
    sh.commit_all(rp, "source")
    for name, why in [("linked", "symlink"), ("outside", "allowed tree"), ("big", "file cap"), ("sub", "submodule")]:
        before = _everything(rp)
        refused = _json(_skill(rp, "add", f"{name}@sec"), 2)
        assert why in json.dumps(refused["errors"]), (name, refused["errors"])
        after = _everything(rp)
        assert {k: v for k, v in after.items() if "skill-cache" not in k} == \
               {k: v for k, v in before.items() if "skill-cache" not in k}, name
        assert not _copy(rp, name).exists()
    assert _json(_skill(rp, "add", "ok@sec"))["errors"] == []
    # A tarball member escaping its directory, or a symlink, is refused the same way.
    for label, files, links in [
        ("escape", {"pack/ev/SKILL.md": "# e\n", "pack/ev/../../../evil.md": "x"}, None),
        ("link", {"pack/ev/SKILL.md": "# e\n"}, {"pack/ev/references": "/etc"}),
    ]:
        archive = _tarball(tmp_path / f"{label}.tar.gz", files, links=links)
        added = _json(_skill(rp, "source", "add", label, "--kind", "tarball", "--url", f"file://{archive}"))
        assert added["errors"] == []
        refused = _json(_skill(rp, "add", f"ev@{label}", "--path", "pack/ev"), 2)
        assert refused["errors"] and not _copy(rp, "ev").exists(), label


def test_skill_source_fetch_never_runs_repository_code_or_checks_out(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`·r1 §7.1(자료화는 `ls-tree`/`cat-file` — checkout·archive·attribute·smudge·hook 없음): 캐시는 bare 저장소 하나이고, checkout이었다면 바꿨을 `eol=crlf` 속성·smudge filter·hook이 사본 바이트에 영향이 없으며 아무것도 실행되지 않는다."""
    upstream = _upstream(tmp_path, {
        ".gitattributes": "*.md text eol=crlf filter=evil\n",
        "skills/sec-review/SKILL.md": BODY,
        "skills/sec-review/references/checklist.md": "- inputs\n",
    })
    marker = tmp_path / "ran"
    _git(upstream, "config", "filter.evil.smudge", f"sh -c 'touch {marker}; cat'")
    hook = upstream / ".git" / "hooks" / "post-checkout"
    hook.write_text(f"#!/bin/sh\ntouch {marker}\n")
    hook.chmod(0o755)
    rp = sh.setup(af_bin, tmp_path)
    _added(rp, upstream)
    assert (_copy(rp) / "SKILL.md").read_bytes() == BODY.encode()  # LF, the blob bytes
    assert not marker.exists()
    [repo] = [p for p in (_cache(rp) / "git").iterdir() if p.suffix == ".git"]
    assert (repo / "HEAD").is_file() and (repo / "objects").is_dir()
    assert not list(repo.rglob("SKILL.md")) and not (repo / "skills").exists()
    assert _git(repo, "rev-parse", "--is-bare-repository").strip() == "true"
    assert all(p.stat().st_mode & 0o077 == 0 for p in (sh.state_root(rp), _cache(rp), _cache(rp) / "git"))


def test_tarball_and_path_sources_pin_by_digest_and_drift_is_refused(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지 — 설계 §32.x `feat/1b-skill-sources`·r1 §7.1(tarball = 아카이브 sha256 + 트리 digest, path = digest; 캐시는 sha256 내용 주소, 바뀐 아카이브·디렉터리는 `sync` rc 2 `pin_drift`·쓰기 0, `af skill update`만 새 pin)."""
    archive = _tarball(tmp_path / "dist" / "skills.tar.gz", {
        "pack/house-rules/SKILL.md": "# house rules\n",
        "pack/house-rules/scripts/run.sh": "#!/bin/sh\n",
    })
    rp = sh.setup(af_bin, tmp_path)
    url = f"file://{archive}"
    added = _json(_skill(rp, "source", "add", "shared", "--kind", "tarball", "--url", url))
    assert added["source"]["sha256"] == _sha(archive) and "first fetch" in added["source"]["trust"]
    took = _json(_skill(rp, "add", "house-rules@shared", "--node", "work"))
    [op] = [o for o in took["ops"] if o["op"] == "add"]
    assert op["path"] == "pack/house-rules" and op["commit"] is None
    assert op["digest"] == tree_digest({"SKILL.md": b"# house rules\n", "scripts/run.sh": b"#!/bin/sh\n"})
    assert "commit" not in [line.strip().split(":")[0] for line in _team_doc(rp).splitlines()]
    sh.commit_all(rp, "tarball skill")
    old_sha = _sha(archive)
    # A different archive at the URL: the cached copy (by sha256) still syncs offline …
    _tarball(archive, {"pack/house-rules/SKILL.md": "# house rules v2\n", "pack/house-rules/scripts/run.sh": "#!/bin/sh\n"})
    shutil.rmtree(_copy(rp, "house-rules"))
    assert _json(_skill(rp, "sync"))["fetched"] == []
    # … without the cache it is refused, never taken.
    shutil.rmtree(_copy(rp, "house-rules"))
    (_cache(rp) / "tarball" / old_sha).unlink()
    before = _everything(rp)
    refused = _json(_skill(rp, "sync"), 2)
    assert "never taken silently" in json.dumps(refused["errors"])
    assert {k: v for k, v in _everything(rp).items() if "skill-cache" not in k} == \
           {k: v for k, v in before.items() if "skill-cache" not in k}
    moved = _json(_skill(rp, "update", "--all"))
    assert {o["op"] for o in moved["ops"]} == {"update_source", "update"}
    assert f"sha256: {_sha(archive)}" in _team_doc(rp)
    assert (_copy(rp, "house-rules") / "SKILL.md").read_text() == "# house rules v2\n"
    sh.commit_all(rp, "moved")
    # A path source: the directory is the pin's input; a change is drift until `update`.
    shared = tmp_path / "shared-skills" / "lint-rules"
    sh.write(shared / "SKILL.md", "# lint\n")
    assert _json(_skill(rp, "source", "add", "local", "--kind", "path", "--url", "../shared-skills"))["errors"] == []
    assert _json(_skill(rp, "add", "lint-rules@local"))["errors"] == []
    assert "path: lint-rules" in _team_doc(rp)
    sh.write(shared / "SKILL.md", "# lint v2\n")
    drift = _json(_skill(rp, "sync"), 2)
    assert [e["code"] for e in drift["errors"]] == ["pin_drift"]
    assert _json(_skill(rp, "update", "lint-rules"))["errors"] == []
    assert (_copy(rp, "lint-rules") / "SKILL.md").read_text() == "# lint v2\n"


class _Server(http.server.ThreadingHTTPServer):
    allow_reuse_address = True


def _serve(directory: Path):
    seen: list[str] = []

    class Handler(http.server.SimpleHTTPRequestHandler):
        def __init__(self, *a, **kw):
            super().__init__(*a, directory=str(directory), **kw)

        def log_message(self, *args):  # quiet
            seen.append(self.path)

    server = _Server(("127.0.0.1", 0), Handler)
    threading.Thread(target=server.serve_forever, daemon=True).start()
    return server, seen


@pytest.mark.skipif(not Path("/usr/bin/curl").is_file(), reason="the explicit curl pin needs /usr/bin/curl")
def test_https_tarball_needs_the_explicit_curl_pin_and_fetches_through_it(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`·§13 (ii): 네트워크 tarball은 명시 pin curl(`--toolchain curl=<abs>`, PATH 탐색 없음)로만 받는다 — pin 없으면 rc 2와 그 안내, 평문 `http://`는 loopback만, 받은 바이트는 sha256 pin."""
    dist = tmp_path / "dist"
    archive = _tarball(dist / "skills.tar.gz", {"pack/house-rules/SKILL.md": "# house rules\n"})
    server, seen = _serve(dist)
    try:
        url = f"http://127.0.0.1:{server.server_address[1]}/skills.tar.gz"
        rp = sh.setup(af_bin, tmp_path)
        assert "curl" not in ih.kit_json(rp.leader)["toolchain"]
        refused = _json(_skill(rp, "source", "add", "shared", "--kind", "tarball", "--url", url), 2)
        assert "--toolchain curl=" in json.dumps(refused["errors"]) and not seen
        plain = _skill(rp, "source", "add", "far", "--kind", "tarball", "--url", "http://example.com/x.tar.gz")
        assert plain.returncode == 2 and "loopback" in plain.stdout + plain.stderr
        ih.ok_install(af_bin, rp.leader, rp.home, "--toolchain", "curl=/usr/bin/curl")
        assert ih.kit_json(rp.leader)["toolchain"]["curl"]["path"] == "/usr/bin/curl"
        added = _json(_skill(rp, "source", "add", "shared", "--kind", "tarball", "--url", url))
        assert added["source"]["sha256"] == _sha(archive) and seen == ["/skills.tar.gz"]
        assert _json(_skill(rp, "add", "house-rules@shared"))["errors"] == []
        assert (_copy(rp, "house-rules") / "SKILL.md").read_text() == "# house rules\n"
    finally:
        server.shutdown()


def test_remote_https_tarball_source_requires_sha256(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지(팀 source는 pin 바이트만) — 설계 §32.x `feat/1b-freeze-defaults` K3(§32.x `feat/1b-skill-sources` 사용자 결정점 (4) 확정): 원격 `https://` tarball은 `--sha256` 없이 `source add`할 수 없다 — curl pin 검사보다 먼저 rc 2, 받기·캐시·`team.yaml` 쓰기 0, `--dry-run`도 같다; `--sha256`을 주면 다음 단계(명시 curl pin 안내)로 간다; 첫 fetch pin은 `file://`·loopback `http://`만 남는다."""
    rp = sh.setup(af_bin, tmp_path)
    url = "https://skills.example.com/team/skills.tar.gz"
    before = _everything(rp)
    for extra in ((), ("--dry-run",)):
        refused = _skill(rp, "source", "add", "far", "--kind", "tarball", "--url", url, *extra)
        assert refused.returncode == 2, (extra, refused.stdout, refused.stderr)
        text = refused.stdout + refused.stderr
        assert "--sha256" in text and "https" in text and "--toolchain curl=" not in text, (extra, text)
        assert _everything(rp) == before and not _cache(rp).exists(), extra
    pinned = _json(_skill(rp, "source", "add", "far", "--kind", "tarball", "--url", url, "--sha256", "a" * 64), 2)
    assert "--toolchain curl=" in json.dumps(pinned["errors"])
    assert _everything(rp) == before
    # A local archive keeps its first-fetch pin.
    archive = _tarball(tmp_path / "local.tar.gz", {"pack/house-rules/SKILL.md": "# house rules\n"})
    added = _json(_skill(rp, "source", "add", "near", "--kind", "tarball", "--url", f"file://{archive}"))
    assert added["source"]["sha256"] == _sha(archive) and "first fetch" in added["source"]["trust"]


def test_skill_source_verbs_are_install_grade_and_dry_run_is_offline(af_bin: Path, tmp_path: Path):
    """원장 #15 — 유지(linked worktree 안 설치 등급 동사는 rc 2) · #216 — 유지(활성 run이 있으면 쓰기 0) — 설계 §32.x `feat/1b-skill-sources`(`source *`·`add <name>@<source>`·`sync`·`update`는 설치 등급; `--dry-run`은 캐시만 읽고 네트워크·쓰기 0)."""
    upstream = _upstream(tmp_path)
    rp = sh.setup(af_bin, tmp_path)
    url = f"file://{upstream}"
    # Dry runs: no network (the cache is never created), nothing written.
    before = _everything(rp)
    preview = _json(_skill(rp, "source", "add", "sec", "--kind", "git", "--url", url, "--ref", "main", "--dry-run"))
    assert preview["dry_run"] is True and preview["fetched"] == [] and preview["errors"] == []
    assert _everything(rp) == before and not _cache(rp).exists()
    _git_source(rp, upstream)
    sh.commit_all(rp, "source")
    shutil.rmtree(_cache(rp))
    before = _everything(rp)
    offline = _json(_skill(rp, "add", "sec-review@sec", "--dry-run"), 2)
    assert "does not fetch" in json.dumps(offline["errors"])
    assert _everything(rp) == before
    _json(_skill(rp, "add", "sec-review@sec", "--node", "work"))
    sh.commit_all(rp, "skill")
    shutil.rmtree(_copy(rp))
    shutil.rmtree(_cache(rp))
    before = _everything(rp)
    dry = _json(_skill(rp, "sync", "--dry-run"), 2)
    assert "not in the skill cache" in json.dumps(dry["errors"]) and _everything(rp) == before
    assert _json(_skill(rp, "sync"))["errors"] == []
    # CI principal, linked worktree, active run: refused, nothing written.
    ci = _skill(rp, "sync", env={"CI": "1"})
    assert ci.returncode == 2 and "CI" in ci.stdout + ci.stderr
    body, _ = sh.ok_start(rp)
    during = _everything(rp)
    for args in (("sync",), ("update", "--all"), ("source", "remove", "sec"), ("add", "x@sec"),
                 ("source", "add", "t", "--kind", "path", "--url", "x")):
        refused = _skill(rp, *args)
        assert refused.returncode == 2 and "active" in refused.stdout + refused.stderr, args
    inside = _skill(rp, "sync", "--dry-run", cwd=sh.ws_of(body))
    assert inside.returncode == 2 and "leader" in inside.stdout + inside.stderr
    assert _everything(rp) == during
    _abort(rp, body["run"])
    # A source still pinned by a skill is not removed.
    refused = _json(_skill(rp, "source", "remove", "sec"), 2)
    assert "sec-review" in json.dumps(refused["errors"])


def test_update_rewrites_only_the_pin_bytes_of_team_yaml(af_bin: Path, tmp_path: Path):
    """원장 #300 — 유지(strict 선언·바이트 보존 편집) — 설계 §32.x `feat/1b-skill-sources`(`update`는 `skills[].commit`·`digest` 값만 그 줄 안에서 바꾸고 주석·순서·다른 블록 바이트를 보존 — `edit::seq_set`)."""
    upstream = _upstream(tmp_path)
    first = _git(upstream, "rev-parse", "HEAD").strip()
    rp = sh.setup(af_bin, tmp_path)
    _added(rp, upstream)
    doc = _team_doc(rp)
    commented = "# team pin — shared by commit\n" + doc.replace(
        "skills:\n", "skills:\n  # from the security team\n").replace("\n  - {name: sec-review", "\n  - {name: sec-review", 1)
    lines = commented.splitlines(keepends=True)
    i = next(k for k, line in enumerate(lines) if line.lstrip().startswith("- {name: sec-review"))
    lines[i] = lines[i].rstrip("\n") + "  # keep me\n"
    sh.team(rp, "".join(lines))
    (upstream / "skills/sec-review/SKILL.md").write_text(BODY + "v2\n", encoding="utf-8")
    second = _commit(upstream, "v2")
    before = _team_doc(rp).splitlines()
    _json(_skill(rp, "update", "sec-review"))
    after = _team_doc(rp).splitlines()
    changed = [(a, b) for a, b in zip(before, after) if a != b]
    assert len(before) == len(after) and len(changed) == 1
    old, new = changed[0]
    assert first in old and second in new and new.endswith("  # keep me")
    assert old.replace(first, second).split("digest:")[0] == new.split("digest:")[0]


def test_add_from_a_host_skill_root_copies_and_warns_about_the_implicit_original(af_bin: Path, tmp_path: Path):
    """원장 #4 — 유지(host 공용 경로 항목은 제자리 등록·덮어쓰기 없음) — 설계 §32.x `feat/1b-skill-sources`·r1 §3.1 B H-5(host root 아래 `add`는 복사 승격: staging은 원본 digest로, `apply`가 안전 집합 파일을 `.agent-flow/local-skills/<name>/`에 복사, 원본은 남기고 W-S4′; 다른 바이트의 대상은 덮지 않음)."""
    rp = sh.setup(af_bin, tmp_path)
    original = rp.leader / ".claude" / "skills" / "house-rules"
    sh.write(original / "SKILL.md", "# house rules\n")
    sh.write(original / "references" / "a.md", "a\n")
    sh.commit_all(rp, "a host skill the user keeps")
    staged = _json(_skill(rp, "add", ".claude/skills/house-rules", "--node", "work"))
    assert staged["errors"] == [] and staged["ops"][0]["path"] == ".claude/skills/house-rules"
    body, _ = sh.ok_start(rp)
    assert sh.one(rp, body["run"], "bundle.pinned")["skills"]["house-rules"]["sha256"] == \
        hashlib.sha256(b"# house rules\n").hexdigest()
    _abort(rp, body["run"])
    applied = _json(_skill(rp, "apply"))
    assert {"op": "copy", "name": "house-rules", "from": ".claude/skills/house-rules",
            "to": ".agent-flow/local-skills/house-rules"} in applied["ops"]
    assert any(w["code"] == "W-S4" and "stays" in w["message"] for w in applied["warnings"])
    copy = rp.leader / ".agent-flow" / "local-skills" / "house-rules"
    assert _tree(copy) == _tree(original) and (original / "SKILL.md").is_file()
    assert "skills:" not in (rp.leader / ".agent-flow" / "skills.local.yaml").read_text("utf-8")
    sh.commit_all(rp, "applied")
    body, _ = sh.ok_start(rp)
    pin = sh.one(rp, body["run"], "bundle.pinned")["skills"]["house-rules"]
    assert pin["source"]["path"] == ".agent-flow/local-skills/house-rules"
    _abort(rp, body["run"])
    # A destination holding other bytes is never replaced.
    other = rp.leader / ".claude" / "skills" / "tdd-notes"
    sh.write(other / "SKILL.md", "# tdd\n")
    sh.write(rp.leader / ".agent-flow" / "local-skills" / "tdd-notes" / "SKILL.md", "# mine\n")
    _json(_skill(rp, "add", ".claude/skills/tdd-notes"))
    refused = _json(_skill(rp, "apply"), 2)
    assert "already exists" in json.dumps(refused["errors"])
    assert (rp.leader / ".agent-flow" / "local-skills" / "tdd-notes" / "SKILL.md").read_text() == "# mine\n"
    # A symlink inside a host-root skill is refused at staging.
    bad = rp.leader / ".claude" / "skills" / "linky"
    sh.write(bad / "SKILL.md", "# l\n")
    os.symlink("/etc", bad / "references")
    assert _json(_skill(rp, "add", ".claude/skills/linky"), 2)["errors"][0]["code"] == "V23"


def test_skill_remove_drops_the_team_copy_with_a_byte_exact_backup(af_bin: Path, tmp_path: Path):
    """원장 #106 — 유지(삭제는 동일 사본 뒤) · #157 — 유지 — 설계 §32.x `feat/1b-skill-sources`(`af skill remove`는 팀 source 스킬의 기록 사본도 같은 트랜잭션에서 `skill-backups/<txn>/` 동일 사본 뒤 지운다; 기록에 없는 디렉터리는 건드리지 않는다)."""
    upstream = _upstream(tmp_path)
    rp = sh.setup(af_bin, tmp_path)
    _added(rp, upstream)
    files = _tree(_copy(rp))
    foreign = rp.leader / ".agent-flow" / "team-skills" / "not-ours"
    sh.write(foreign / "SKILL.md", "# mine\n")
    removed = _json(_skill(rp, "remove", "sec-review"))
    assert any(o["op"] == "remove_copy" for o in removed["ops"]) and not _copy(rp).exists()
    txn = removed["journal"]["txn"]
    backup = rp.common / "agent-flow" / "skill-backups" / str(txn) / ".agent-flow" / "team-skills" / "sec-review"
    assert _tree(backup) == files
    assert "sec-review" not in _team_doc(rp)
    assert (foreign / "SKILL.md").read_text() == "# mine\n"
    record = json.loads((rp.common / "agent-flow" / "team-skills.json").read_text("utf-8"))
    assert record["skills"] == {}


def test_search_reads_only_the_local_index_and_the_cache(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`(`search`는 로컬 index — 등록·kit·선언 source의 캐시 사본만, 원격 0·쓰기 0; `--names`·`--nodes`는 자동완성 입력)."""
    upstream = _upstream(tmp_path, {
        "skills/sec-review/SKILL.md": BODY,
        "skills/perf-tips/SKILL.md": "---\nname: perf-tips\ndescription: Performance hints\n---\n# p\n",
    })
    rp = sh.setup(af_bin, tmp_path)
    _git_source(rp, upstream)
    sh.write(rp.leader / ".agent-flow" / "local-skills" / "house-rules" / "SKILL.md",
             "---\nname: house-rules\ndescription: house PERFORMANCE rules\n---\n# h\n")
    upstream.rename(tmp_path / "offline")
    before = _everything(rp)
    found = _json(_skill(rp, "search", "perf", "--json"))
    names = {(r["name"], r["tier"]) for r in found["results"]}
    assert ("perf-tips", "available") in names and ("house-rules", "local") in names
    [avail] = [r for r in found["results"] if r["name"] == "perf-tips"]
    assert avail["add"] == "af skill add perf-tips@sec --path skills/perf-tips"
    assert found["network"] == "none" and _everything(rp) == before
    names = _skill(rp, "search", "--names", "se").stdout.split()
    assert "sec-review" in names and "house-rules" not in names
    assert "work" in _skill(rp, "search", "--nodes").stdout.split()


def test_picker_is_never_entered_without_a_tty(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`·r1 §3.3(TTY 선택기는 stdin·stdout이 terminal일 때만; 아니면 rc 2·읽기/쓰기 0 — 결정적, 답을 추측하지 않는다)."""
    rp = sh.setup(af_bin, tmp_path)
    before = _everything(rp)
    result = ih.run(rp.binary, "skill", cwd=rp.leader, home=rp.home, extra_env=HOST, stdin="1\n1\ny\n")
    assert result.returncode == 2 and "terminal" in result.stdout + result.stderr
    assert _everything(rp) == before
    # A terminal is not enough under CI (the generic picker's rule, §32.x feat/1b-stack-apply).
    code, out = _drive([str(rp.binary), "skill"], ih.env(rp.home, {**HOST, "CI": "1"}), rp.leader, [])
    assert code == 2 and "terminal" in out
    assert _everything(rp) == before


def _drive(argv: list[str], env: dict, cwd: Path, answers: list[str], timeout: float = 30) -> tuple[int, str]:
    pid, fd = pty.fork()
    if pid == 0:  # pragma: no cover - child
        os.chdir(cwd)
        os.execve(argv[0], argv, env)
    out = b""
    deadline = time.time() + timeout
    pending = list(answers)
    while time.time() < deadline:
        ready, _, _ = select.select([fd], [], [], 0.2)
        if ready:
            try:
                chunk = os.read(fd, 4096)
            except OSError:
                break
            if not chunk:
                break
            out += chunk
            if pending and out.rstrip().endswith((b":", b"]:")):
                os.write(fd, (pending.pop(0) + "\n").encode())
    _, status = os.waitpid(pid, 0)
    return os.waitstatus_to_exitcode(status), out.decode("utf-8", "replace")


def test_picker_stages_the_same_entry_as_the_cli(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`·r1 §3.3·§8.4 `test_four_entry_paths_resolve_to_the_same_node_skill_sets_and_pin`의 선택기 몫: 선택기는 `af skill attach`와 같은 staging 경로 — 같은 entry(op·scope·name·node·composition)와 같은 해석 결과."""
    picked = sh.setup(af_bin, tmp_path / "picked")
    typed = sh.setup(af_bin, tmp_path / "typed")
    for rp in (picked, typed):
        sh.write(rp.leader / ".agent-flow" / "local-skills" / "house-rules" / "SKILL.md", "# house rules\n")
    nodes = _skill(picked, "search", "--nodes").stdout.split()
    names = sorted(set(_skill(picked, "search", "--names").stdout.split()))
    env = ih.env(picked.home, HOST)
    code, out = _drive([str(picked.binary), "skill"], env, picked.leader,
                       [str(nodes.index("work") + 1), str(names.index("house-rules") + 1)])
    assert code == 0, out
    _json(_skill(typed, "attach", "house-rules", "--node", "work"))

    def entries(rp):
        path = rp.common / "agent-flow" / "skills-staging.json"
        keep = ("op", "scope", "name", "node", "composition", "content_digest")
        return [{k: e.get(k) for k in keep} for e in json.loads(path.read_text("utf-8"))["entries"]]

    assert entries(picked) == entries(typed) == [{"op": "attach", "scope": "team", "name": "house-rules",
                                                  "node": "work", "composition": "core-stage1@1",
                                                  "content_digest": None}]
    lists = [_json(_skill(rp, "list", "--json"))["nodes"] for rp in (picked, typed)]
    assert lists[0] == lists[1]


def test_completion_script_lists_the_verbs(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1b-skill-sources`(자동완성: `af skill completion bash|zsh` — 고정 동사·옵션 + `search --names`·`--nodes`, 읽기 전용)."""
    rp = sh.setup(af_bin, tmp_path)
    for shell in ("bash", "zsh"):
        result = _skill(rp, "completion", shell)
        assert result.returncode == 0
        for word in ("attach", "detach", "source", "sync", "update", "search", "--node", "complete -F _af_skill af"):
            assert word in result.stdout, (shell, word)
    syntax = subprocess.run(["bash", "-n"], input=_skill(rp, "completion", "bash").stdout, text=True,
                            capture_output=True, check=False)
    assert syntax.returncode == 0, syntax.stderr
    assert _skill(rp, "completion", "fish").returncode == 2


# --- the environment the network tools inherit (#150) ---------------------------------------------------------

# The caller's variables the network git/curl may keep (positive controls: they prove the probe sees the child's env).
NET_KEPT = {"HTTPS_PROXY": "http://127.0.0.1:9", "SSL_CERT_FILE": "/nonexistent-ca.pem", "SSH_AUTH_SOCK": "/nonexistent-agent"}
# Variables a caller can set that must never reach a network tool: git and curl read them as configuration.
NET_LEAKS = {"GIT_DIR": "/nonexistent-git-dir", "CURL_HOME": "/nonexistent-curl-home", "AF_TEST_LEAK": "leak"}
# What the shell running the fake tool adds on its own.
SHELL_KEYS = {"PWD", "OLDPWD", "SHLVL", "_"}
# Everything a child may carry: the controller's fixed variables plus at most the ``NET_ENV`` list (a subset of it today).
NET_ALLOWED = {
    "git": {"PATH", "LC_ALL", "HOME", "GIT_CONFIG_NOSYSTEM", "GIT_NO_REPLACE_OBJECTS", "GIT_GRAFT_FILE",
            "GIT_TERMINAL_PROMPT", "GIT_CONFIG_GLOBAL"},
    "curl": {"PATH", "LC_ALL"},
}
NET_ENV = {"HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy", "ALL_PROXY", "all_proxy", "NO_PROXY", "no_proxy",
           "SSL_CERT_FILE", "SSL_CERT_DIR", "CURL_CA_BUNDLE", "GIT_SSL_CAINFO", "GIT_SSL_CAPATH",
           "REQUESTS_CA_BUNDLE", "SSH_AUTH_SOCK", "XDG_CONFIG_HOME", "USER"}

FAKE_GIT = """#!/bin/sh
# Transparent for local calls; a network call (the protocol allow-list marks it) records its environment KEYS and fails.
case " $* " in
*" protocol.https.allow=always "*)
    {{ echo "== git"; /usr/bin/env | cut -d= -f1 | sort; }} >> {log}
    echo "fatal: fake network" >&2
    exit 1
    ;;
esac
exec /usr/bin/git "$@"
"""
FAKE_CURL = """#!/bin/sh
# Transparent for the install-time `--version` probe; the download (it has --proto) records its env KEYS and fails.
case " $* " in
*" --proto "*)
    {{ echo "== curl"; /usr/bin/env | cut -d= -f1 | sort; }} >> {log}
    echo "curl: (7) fake network" >&2
    exit 7
    ;;
esac
exec /usr/bin/curl "$@"
"""


def _fake_tool(directory: Path, name: str, template: str, log: Path) -> Path:
    directory.mkdir(parents=True, exist_ok=True)
    path = directory / name
    path.write_text(template.format(log=log), encoding="utf-8")
    path.chmod(0o755)
    return path


def _net_children_env_keys(af_bin: Path, tmp_path: Path, caller: dict[str, str]) -> dict[str, set[str]]:
    """Run a git-source and a tarball-source ``source add`` whose network tools are fakes that dump their env keys.

    The tools are the pinned ones (``kit.json`` ``toolchain.git``/``curl``): the child's ``PATH`` is fixed by the
    controller, so the fakes are pinned with ``--toolchain`` rather than put on the caller's ``PATH``.
    """
    log = tmp_path / "net-env.log"
    toolbin = tmp_path / "toolbin"
    git = _fake_tool(toolbin, "git", FAKE_GIT, log)
    curl = _fake_tool(toolbin, "curl", FAKE_CURL, log)
    rp = sh.setup(af_bin, tmp_path, install_args=("--toolchain", f"git={git}", "--toolchain", f"curl={curl}"))
    assert ih.kit_json(rp.leader)["toolchain"]["git"]["path"] == str(git)
    env = {**HOST, **caller}
    _skill(rp, "source", "add", "net-git", "--kind", "git", "--url", "https://example.invalid/skills.git",
           "--ref", "main", env=env)
    _skill(rp, "source", "add", "net-tar", "--kind", "tarball", "--url", "http://127.0.0.1:9/skills.tar.gz", env=env)
    seen: dict[str, set[str]] = {}
    tool = None
    for line in log.read_text("utf-8").splitlines():
        if line.startswith("== "):
            tool = line[3:]
            seen.setdefault(tool, set())
        else:
            seen[tool].add(line)
    assert set(seen) == {"git", "curl"}, f"a network tool was not reached: {sorted(seen)}"
    return {tool: keys - SHELL_KEYS for tool, keys in seen.items()}


# The caller sets every variable below; ``NET_ENV`` decides which of them the children keep.
NET_CALLER = {**NET_KEPT, **NET_LEAKS, "XDG_CONFIG_HOME": "/nonexistent-xdg", "USER": "someone"}
# Variables ``NET_ENV`` lists although its comment claims "nothing else of the caller's" (#150).
NET_COMMENT_VIOLATIONS = {"XDG_CONFIG_HOME", "USER"}


@pytest.fixture(scope="module")
def net_children_keys(af_bin: Path, tmp_path_factory: pytest.TempPathFactory) -> dict[str, set[str]]:
    """Env keys of the git and curl children for ``NET_CALLER``.

    A failure to collect them must not look like the expected #150 failure: pytest applies an xfail mark to setup
    errors too, and the xfail below expects ``AssertionError``, so this fixture raises ``RuntimeError`` instead.
    """
    try:
        return _net_children_env_keys(af_bin, tmp_path_factory.mktemp("net-env"), NET_CALLER)
    except AssertionError as error:
        raise RuntimeError(f"the network-tool environment probe failed: {error}") from error


def test_network_tools_do_not_inherit_git_curl_or_unlisted_caller_variables(net_children_keys: dict[str, set[str]]):
    """원장 해당 없음 — #150·설계 §32.x `feat/1b-skill-sources`(`skill_source.rs` `NET_ENV`): 네트워크 git·curl 자식은 호출자 환경에서 프록시·CA·ssh agent 목록만 물려받는다 — `GIT_DIR`·`CURL_HOME`·임의 변수는 자식에 닿지 않는다(양성 대조: 허용 목록의 변수는 닿는다)."""
    for tool, keys in net_children_keys.items():
        assert not keys & set(NET_LEAKS), (tool, sorted(keys & set(NET_LEAKS)))
        assert set(NET_KEPT) <= keys, (tool, "the probe does not see the proxy/CA/agent variables the child keeps", sorted(keys))
        assert {"PATH", "LC_ALL"} <= keys
        assert keys <= NET_ALLOWED[tool] | NET_ENV, (tool, sorted(keys - NET_ALLOWED[tool] - NET_ENV))


def test_network_tools_carry_exactly_the_kept_caller_variables_plus_xdg_config_home_and_user_today(
        net_children_keys: dict[str, set[str]]):
    """원장 해당 없음 — #150·설계 §32.x `feat/1b-skill-sources`: 오늘의 동작을 그대로 고정한다 — 네트워크 자식의 환경 키는 호출자가 준 것 중 `NET_KEPT`에 `XDG_CONFIG_HOME`·`USER`를 더한 집합이고(그 밖의 호출자 변수는 없다), 나머지는 제어기가 고정한 변수뿐이다. 둘이 사라지면 이 시험이 RED가 되어 아래 strict xfail과 함께 #150 결정을 알린다."""
    caller_keys = set(NET_CALLER)
    for tool, keys in net_children_keys.items():
        assert keys & caller_keys == set(NET_KEPT) | NET_COMMENT_VIOLATIONS, (tool, sorted(keys & caller_keys))
        assert keys - caller_keys <= NET_ALLOWED[tool], (tool, sorted(keys - caller_keys - NET_ALLOWED[tool]))


@pytest.mark.xfail(strict=True, raises=AssertionError, reason="#150: NET_ENV itself lists XDG_CONFIG_HOME and USER, "
                   "so the network tools inherit them although the comment says 'nothing else of the caller's'; "
                   "XPASSes only when NET_ENV stops passing them (then correct the comment or shrink the list, "
                   "and drop this xfail)")
def test_network_tools_inherit_nothing_beyond_proxy_ca_and_agent_as_the_comment_claims(
        net_children_keys: dict[str, set[str]]):
    """원장 해당 없음 — #150·설계 §32.x `feat/1b-skill-sources`(`NET_ENV` 주석 "the proxy, the CA bundle and the ssh agent — nothing else of the caller's"): 주석 문언대로 `XDG_CONFIG_HOME`·`USER`는 자식에 닿지 않아야 한다. 지금은 `NET_ENV` 목록이 둘을 포함해 닿으므로 strict xfail이다 — 자식 환경 수집(fixture)과 그 밖의 모든 단언은 위 일반 시험이 맡고, 여기서 실패할 수 있는 것은 아래 두 키 단언 하나뿐이며, `NET_ENV`가 두 키를 더 이상 넘기지 않을 때만 XPASS(strict라 실패로 보고)된다. 주석을 읽는 시험이 아니다."""
    for tool, keys in net_children_keys.items():
        assert not keys & NET_COMMENT_VIOLATIONS, (tool, sorted(keys & NET_COMMENT_VIOLATIONS))
