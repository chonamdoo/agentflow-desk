"""Managed user-tier skills (design §32.x `feat/178-managed-user-skills`, §6 `skill user`, §11 R14, §4.3 INV-8).

`af skill user put|remove|trust-key` are machine-grade verbs: they need no repository, installation or lease and
write only below the state root (`skills/`, `skills-managed.json`, `skills-trust.json`, `skills.lock`,
`skills.tmp/`). A release is a directory plus a signed envelope; the core verifies the Ed25519 signature against a
trust key a person registered, so a managed copy means "bytes a trusted key signed". The guards drive the real binary
and sign with an independent RFC 8032 signer (`skill_user_helpers`); nothing imports the implementation.
"""

from __future__ import annotations

import fcntl
import hashlib
import json
import os
import shutil
import socket
import subprocess
import threading
import time
from pathlib import Path

import boundary_helpers as bh
import install_helpers as ih
import ledger_fixture as lf
import skill_user_helpers as uh
import start_helpers as sh
from afdesk import harness

NAME = "qa-summary"
KIT_NAME = "domain-modeling"
TEAM_DECLARED = """schema: 1
skills:
  - {{name: house-rules, source: repo, path: .agent-flow/project-skills/house-rules{extra}}}
attach:
  core-stage1@1:
    work: [house-rules]
"""
HOUSE = "# project house rules\n"


def _home(tmp_path: Path) -> Path:
    home = tmp_path / "home"
    home.mkdir(exist_ok=True)
    return home


def _trust(af_bin: Path, home: Path, tmp_path: Path, seed: int = 1) -> dict:
    return uh.change(uh.user(af_bin, home, "trust-key", "add", str(uh.key_file(tmp_path, seed)), env=uh.HUMAN))


def _release(tmp_path: Path, name: str = NAME, version: str = "1.0.0", **kw) -> uh.Release:
    return uh.make_release(tmp_path / "releases", name, version, **kw)


def _put(af_bin: Path, home: Path, release: uh.Release, *, env: dict | None = None, code: int = 0,
         cwd: Path | None = None) -> dict:
    return uh.change(uh.put(af_bin, home, release, env=env, cwd=cwd), code)


def _skill(rp: bh.Repo, *args: str, cwd: Path | None = None, env: dict | None = None):
    return sh.af(rp, "skill", *args, cwd=cwd, extra_env=env)


def _check(rp: bh.Repo, code: int = 0) -> dict:
    return uh.change(_skill(rp, "check"), code)


def _codes(items: list[dict]) -> list[str]:
    return [i["code"] for i in items]


def _row(check: dict, name: str, node: str = "work") -> dict:
    return next(r for r in check["nodes"][node] if r["name"] == name)


def _project_skill(rp: bh.Repo, name: str, body: str = HOUSE, manifest: str | None = None) -> None:
    sh.write(rp.leader / ".agent-flow" / "project-skills" / name / "SKILL.md", body)
    if manifest is not None:
        sh.write(rp.leader / ".agent-flow" / "project-skills" / name / "manifest.yaml", manifest)


def _team(rp: bh.Repo, extra: str = "") -> None:
    sh.team(rp, TEAM_DECLARED.format(extra=extra))


def _abort(rp: bh.Repo, run: str) -> None:
    result = sh.af(rp, "abort", "--run", run)
    assert result.returncode == 0, result.stdout + result.stderr


def _pinned(rp: bh.Repo, run: str) -> dict:
    return sh.one(rp, run, "bundle.pinned")


def _snapshot(path: Path) -> dict:
    return ih.tree_state(path)


def _reset_state(home: Path) -> None:
    root = uh.state_root(home)
    for name in ("skills", "skills.tmp"):
        shutil.rmtree(root / name, ignore_errors=True)
    for pattern in ("skills-*", "skills.lock"):
        for path in root.glob(pattern):
            path.unlink()


def _crashing(n: int) -> dict:
    return {**uh.CI, "AF_TEST_INSTALL_FAIL_AT": str(n)}


def _crash_sweep(seam: Path, home: Path, args: tuple[str, ...], prepare):
    """Yield every n for which the n-th durable mutation of ``args`` fails (the process is gone from there on);
    ends at the first n for which the whole verb completes."""
    for n in range(1, 120):
        prepare()
        result = uh.user(seam, home, *args, env=_crashing(n))
        if result.returncode == 0:
            return
        assert result.returncode == 2 and "injected crash" in result.stdout + result.stderr, (n, result.stdout,
                                                                                               result.stderr)
        yield n
    raise AssertionError("the verb never completed")


def _crash_at(seam: Path, home: Path, args: tuple[str, ...], n: int) -> None:
    result = uh.user(seam, home, *args, env=_crashing(n))
    assert result.returncode == 2 and "injected crash" in result.stdout + result.stderr, (n, result.stdout)


def _first_crash_where(seam: Path, home: Path, args: tuple[str, ...], prepare, predicate) -> int:
    for n in _crash_sweep(seam, home, args, prepare):
        if predicate():
            return n
    raise AssertionError("no crash point leaves the expected state")


def _tree_matches_record(home: Path, name: str) -> None:
    directory = uh.state_root(home) / "skills" / name
    if not directory.exists():
        return
    entry = uh.record(home)["skills"][name]
    digests = [r["digest"] for r in (entry["current"], entry["pending"]) if r]
    assert uh.tree_digest(uh.tree_files(directory)) in digests, entry



def test_put_accepts_a_release_signed_by_a_trusted_key_and_the_next_start_pins_origin_managed(af_bin: Path,
                                                                                               tmp_path: Path):
    """원장 #100 — 유지(갱신 경로는 명시 동사 `put`뿐 — 새 릴리스가 조용히 들어오지 않는다) — 설계 §32.x `feat/178-managed-user-skills` 1·4·9(managed 출처·pin `source{kind: user, origin: managed, release, digest, signer, path}`·`custom`)."""
    rp = sh.setup(af_bin, tmp_path)
    key = _trust(af_bin, rp.home, tmp_path)
    assert key["status"] == "added" and key["id"] == uh.key_id(uh.public_key(uh.seed_of(1)))
    release = _release(tmp_path, files=uh.skill_files(NAME, "1.0.0", {"manifest.yaml": "inject: [references/note.md]\n"}))
    done = _put(af_bin, rp.home, release)
    assert (done["change"], done["verb"], done["name"], done["status"]) == ("skill_user", "put", NAME, "put")
    assert (done["release"], done["digest"], done["signer"]) == (release.release, release.digest, release.signer)
    assert done["previous"] is None and done["warnings"] == [] and done["errors"] == []
    root = uh.state_root(rp.home)
    assert uh.tree_files(root / "skills" / NAME) == release.files
    assert all(p.stat().st_mode & 0o777 == 0o644 for p in (root / "skills" / NAME).rglob("*") if p.is_file())
    for state_file in ("skills-managed.json", "skills-trust.json"):
        assert (root / state_file).stat().st_mode & 0o777 == 0o600, state_file
    entry = uh.record(rp.home)["skills"][NAME]
    assert entry["pending"] is None and entry["removing"] is False
    assert (entry["current"]["release"], entry["current"]["digest"]) == (release.release, release.digest)
    assert json.loads(entry["current"]["envelope"]) == release.envelope

    before = _snapshot(root)
    again = _put(af_bin, rp.home, release)
    assert again["status"] == "same" and _snapshot(root) == before

    assert uh.change(_skill(rp, "attach", NAME, "--node", "work"))["errors"] == []
    row = _row(_check(rp), NAME)
    assert row["tier"] == "user" and row["sha256"] == hashlib.sha256(release.files["SKILL.md"]).hexdigest()
    assert (row["origin"], row["release"], row["signer"]) == ("managed", release.release, release.signer)
    body, _ = sh.ok_start(rp)
    pin = _pinned(rp, body["run"])["skills"][NAME]
    assert pin["tier"] == "user" and pin["eval_status"] == "custom"
    assert pin["source"] == {"kind": "user", "path": f"skills/{NAME}", "origin": "managed",
                             "release": release.release, "digest": release.digest, "signer": release.signer}
    assert str(rp.home) not in json.dumps(pin)


def test_put_killed_at_each_step_converges_on_rerun_and_never_v23s_a_declared_name(af_bin: Path, tmp_path: Path):
    """원장 #89 — 유지(풀 수 없는 상태 표지로 복구를 막지 않는다: 중단 수렴은 같은 verb 재실행 또는 아무 일 없이, 사람의 파일 편집 0) — 설계 §32.x `feat/178-managed-user-skills` 4 중단 수렴(INV-9)·연속 중단 수열. 중단 지점은 모든 내구 변경(`AF_TEST_INSTALL_FAIL_AT`, 기존 seam)이다."""
    seam = harness.seam_af_bin()
    rp = sh.setup(af_bin, tmp_path)
    _project_skill(rp, NAME)
    sh.team(rp, TEAM_DECLARED.format(extra="").replace("house-rules", NAME))
    home = rp.home
    v1, v2, v3 = (_release(tmp_path, version=v) for v in ("1.0.0", "2.0.0", "3.0.0"))
    other = _release(tmp_path, "other-skill", "1.0.0")
    root = uh.state_root(home)

    def put_args(release: uh.Release) -> tuple[str, ...]:
        return "put", NAME, "--from", str(release.directory), "--signature", str(release.signature)

    def fresh(previous: uh.Release | None = None) -> None:
        _reset_state(home)
        _trust(af_bin, home, tmp_path)
        if previous:
            _put(af_bin, home, previous)

    def settled(release: uh.Release) -> None:
        assert uh.tree_files(root / "skills" / NAME) == release.files
        entry = uh.record(home)["skills"][NAME]
        assert entry["pending"] is None and entry["removing"] is False
        assert entry["current"]["release"] == release.release
        assert uh.leftovers(home) == []

    def no_v23() -> None:
        checked = _check(rp)
        assert "V23" not in _codes(checked["errors"]) and checked["errors"] == []
        started, _ = sh.ok_start(rp)
        _abort(rp, started["run"])

    def rerun_converges(release: uh.Release) -> None:
        if (root / "skills-managed.json").exists():
            _tree_matches_record(home, NAME)
        no_v23()
        assert _put(af_bin, home, release)["status"] in ("put", "same")
        settled(release)
        no_v23()

    def entry() -> dict | None:
        try:
            return uh.record(home)["skills"].get(NAME)
        except (OSError, ValueError):
            return None

    def tree() -> str | None:
        directory = root / "skills" / NAME
        return uh.tree_digest(uh.tree_files(directory)) if directory.exists() else None

    def applied_not_promoted(release: uh.Release):
        return lambda: (entry() or {}).get("pending") is not None and (entry()["pending"]["release"] == release.release
                                                                      and tree() == release.digest)

    def written_not_applied(release: uh.Release, tree_of: uh.Release):
        return lambda: ((entry() or {}).get("pending") or {}).get("release") == release.release and tree() == tree_of.digest

    for previous in (None, v1):
        points = 0
        for _ in _crash_sweep(seam, home, put_args(v2), lambda: fresh(previous)):
            points += 1
            rerun_converges(v2)
        assert points >= 8, points

    swapped = _first_crash_where(seam, home, put_args(v2), lambda: fresh(v1), applied_not_promoted(v2))
    pending_only = _first_crash_where(seam, home, put_args(v3), lambda: (fresh(v1), _crash_at(
        seam, home, put_args(v2), swapped)), written_not_applied(v3, v2))

    fresh(v1)
    _crash_at(seam, home, put_args(v2), swapped)
    _tree_matches_record(home, NAME)
    no_v23()
    _crash_at(seam, home, put_args(v3), pending_only)
    _tree_matches_record(home, NAME)
    assert uh.record(home)["skills"][NAME]["current"]["release"] == v2.release
    no_v23()
    _put(af_bin, home, v3)
    settled(v3)

    fresh(v1)
    _crash_at(seam, home, put_args(v2), swapped)
    uh.change(uh.user(af_bin, home, "trust-key", "remove", uh.key_id(uh.public_key(uh.seed_of(1))), env=uh.HUMAN))
    assert uh.record(home)["skills"][NAME]["current"]["release"] == v2.release
    assert uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))["status"] == "removed"
    assert not (root / "skills" / NAME).exists() and NAME not in uh.record(home)["skills"]
    assert uh.leftovers(home) == []

    fresh(v1)
    _crash_at(seam, home, put_args(v2), swapped)
    assert _put(af_bin, home, other)["status"] == "put"
    assert uh.record(home)["skills"][NAME]["current"]["release"] == v2.release
    assert uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))["status"] == "removed"

    v2_pending = _first_crash_where(seam, home, put_args(v2), lambda: fresh(v1), written_not_applied(v2, v1))
    fresh(v1)
    _crash_at(seam, home, put_args(v2), v2_pending)
    assert uh.record(home)["skills"][NAME]["pending"]["release"] == v2.release
    assert _put(af_bin, home, v2)["status"] == "put"
    settled(v2)
    fresh(v1)
    _crash_at(seam, home, put_args(v2), v2_pending)
    assert uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))["status"] == "removed"
    assert uh.leftovers(home) == []

    remove_args = ("remove", NAME)
    removals = 0
    for _ in _crash_sweep(seam, home, remove_args, lambda: fresh(v1)):
        removals += 1
        no_v23()
        done = uh.change(uh.user(af_bin, home, *remove_args, env=uh.CI))
        assert done["status"] in ("removed", "absent"), done
        assert not (root / "skills" / NAME).exists() and NAME not in uh.record(home)["skills"]
        assert uh.leftovers(home) == []
    assert removals >= 4, removals

    def marked() -> bool:
        return (entry() or {}).get("removing") is True and tree() is not None

    def moved() -> bool:
        return (entry() or {}).get("removing") is True and tree() is None

    marked_at = _first_crash_where(seam, home, remove_args, lambda: fresh(v1), marked)
    moved_at = _first_crash_where(seam, home, remove_args, lambda: fresh(v1), moved)
    fresh(v1)
    _crash_at(seam, home, remove_args, marked_at)
    _tree_matches_record(home, NAME)
    assert _put(af_bin, home, v3)["status"] == "put"
    settled(v3)
    assert uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))["status"] == "removed"

    fresh(v1)
    _crash_at(seam, home, remove_args, moved_at)
    assert not (root / "skills" / NAME).exists()
    listed = uh.change(_skill(rp, "list", "--json"))
    assert "제거 중(중단됨)" in json.dumps(listed, ensure_ascii=False)
    assert _put(af_bin, home, v3)["status"] == "put"
    settled(v3)

    def corrupted() -> None:
        fresh(v1)
        (root / "skills-managed.json").write_text("{broken", encoding="utf-8")

    corrupted()
    no_v23()
    refused = uh.change(uh.put(af_bin, home, v2, env=uh.CI), 2)
    assert "hand-placed" in refused["errors"][0]["message"]
    for _ in _crash_sweep(seam, home, put_args(v1), corrupted):
        if entry() is not None:
            _tree_matches_record(home, NAME)
        no_v23()
        assert _put(af_bin, home, v1)["status"] in ("put", "same")
        settled(v1)
        no_v23()


def test_put_refuses_an_invalid_signature_and_writes_nothing(af_bin: Path, tmp_path: Path):
    """원장 #64 — 유지(검증되지 않은 skill source는 fail-closed: 서명 한 바이트 변조도 rc 2·쓰기 0; 원장이 인용하는 v1 guard는 kit metadata 절만 시험해 이 절은 신규 guard만 고정) — 설계 §32.x `feat/178-managed-user-skills` 4 ⑤."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    before = _snapshot(home)

    def flip_signature(env: dict) -> None:
        sig = bytearray.fromhex(env["sig"])
        sig[10] ^= 1
        env["sig"] = sig.hex()

    def swap_digest(env: dict) -> None:
        env["manifest"]["files"][0]["sha256"] = "0" * 64

    def bump_version(env: dict) -> None:
        env["manifest"]["version"] = "1.0.1"

    def grow_size(env: dict) -> None:
        env["manifest"]["files"][1]["size"] += 1

    for mutate in (flip_signature, swap_digest, bump_version, grow_size):
        release = _release(tmp_path, version="1.0.0", mutate=mutate)
        refused = uh.change(uh.put(af_bin, home, release, env=uh.HUMAN), 2)
        assert refused["status"] == "refused" and refused["errors"][0]["code"] == "signature", (
            mutate.__name__, refused)
        assert _snapshot(home) == before, mutate.__name__


def test_put_refuses_a_signer_that_is_not_trusted(af_bin: Path, tmp_path: Path):
    """원장 #64 — 유지(신뢰 키 밖 서명은 fail-closed, 비사람 주체에도 완화 경로 없음) — 설계 §32.x `feat/178-managed-user-skills` 2·4 ④."""
    home = _home(tmp_path)
    release = _release(tmp_path, seed=2)
    before = _snapshot(home)
    none_yet = uh.change(uh.put(af_bin, home, release, env=uh.CI), 2)
    assert none_yet["errors"][0]["code"] == "signer" and "not a trusted key" in none_yet["errors"][0]["message"]
    assert _snapshot(home) == before
    _trust(af_bin, home, tmp_path, seed=1)
    before = _snapshot(home)
    for env in (uh.CI, uh.HUMAN):
        refused = uh.change(uh.put(af_bin, home, release, env=env), 2)
        assert refused["errors"][0]["code"] == "signer" and release.signer in refused["errors"][0]["message"]
    assert _snapshot(home) == before


def test_put_of_identical_bytes_signed_by_another_key_is_put_not_same(af_bin: Path, tmp_path: Path):
    """원장 #100 — 유지(같은 바이트라도 서명자가 다르면 기록을 갱신 — 세탁이 아니라 신뢰 사슬의 교체) — 설계 §32.x `feat/178-managed-user-skills` 4 (iii)."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path, seed=1)
    _trust(af_bin, home, tmp_path, seed=2)
    first = _release(tmp_path, seed=1)
    second = uh.make_release(tmp_path / "second", NAME, "1.0.0", seed=2, files=first.files)
    assert first.digest == second.digest and first.signer != second.signer
    assert _put(af_bin, home, first)["status"] == "put"
    swapped = _put(af_bin, home, second)
    assert swapped["status"] == "put" and swapped["signer"] == second.signer
    current = uh.record(home)["skills"][NAME]["current"]
    assert current["signer"] == second.signer and json.loads(current["envelope"]) == second.envelope
    assert _put(af_bin, home, second)["status"] == "same"


def test_non_human_put_without_a_valid_signature_is_refused(af_bin: Path, tmp_path: Path):
    """원장 #64 — 유지(비사람 주체의 서명 없음·불량은 거부; 사람도 예외가 아니다) — 설계 §32.x `feat/178-managed-user-skills` 7(서명 검사는 모든 주체에 적용)."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    release = _release(tmp_path)
    before = _snapshot(home)
    missing = tmp_path / "no-such.sig"
    garbage = tmp_path / "garbage.sig"
    garbage.write_text("not json", encoding="utf-8")
    unsigned = tmp_path / "unsigned.sig"
    unsigned.write_text(json.dumps({**release.envelope, "sig": "0" * 128}), encoding="utf-8")
    extra_key = tmp_path / "extra.sig"
    extra_key.write_text(json.dumps({**release.envelope, "note": "x"}), encoding="utf-8")
    for env in (uh.CI, uh.HUMAN):
        for signature in (missing, garbage, unsigned, extra_key):
            result = uh.user(af_bin, home, "put", NAME, "--from", str(release.directory), "--signature",
                             str(signature), env=env)
            assert result.returncode == 2, (env, signature, result.stdout + result.stderr)
            assert uh.change(result, 2)["status"] == "refused"
    assert _snapshot(home) == before


def test_a_worker_scope_is_refused_for_every_user_skill_verb(af_bin: Path, tmp_path: Path):
    """원장 #152 — 유지(채택·신뢰 기록은 worker가 쓸 수 없다: `skill user put|remove|trust-key add|remove`는 worker 범위에서 거부, env 위조로 넘지 못한다) — 설계 §32.x `feat/178-managed-user-skills` 7."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    release = _release(tmp_path)
    _put(af_bin, home, release)
    scope = uh.user(af_bin, home, "trust-key", "list", env=uh.CI)
    assert scope.returncode == 0
    ih.run(af_bin, "scope", "init", "--grade", "C", cwd=home, home=home)
    leaf = {"AF_SCOPE_LEAF": "worker-1", "CLAUDECODE": "1", "AF_HUMAN_SURFACE": "1"}
    other = _release(tmp_path, "other-skill", "1.0.0")
    key = uh.key_file(tmp_path, 2)
    before = _snapshot(uh.state_root(home))
    attempts = [
        ("put", other.name, "--from", str(other.directory), "--signature", str(other.signature)),
        ("remove", NAME),
        ("trust-key", "add", str(key)),
        ("trust-key", "remove", release.signer),
    ]
    for args in attempts:
        result = uh.user(af_bin, home, *args, env=leaf)
        refused = uh.change(result, 2)
        assert refused["status"] == "refused" and refused["errors"][0]["code"] == "principal", (args, refused)
        assert "forbidden_in_leaf" in refused["errors"][0]["message"], (args, refused)
    assert _snapshot(uh.state_root(home)) == before
    assert (uh.state_root(home) / "skills" / NAME).is_dir()
    assert uh.change(uh.user(af_bin, home, "trust-key", "list", "--json", env=leaf))["keys"][0]["id"] == release.signer


def test_trust_key_add_and_remove_are_human_only(af_bin: Path, tmp_path: Path):
    """원장 #152 — 유지(신뢰 기록의 쓰기는 사람의 단계 — `check_apply_principal`의 같은 거부) — 설계 §32.x `feat/178-managed-user-skills` 2·7."""
    home = _home(tmp_path)
    key = uh.key_file(tmp_path, 1)
    refused = uh.change(uh.user(af_bin, home, "trust-key", "add", str(key), env=uh.CI), 2)
    assert refused["status"] == "refused" and refused["errors"][0]["code"] == "principal"
    assert "CI" in refused["errors"][0]["message"]
    assert not (uh.state_root(home) / "skills-trust.json").exists()
    added = uh.change(uh.user(af_bin, home, "trust-key", "add", str(key), env=uh.HUMAN))
    assert added["status"] == "added" and len(added["id"]) == 16 and added["ed25519"] == uh.public_key(uh.seed_of(1)).hex()
    assert uh.change(uh.user(af_bin, home, "trust-key", "add", str(key), env=uh.HUMAN))["status"] == "same"
    for env in (uh.CI, uh.HUMAN, {}):
        listed = uh.change(uh.user(af_bin, home, "trust-key", "list", "--json", env=env))
        assert listed["keys"] == [{"id": added["id"], "ed25519": added["ed25519"]}]
    text = uh.user(af_bin, home, "trust-key", "list", env=uh.CI)
    assert text.returncode == 0 and added["id"] in text.stdout
    denied = uh.change(uh.user(af_bin, home, "trust-key", "remove", added["id"], env=uh.CI), 2)
    assert denied["status"] == "refused" and denied["errors"][0]["code"] == "principal"
    assert "CI" in denied["errors"][0]["message"]
    assert uh.change(uh.user(af_bin, home, "trust-key", "list", "--json", env=uh.CI))["keys"]
    gone = uh.change(uh.user(af_bin, home, "trust-key", "remove", added["id"], env=uh.HUMAN))
    assert gone["status"] == "removed" and gone["affected"] == []
    assert uh.change(uh.user(af_bin, home, "trust-key", "remove", added["id"], env=uh.HUMAN))["status"] == "absent"
    for text in ("af-skill-key/1 ed25519 " + "0" * 64 + "\n", f"af-skill-key/1 ed25519 {'A' * 64}\n",
                 f"af-skill-key/1 ed25519 {uh.public_key(uh.seed_of(1)).hex()}", "af-skill-key/1 ed25519 01" + "00" * 31 + "\n"):
        bad = uh.user(af_bin, home, "trust-key", "add", str(uh.key_file(tmp_path, 9, text)), env=uh.HUMAN)
        assert uh.change(bad, 2)["status"] == "refused", text


def test_put_is_atomic_and_only_the_next_start_sees_it(af_bin: Path, tmp_path: Path):
    """원장 #100 — 유지(교체 중 읽는 쪽은 새 트리 전체 또는 옛 트리 전체만 본다 — v1 `test_concurrent_refresh_never_exposes_staging_or_mutates_active_reader` 이관) — 설계 §32.x `feat/178-managed-user-skills` 4 (v)·6(공유 잠금)."""
    rp = sh.setup(af_bin, tmp_path)
    _trust(af_bin, rp.home, tmp_path)
    manifest = "inject: [references/note.md]\n"
    releases = [
        _release(tmp_path, version=f"{k}.0.0", files=uh.skill_files(NAME, f"{k}.0.0", {"manifest.yaml": manifest}))
        for k in (1, 2)
    ]
    _put(af_bin, rp.home, releases[0])
    assert uh.change(_skill(rp, "attach", NAME, "--node", "work"))["errors"] == []
    stop = threading.Event()

    failures: list[str] = []

    def churn() -> None:
        k = 0
        while not stop.is_set():
            k += 1
            result = uh.put(af_bin, rp.home, releases[k % 2], env=uh.CI)
            if result.returncode != 0:
                failures.append(result.stdout + result.stderr)

    worker = threading.Thread(target=churn)
    worker.start()
    seen = set()
    try:
        for _ in range(6):
            started = sh.start(rp)
            assert started.returncode == 0, started.stdout + started.stderr
            body = sh.report(started)
            pin = _pinned(rp, body["run"])["skills"][NAME]
            by_version = {
                r.version: (hashlib.sha256(r.files["SKILL.md"]).hexdigest(),
                            hashlib.sha256(r.files["references/note.md"]).hexdigest())
                for r in releases
            }
            version = next(v for v, (body_sha, _) in by_version.items() if body_sha == pin["sha256"])
            assert pin["inject"][0]["sha256"] == by_version[version][1], (version, pin)
            assert pin["source"]["release"] == f"{NAME}@{version}"
            seen.add(version)
            _abort(rp, body["run"])
    finally:
        stop.set()
        worker.join()
    assert failures == [] and seen


def test_start_waits_up_to_five_seconds_for_the_user_skills_lock_then_proceeds_or_refuses(af_bin: Path,
                                                                                         tmp_path: Path):
    """원장 #112 — 유지(유추: 잠금 경합만 한도 안에서 기다리고 다른 오류는 재시도하지 않는다 — `start`의 공유 잠금 ≤ 5 s, 초과 rc 2) — 설계 §32.x `feat/178-managed-user-skills` 6."""
    rp = sh.setup(af_bin, tmp_path)
    root = uh.state_root(rp.home)
    root.mkdir(parents=True, exist_ok=True)
    lock_path = root / "skills.lock"
    lock_path.touch()

    def hold(seconds: float) -> threading.Thread:
        held = threading.Event()

        def run() -> None:
            with open(lock_path, "a+") as handle:
                fcntl.flock(handle, fcntl.LOCK_EX)
                held.set()
                time.sleep(seconds)

        thread = threading.Thread(target=run)
        thread.start()
        assert held.wait(5)
        return thread

    holder = hold(1.5)
    began = time.monotonic()
    body, _ = sh.ok_start(rp)
    assert time.monotonic() - began >= 1.0
    holder.join()
    _abort(rp, body["run"])

    holder = hold(9)
    before = sh.residue(rp)
    results: dict[str, tuple[subprocess.CompletedProcess[str], float]] = {}

    def timed(label: str, call) -> None:
        began_at = time.monotonic()
        results[label] = (call(), time.monotonic() - began_at)

    threads = [threading.Thread(target=timed, args=("start", lambda: sh.start(rp))),
               threading.Thread(target=timed, args=("check", lambda: _skill(rp, "check")))]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    holder.join()
    started, took = results["start"]
    refusal = sh.refused(started)
    assert refusal["refused"] == "user_skills_busy" and "user skills are being updated — retry" in refusal["message"]
    assert 4.5 <= took < 8.5, took
    checked, check_took = results["check"]
    assert checked.returncode == 2 and "user skills are being updated" in checked.stdout + checked.stderr
    assert 4.5 <= check_took < 8.5, check_took
    assert sh.residue(rp) == before
    again, _ = sh.ok_start(rp)
    _abort(rp, again["run"])


def test_an_active_run_keeps_its_bundle_when_user_skills_change(af_bin: Path, tmp_path: Path):
    """원장 #224 — 유지(run은 생성 때 pin한 입력으로만 재개된다 — `put`·`remove`·`trust-key remove`는 진행 중 run의 번들·pin을 바꾸지 않는다; v1 `test_refresh_picks_up_the_moved_ref` 이관) — 설계 §32.x `feat/178-managed-user-skills` 6·10(INV-8)."""
    rp = sh.setup(af_bin, tmp_path)
    key = _trust(af_bin, rp.home, tmp_path)
    v1, v2 = _release(tmp_path, version="1.0.0"), _release(tmp_path, version="2.0.0")
    _put(af_bin, rp.home, v1)
    assert uh.change(_skill(rp, "attach", NAME, "--node", "work"))["errors"] == []
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp)))
    run, ws = body["run"], sh.ws_of(body)
    sh.to_work(rp, run, ws=ws)
    emitted = sh.of_type(rp, run, "render.emitted")[-1]["payload"]
    rendered = (rp.common / "agent-flow" / emitted["render_ref"]["path"]).read_bytes()
    assert v1.files["SKILL.md"] in rendered and v2.files["SKILL.md"] not in rendered
    token = sh.attempt_token(rp, run)
    pinned_before = _pinned(rp, run)
    listed_before = uh.change(_skill(rp, "list", "--run", run, "--json"))
    copy = lf.run_dir(rp.common, run) / "bundle" / f"skill-{NAME}.md"
    assert copy.read_bytes() == v1.files["SKILL.md"]
    for step in ("put", "trust-key remove", "remove"):
        if step == "put":
            _put(af_bin, rp.home, v2)
        elif step == "trust-key remove":
            uh.change(uh.user(af_bin, rp.home, "trust-key", "remove", key["id"], env=uh.HUMAN))
        else:
            assert uh.change(uh.user(af_bin, rp.home, "remove", NAME, env=uh.CI))["status"] == "removed"
        assert _pinned(rp, run) == pinned_before, step
        assert copy.read_bytes() == v1.files["SKILL.md"], step
        assert uh.change(_skill(rp, "list", "--run", run, "--json")) == listed_before, step
        cont = sh.cont(rp, run)
        assert cont.returncode == 0 and sh.report(cont)["decision"] == {"decision": "render"}, (step, cont.stdout + cont.stderr)
        rendered_now = sh.af(rp, "render", "--task", "t1", "--run", run, extra_env={"AF_ATTEMPT_TOKEN": token})
        assert rendered_now.returncode == 0 and rendered_now.stdout.encode() == rendered, step
        status = sh.af(rp, "status", "--run", run)
        assert status.returncode == 0, status.stdout + status.stderr
    _abort(rp, run)


def test_put_neither_waits_for_nor_refuses_an_active_run(af_bin: Path, tmp_path: Path):
    """원장 #15 — 유지(`skill user *`는 저장소 범위가 아니라 linked worktree·비 git cwd·설치본 없음에서도 같고 worktree에는 아무것도 쓰지 않는다) · #87 — 유지(유추: 활성 run이 있어도·blocked여도 이 verb는 막히지 않는다) — 설계 §32.x `feat/178-managed-user-skills` 6."""
    rp = sh.setup(af_bin, tmp_path)
    _trust(af_bin, rp.home, tmp_path)
    body, _ = sh.ok_start(rp)
    ws = sh.ws_of(body)
    outside = tmp_path / "not-a-repo"
    outside.mkdir()
    bare_home = tmp_path / "bare-home"
    bare_home.mkdir()
    leader_before, ws_before = _snapshot(rp.leader), _snapshot(ws)
    for k, cwd in enumerate((rp.leader, ws, outside)):
        release = _release(tmp_path, f"from-cwd-{k}", "1.0.0")
        done = _put(af_bin, rp.home, release, cwd=cwd)
        assert done["status"] == "put"
        assert uh.change(uh.user(af_bin, rp.home, "remove", release.name, env=uh.CI, cwd=cwd))["status"] == "removed"
    assert _snapshot(rp.leader) == leader_before and _snapshot(ws) == ws_before
    assert not (ws / "skills").exists() and not (outside / "skills").exists()
    bare_trust = tmp_path / "bare"
    bare_trust.mkdir()
    assert uh.change(uh.user(af_bin, bare_home, "trust-key", "add", str(uh.key_file(bare_trust)), env=uh.HUMAN))
    assert _put(af_bin, bare_home, _release(bare_trust, "alone", "1.0.0"), cwd=outside)["status"] == "put"
    assert not (bare_home / ".git").exists() and sorted(p.name for p in outside.iterdir()) == []
    _abort(rp, body["run"])


def test_staging_cleanup_racing_a_new_put_retries_with_a_new_nonce(af_bin: Path, tmp_path: Path):
    """원장 #89 — 유지(잔재 정리가 진행 중인 put의 스테이징을 지워도 사람의 조치 없이 새 nonce로 처음부터 다시 — 소유 표지 flock 전의 창; 결정적 재현은 `crates/af-install/src/user_skills.rs`의 단위 시험) — 설계 §32.x `feat/178-managed-user-skills` 4(inode 재확인·nonce 재시도, N2)."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    releases = [_release(tmp_path, f"racer-{k}", "1.0.0") for k in range(6)]
    sweepers_stop = threading.Event()
    failures: list[str] = []

    def sweep() -> None:
        while not sweepers_stop.is_set():
            result = uh.user(af_bin, home, "remove", "nothing-here", env=uh.CI)
            if result.returncode != 0:
                failures.append(result.stdout + result.stderr)

    def install(release: uh.Release) -> None:
        for _ in range(4):
            result = uh.put(af_bin, home, release, env=uh.CI)
            if result.returncode != 0:
                failures.append(result.stdout + result.stderr)
            uh.user(af_bin, home, "remove", release.name, env=uh.CI)

    sweepers = [threading.Thread(target=sweep) for _ in range(3)]
    installers = [threading.Thread(target=install, args=(r,)) for r in releases]
    for thread in sweepers + installers:
        thread.start()
    for thread in installers:
        thread.join()
    sweepers_stop.set()
    for thread in sweepers:
        thread.join()
    assert failures == []
    final = _release(tmp_path, "settled", "1.0.0")
    assert _put(af_bin, home, final)["status"] == "put"
    assert uh.leftovers(home) == []
    assert sorted(uh.record(home)["skills"]) == ["settled"]


def test_lost_names_whose_directory_is_gone_are_dropped_and_a_removing_entry_is_shown_then_completed(
        af_bin: Path, tmp_path: Path):
    """원장 #125 — 유지(읽히지 않는 기록은 빈 값으로 읽지 않는다 — 출처 불명 이름은 `lost`로 남고 디렉터리가 없어지면 쓰는 verb가 잠금 아래 지운다) · #89 — 유지(`removing` 잔재는 표시되고 재실행이 끝낸다) — 설계 §32.x `feat/178-managed-user-skills` 1·4 (i) ㉰·5."""
    seam = harness.seam_af_bin()
    rp = sh.setup(af_bin, tmp_path)
    home = rp.home
    _trust(af_bin, home, tmp_path)
    first = _release(tmp_path, "first-skill", "1.0.0")
    _put(af_bin, home, first)
    (uh.state_root(home) / "skills-managed.json").write_text("{not json", encoding="utf-8")
    assert uh.change(_skill(rp, "attach", "first-skill", "--node", "work"))["errors"] == []
    broken = _check(rp)
    assert [(w["code"], w.get("reason")) for w in broken["warnings"] if w["code"] == "W-S10"] == [
        ("W-S10", "record_unreadable")]
    assert _row(broken, "first-skill")["tier"] == "user"
    assert _put(af_bin, home, _release(tmp_path, "second-skill", "1.0.0"))["status"] == "put"
    assert (uh.state_root(home) / "skills-managed.json.corrupt-1").read_text("utf-8") == "{not json"
    assert uh.record(home)["lost"] == ["first-skill"]
    lost = _check(rp)
    assert [w.get("reason") for w in lost["warnings"] if w["code"] == "W-S10"] == ["record_unreadable"]
    shutil.rmtree(uh.state_root(home) / "skills" / "first-skill")
    assert _put(af_bin, home, _release(tmp_path, "third-skill", "1.0.0"))["status"] == "put"
    assert uh.record(home)["lost"] == []

    marked = _release(tmp_path, NAME, "1.0.0")
    moved_at = _first_crash_where(
        seam, home, ("remove", NAME), lambda: (_reset_state(home), _trust(af_bin, home, tmp_path), _put(af_bin, home, marked)),
        lambda: not (uh.state_root(home) / "skills" / NAME).exists() and uh.record(home)["skills"].get(NAME, {}).get("removing") is True)
    _crash_at(seam, home, ("remove", NAME), moved_at)
    assert not (uh.state_root(home) / "skills" / NAME).exists()
    listed = uh.change(_skill(rp, "list", "--json"))
    assert listed["user_tier"]["removing"] == [{"name": NAME, "state": "제거 중(중단됨)"}]
    text = _skill(rp, "list")
    assert "제거 중(중단됨)" in text.stdout and NAME in text.stdout
    shown = _skill(rp, "show", NAME)
    assert "제거 중(중단됨)" in shown.stdout + shown.stderr
    assert sh.report(sh.af(rp, "status"))["user_skills_removing"] == [{"name": NAME, "state": "제거 중(중단됨)"}]
    done = uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))
    assert done["status"] == "removed" and NAME not in uh.record(home)["skills"]
    assert uh.change(_skill(rp, "list", "--json"))["user_tier"]["removing"] == []
    assert sh.report(sh.af(rp, "status"))["user_skills_removing"] == []
    assert uh.leftovers(home) == []



def test_v23_for_a_hand_placed_user_copy_names_its_exits(af_bin: Path, tmp_path: Path):
    """원장 #157 — 유지(손으로 둔·고친 user tier 사본은 af가 덮거나 지우지 않는다 — V23은 의도된 genesis 전 거부이고 메시지가 출구를 이름으로 적는다) — 설계 §32.x `feat/178-managed-user-skills` 1(V23 메시지)."""
    rp = sh.setup(af_bin, tmp_path)
    _project_skill(rp, "house-rules")
    _team(rp)
    sh.write(uh.state_root(rp.home) / "skills" / "house-rules" / "SKILL.md", "# my own\n")
    checked = _check(rp, 2)
    [v23] = [e for e in checked["errors"] if e["code"] == "V23"]
    for needle in ("edit/remove", "<state root>/skills/house-rules", "shadowable: true", "team declaration"):
        assert needle in v23["message"], v23
    refusal = sh.refused(sh.start(rp))
    assert refusal["refused"] == "declaration" and "<state root>/skills/house-rules" in refusal["message"]
    assert "shadowable: true" in refusal["message"]
    _team(rp, ", lock: true")
    [locked] = [e for e in _check(rp, 2)["errors"] if e["code"] == "V23"]
    assert "edit/remove" in locked["message"] and "<state root>/skills/house-rules" in locked["message"]
    assert "shadowable: true" not in locked["message"]
    assert (uh.state_root(rp.home) / "skills" / "house-rules" / "SKILL.md").read_text("utf-8") == "# my own\n"


def test_user_skills_lock_is_one_file_from_every_cwd_and_never_guessed(af_bin: Path, tmp_path: Path):
    """원장 #124 — 유지(잠금 경로는 상태 루트에서만 정하고 해석 실패를 다른 경로로 접어 상호배제를 없애지 않는다 — leader·linked worktree·비 git cwd가 같은 파일) — 설계 §32.x `feat/178-managed-user-skills` 6."""
    rp = sh.setup(af_bin, tmp_path)
    root = uh.state_root(rp.home)
    root.mkdir(parents=True, exist_ok=True)
    lock_path = root / "skills.lock"
    lock_path.touch()
    outside = tmp_path / "plain-dir"
    outside.mkdir()
    linked = ih.linked_worktree(rp.leader, tmp_path / "linked")
    results: dict[str, subprocess.CompletedProcess[str]] = {}

    def attempt(label: str, cwd: Path) -> None:
        results[label] = uh.user(af_bin, rp.home, "remove", "anything", cwd=cwd, env=uh.CI, timeout=40)

    with open(lock_path, "a+") as handle:
        fcntl.flock(handle, fcntl.LOCK_EX)
        threads = [threading.Thread(target=attempt, args=(label, cwd))
                   for label, cwd in (("leader", rp.leader), ("linked", linked), ("outside", outside))]
        began = time.monotonic()
        for thread in threads:
            thread.start()
        for thread in threads:
            thread.join()
        assert 9 <= time.monotonic() - began < 30
    for label, result in results.items():
        refused = uh.change(result, 2)
        assert refused["errors"][0]["code"] == "busy", label
    for cwd in (rp.leader, linked, outside):
        assert uh.change(uh.user(af_bin, rp.home, "remove", "anything", cwd=cwd, env=uh.CI))["status"] == "absent"
        assert not (cwd / "skills.lock").exists()
    stray = uh.user(af_bin, rp.home, "remove", "anything", cwd=outside,
                    env={**uh.CI, "AGENT_FLOW_STATE_ROOT": "relative/state"})
    assert uh.change(stray, 2)["errors"][0]["code"] == "state_root"
    assert sorted(p.name for p in outside.iterdir()) == []


def test_a_team_declared_name_ignores_the_managed_copy_with_a_warning(af_bin: Path, tmp_path: Path):
    """원장 #109 — 유지(배치 = 등록·attach는 별도 — 팀 선언 이름은 항상 팀이 이긴다; 같은 이름의 손 배치는 기존 규칙 V23 그대로) — 설계 §32.x `feat/178-managed-user-skills` 8(a)·W-S9."""
    rp = sh.setup(af_bin, tmp_path)
    _trust(af_bin, rp.home, tmp_path)
    _project_skill(rp, "house-rules")
    release = _release(tmp_path, "house-rules", "1.0.0")
    _put(af_bin, rp.home, release)
    for extra in ("", ", shadowable: true", ", lock: true"):
        _team(rp, extra)
        checked = _check(rp)
        assert checked["errors"] == []
        [w9] = [w for w in checked["warnings"] if w["code"] == "W-S9"]
        assert w9["message"] == ('skill "house-rules": managed user copy house-rules@1.0.0 ignored — '
                                 'declared by the team'), w9
        assert "W-S2" not in _codes(checked["warnings"]) and "W-S10" not in _codes(checked["warnings"])
        row = _row(checked, "house-rules")
        assert row["tier"] == "project" and row["sha256"] == hashlib.sha256(HOUSE.encode()).hexdigest()
        body, _ = sh.ok_start(rp)
        pin = _pinned(rp, body["run"])["skills"]["house-rules"]
        assert pin["tier"] == "project" and pin["source"].get("origin") != "managed"
        _abort(rp, body["run"])
    assert uh.change(uh.user(af_bin, rp.home, "remove", "house-rules", env=uh.CI))["status"] == "removed"
    sh.write(uh.state_root(rp.home) / "skills" / "house-rules" / "SKILL.md", "# hand placed\n")
    _team(rp)
    assert "V23" in _codes(_check(rp, 2)["errors"])


def test_a_locked_but_undeclared_dependency_name_ignores_the_managed_copy_with_w_s9(af_bin: Path, tmp_path: Path):
    """원장 #109 — 유지(`lock` 폐쇄 이름은 선언이 없어도 팀 몫 — managed 사본은 후보에서 빠지고 W-S9) — 설계 §32.x `feat/178-managed-user-skills` 8(a)."""
    rp = sh.setup(af_bin, tmp_path)
    _trust(af_bin, rp.home, tmp_path)
    _project_skill(rp, "house-rules", manifest="requires_skills: [dep-x]\n")
    _project_skill(rp, "dep-x", "# project dep\n")
    _team(rp, ", lock: true")
    _put(af_bin, rp.home, _release(tmp_path, "dep-x", "1.0.0"))
    checked = _check(rp)
    assert checked["errors"] == []
    assert [(w["code"], w["message"]) for w in checked["warnings"] if w["code"] == "W-S9"] == [
        ("W-S9", 'skill "dep-x": managed user copy dep-x@1.0.0 ignored — declared by the team')]
    assert [(r["name"], r["tier"]) for r in checked["nodes"]["work"]] == [("house-rules", "project"),
                                                                           ("dep-x", "project")]
    placed = uh.state_root(rp.home) / "skills" / "dep-x"
    shutil.rmtree(placed)
    sh.write(placed / "SKILL.md", "# placed\n")
    again = _check(rp, 2)
    assert "V23" in _codes(again["errors"]) and "shadowable: true" not in json.dumps(again["errors"])


def test_a_managed_copy_replacing_an_undeclared_kit_skill_is_custom_and_visible(af_bin: Path, tmp_path: Path):
    """원장 #101 — 유지(kit 원천은 하나다 — managed 사본은 kit 바이트를 바꾸지 않고 이름만 가리며 `custom`으로 status·list·pin에 드러난다) — 설계 §32.x `feat/178-managed-user-skills` 8(b)·9."""
    rp = sh.setup(af_bin, tmp_path)
    _trust(af_bin, rp.home, tmp_path)
    kit_sha = _row_of_kit(rp)
    release = _release(tmp_path, KIT_NAME, "1.0.0")
    _put(af_bin, rp.home, release)
    assert uh.change(_skill(rp, "attach", KIT_NAME, "--node", "work"))["errors"] == []
    checked = _check(rp)
    row = _row(checked, KIT_NAME)
    assert row["tier"] == "user" and row["origin"] == "managed" and row["sha256"] != kit_sha
    assert "managed user copy replaces kit skill" in json.dumps(row)
    [w2] = [w for w in checked["warnings"] if w["code"] == "W-S2"]
    assert "hides kit" in w2["message"]
    shown = uh.change(_skill(rp, "show", KIT_NAME))
    assert shown["shadows"] == ["kit"] and shown["eval_status"] == "custom"
    assert (shown["origin"], shown["release"], shown["signer"]) == ("managed", release.release, release.signer)
    body, _ = sh.ok_start(rp)
    pin = _pinned(rp, body["run"])["skills"][KIT_NAME]
    assert pin["shadows"] == ["kit"] and pin["eval_status"] == "custom" and pin["source"]["origin"] == "managed"
    card = sh.af(rp, "status", "--run", body["run"])
    assert "managed" in card.stdout and release.release in card.stdout
    _abort(rp, body["run"])
    assert uh.change(uh.user(af_bin, rp.home, "remove", KIT_NAME, env=uh.CI))["status"] == "removed"
    assert _row(_check(rp), KIT_NAME)["sha256"] == kit_sha


def _row_of_kit(rp: bh.Repo) -> str:
    assert uh.change(_skill(rp, "attach", KIT_NAME, "--node", "work"))["errors"] == []
    row = _row(_check(rp), KIT_NAME)
    assert row["tier"] == "kit"
    assert uh.change(_skill(rp, "detach", KIT_NAME, "--node", "work"))["errors"] == []
    return row["sha256"]



def test_put_refuses_unsafe_trees_and_budget_overflow(af_bin: Path, tmp_path: Path):
    """원장 #166 — 유지(frontmatter·manifest는 기존 단일 파서·스키마를 쓴다 — `put`이 받는 릴리스는 `start`가 그대로 읽는다) · #64 — 유지(검증되지 않은 트리는 fail-closed) — 설계 §32.x `feat/178-managed-user-skills` 4 ⑥⑧⑨·3-2·3-4."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    before = _snapshot(home)

    def refuse(release: uh.Release, code: str, needle: str) -> None:
        result = uh.change(uh.put(af_bin, home, release, env=uh.CI), 2)
        assert result["errors"][0]["code"] == code, (needle, result)
        assert needle in result["errors"][0]["message"], (needle, result)
        assert _snapshot(home) == before, needle

    def make(label: str, files: dict[str, bytes], **kw) -> uh.Release:
        return uh.make_release(tmp_path / label, NAME, "1.0.0", files=files, **kw)

    base = uh.skill_files(NAME, "1.0.0")
    linked = make("symlink", base)
    (linked.directory / "references" / "link.md").symlink_to(linked.directory / "SKILL.md")
    refuse(linked, "unsafe_tree", "symlink")
    refuse(make("outside", {**base, "README.md": b"x"}), "unsafe_tree", "outside the allowed tree")
    refuse(make("toobig", {**base, "assets/big.bin": b"x" * (1024 * 1024 + 1)}), "unsafe_tree", "file cap")
    refuse(make("v24", {**base, "SKILL.md": b"---\nname: qa-summary\n---\n" + b"x" * 33000}), "budget", "V24")
    refuse(make("count", {**base, **{f"references/n{k:02}.md": b"x" for k in range(65)}}), "budget", "64")
    refuse(make("large-companion", {**base, "references/big.md": b"x" * (256 * 1024 + 1)}), "budget", "256 KiB")
    refuse(make("binary", {**base, "references/b.bin": b"a\x00b"}), "budget", "plain UTF-8")
    refuse(make("sum", {**base, **{f"references/s{k}.md": b"y" * (200 * 1024) for k in range(6)}}), "budget", "1 MiB")
    refuse(make("latin", {**base, "SKILL.md": b"---\nname: qa-summary\n---\n\xff\xfe\n"}), "format", "UTF-8")
    refuse(make("name", {**base, "SKILL.md": b"---\nname: other-name\n---\nbody\n"}), "format", "other-name")
    refuse(make("bad-frontmatter", {**base, "SKILL.md": b"---\nname: qa-summary\n"}), "format", "frontmatter")
    refuse(make("manifest", {**base, "manifest.yaml": b"inject: not-a-list\n"}), "format", "inject")
    refuse(make("missing-inject", {**base, "manifest.yaml": b"inject: [references/missing.md]\n"}), "format",
           "references/missing.md")
    refuse(make("version", base, mutate=lambda e: e["manifest"].update(version="1.0")), "signature", "")
    bad_version = uh.make_release(tmp_path / "bad-version", NAME, "1.0", files=base)
    refuse(bad_version, "manifest", "MAJOR.MINOR.PATCH")
    refuse(uh.make_release(tmp_path / "bad-char", NAME, "1.0.0", files={**base, "references/a b.md": b"x"}),
           "manifest", "outside [A-Za-z0-9._/-]")
    order = ["references/note.md", "SKILL.md"]
    refuse(uh.make_release(tmp_path / "unsorted", NAME, "1.0.0", files=base, order=order), "manifest", "not sorted")
    duplicated = ["SKILL.md", "SKILL.md", "references/note.md"]
    refuse(uh.make_release(tmp_path / "dup", NAME, "1.0.0", files=base, order=duplicated), "manifest", "twice")
    wrong_name = uh.make_release(tmp_path / "wrong", "another-skill", "1.0.0")
    wrong = uh.user(af_bin, home, "put", NAME, "--from", str(wrong_name.directory), "--signature",
                    str(wrong_name.signature), env=uh.CI)
    assert uh.change(wrong, 2)["errors"][0]["code"] == "envelope" and _snapshot(home) == before


def test_put_refuses_a_release_whose_files_differ_from_the_signed_manifest(af_bin: Path, tmp_path: Path):
    """원장 #64 — 유지(서명된 매니페스트와 다른 트리는 fail-closed — 여분·누락·한 바이트 변조 거부) — 설계 §32.x `feat/178-managed-user-skills` 4 ⑦."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    base = uh.skill_files(NAME, "1.0.0")
    before = _snapshot(home)
    variants = {
        "extra": {**base, "references/extra.md": b"extra\n"},
        "missing": {k: v for k, v in base.items() if k != "references/note.md"},
        "changed": {**base, "references/note.md": base["references/note.md"] + b"!"},
        "same-size": {**base, "references/note.md": base["references/note.md"][:-2] + b"X\n"},
    }
    for label, on_disk in variants.items():
        release = uh.make_release(tmp_path / label, NAME, "1.0.0", files=base, on_disk=on_disk)
        refused = uh.change(uh.put(af_bin, home, release, env=uh.CI), 2)
        assert refused["errors"][0]["code"] == "manifest_mismatch", (label, refused)
        assert _snapshot(home) == before, label


def test_put_and_remove_never_touch_a_hand_placed_or_hand_edited_directory(af_bin: Path, tmp_path: Path):
    """원장 #4 — 유지(사용자가 손으로 둔 `skills/<name>/`은 덮지도 지우지도 않는다) · #157 — 유지(손 편집을 기록으로 세탁하지 않는다) — 설계 §32.x `feat/178-managed-user-skills` 1(c)·4 ⑩·5."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    release = _release(tmp_path)
    skill_dir = uh.state_root(home) / "skills" / NAME
    sh.write(skill_dir / "SKILL.md", "# mine\n")
    before = _snapshot(uh.state_root(home) / "skills")
    refused = uh.change(uh.put(af_bin, home, release, env=uh.HUMAN), 2)
    assert refused["errors"][0]["code"] == "refused" and "hand-placed — never overwritten" in refused["errors"][0]["message"]
    for env in (uh.CI, uh.HUMAN):
        assert uh.change(uh.user(af_bin, home, "remove", NAME, env=env), 2)["status"] == "refused"
    assert _snapshot(uh.state_root(home) / "skills") == before
    assert uh.leftovers(home) == []

    shutil.rmtree(skill_dir)
    for path, data in release.files.items():
        target = skill_dir / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    adopted = _put(af_bin, home, release)
    assert adopted["status"] == "put" and adopted["previous"]["origin"] == "placement"
    assert uh.record(home)["skills"][NAME]["current"]["digest"] == release.digest

    (skill_dir / "SKILL.md").write_bytes(release.files["SKILL.md"] + b"edited by hand\n")
    edited = _snapshot(skill_dir)
    newer = _release(tmp_path, version="2.0.0")
    assert uh.change(uh.put(af_bin, home, newer, env=uh.CI), 2)["status"] == "refused"
    for env in (uh.CI, uh.HUMAN):
        assert uh.change(uh.user(af_bin, home, "remove", NAME, env=env), 2)["status"] == "refused"
    assert _snapshot(skill_dir) == edited

    shutil.rmtree(skill_dir)
    skill_dir.symlink_to(tmp_path)
    for result in (uh.put(af_bin, home, newer, env=uh.CI), uh.user(af_bin, home, "remove", NAME, env=uh.HUMAN)):
        assert uh.change(result, 2)["status"] == "refused"
    assert skill_dir.is_symlink() and sorted(p.name for p in tmp_path.iterdir() if p.name == "SKILL.md") == []


def test_remove_deletes_only_a_pristine_managed_entry_and_is_idempotent(af_bin: Path, tmp_path: Path):
    """원장 #157 — 유지(무편집 managed 항목만 지운다 — 서명을 요구하지 않고 사람이 아닌 주체도 pristine 항목은 지울 수 있다) — 설계 §32.x `feat/178-managed-user-skills` 5 (1)(3)."""
    home = _home(tmp_path)
    _trust(af_bin, home, tmp_path)
    release = _release(tmp_path)
    _put(af_bin, home, release)
    gone = uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))
    assert (gone["status"], gone["release"], gone["digest"]) == ("removed", release.release, release.digest)
    assert not (uh.state_root(home) / "skills" / NAME).exists() and NAME not in uh.record(home)["skills"]
    assert uh.leftovers(home) == []
    for env in (uh.CI, uh.HUMAN):
        absent = uh.change(uh.user(af_bin, home, "remove", NAME, env=env))
        assert absent["status"] == "absent" and absent["errors"] == []
    assert uh.change(uh.user(af_bin, home, "remove", "never-existed", env=uh.CI))["status"] == "absent"
    empty = tmp_path / "empty-home"
    empty.mkdir()
    assert uh.change(uh.user(af_bin, empty, "remove", NAME, env=uh.CI))["status"] == "absent"
    assert not uh.state_root(empty).exists()


def test_remove_succeeds_after_trust_key_remove(af_bin: Path, tmp_path: Path):
    """원장 #157 — 유지(pristine managed는 서명자와 무관 — 신뢰 키를 철회한 뒤에도 `remove`로 지울 수 있다) — 설계 §32.x `feat/178-managed-user-skills` 1·2·5."""
    home = _home(tmp_path)
    key = _trust(af_bin, home, tmp_path)
    release = _release(tmp_path)
    _put(af_bin, home, release)
    revoked = uh.change(uh.user(af_bin, home, "trust-key", "remove", key["id"], env=uh.HUMAN))
    assert revoked["status"] == "removed" and revoked["affected"] == [{"name": NAME, "release": release.release}]
    assert (uh.state_root(home) / "skills" / NAME).is_dir()
    assert uh.change(uh.user(af_bin, home, "remove", NAME, env=uh.CI))["status"] == "removed"
    assert not (uh.state_root(home) / "skills" / NAME).exists()


def test_untrusted_signer_is_ignored_and_a_hand_edited_managed_copy_is_placement(af_bin: Path, tmp_path: Path):
    """원장 #157 — 유지(철회한 키로 서명된 바이트는 손 배치로 승격되지 않고 손 편집은 managed로 세탁되지 않는다 — W-S10 `reason`) — 설계 §32.x `feat/178-managed-user-skills` 1 (c)(d)."""
    rp = sh.setup(af_bin, tmp_path)
    key = _trust(af_bin, rp.home, tmp_path)
    release = _release(tmp_path, KIT_NAME, "1.0.0")
    _put(af_bin, rp.home, release)
    assert uh.change(_skill(rp, "attach", KIT_NAME, "--node", "work"))["errors"] == []
    assert _row(_check(rp), KIT_NAME)["origin"] == "managed"
    uh.change(uh.user(af_bin, rp.home, "trust-key", "remove", key["id"], env=uh.HUMAN))
    excluded = _check(rp)
    assert _row(excluded, KIT_NAME)["tier"] == "kit"
    [w10] = [w for w in excluded["warnings"] if w["code"] == "W-S10"]
    assert w10["reason"] == "untrusted_signer" and release.signer in w10["message"]
    body, _ = sh.ok_start(rp)
    assert _pinned(rp, body["run"])["skills"][KIT_NAME]["tier"] == "kit"
    _abort(rp, body["run"])
    _trust(af_bin, rp.home, tmp_path)
    assert _row(_check(rp), KIT_NAME)["origin"] == "managed"
    skill_md = uh.state_root(rp.home) / "skills" / KIT_NAME / "SKILL.md"
    skill_md.write_bytes(skill_md.read_bytes() + b"hand edit\n")
    edited = _check(rp)
    [mismatch] = [w for w in edited["warnings"] if w["code"] == "W-S10"]
    assert mismatch["reason"] == "tree_mismatch" and "treated as hand-placed" in mismatch["message"]
    row = _row(edited, KIT_NAME)
    assert row["tier"] == "user" and "origin" not in row
    assert skill_md.read_bytes().endswith(b"hand edit\n")


def test_unreadable_managed_record_or_trust_file_is_never_read_as_empty(af_bin: Path, tmp_path: Path):
    """원장 #125 — 유지(읽히지 않는 상태 파일은 빈 값으로 조용히 읽지 않는다 — 출처 불명 사본은 V23이 아니라 W-S10, `lost`는 사람의 `remove`·같은 바이트 `put`으로만 빠진다) — 설계 §32.x `feat/178-managed-user-skills` 1(출처 불명)."""
    rp = sh.setup(af_bin, tmp_path)
    home = rp.home
    _trust(af_bin, home, tmp_path)
    _project_skill(rp, "house-rules")
    _team(rp)
    declared = _release(tmp_path, "house-rules", "1.0.0")
    personal = _release(tmp_path, "personal-skill", "1.0.0")
    _put(af_bin, home, declared)
    _put(af_bin, home, personal)
    assert uh.change(_skill(rp, "attach", "personal-skill", "--node", "work"))["errors"] == []
    record_path = uh.state_root(home) / "skills-managed.json"
    record_path.write_text("{truncated", encoding="utf-8")
    checked = _check(rp)
    reasons = sorted((w["reason"], w["message"].split(":")[0]) for w in checked["warnings"] if w["code"] == "W-S10")
    assert [r for r, _ in reasons] == ["record_unreadable", "record_unreadable"]
    assert "V23" not in _codes(checked["errors"]) and checked["errors"] == []
    assert _row(checked, "house-rules")["tier"] == "project"
    assert _row(checked, "personal-skill")["tier"] == "user" and "origin" not in _row(checked, "personal-skill")
    body, _ = sh.ok_start(rp)
    assert _pinned(rp, body["run"])["skills"]["house-rules"]["tier"] == "project"
    _abort(rp, body["run"])

    adopted = _put(af_bin, home, personal)
    assert adopted["status"] == "put" and adopted["previous"]["origin"] == "placement"
    assert (uh.state_root(home) / "skills-managed.json.corrupt-1").read_text("utf-8") == "{truncated"
    assert uh.record(home)["lost"] == ["house-rules"]
    ci_remove = uh.change(uh.user(af_bin, home, "remove", "house-rules", env=uh.CI), 2)
    assert ci_remove["status"] == "refused" and "only a person" in ci_remove["errors"][0]["message"]
    assert uh.change(uh.user(af_bin, home, "remove", "house-rules", env=uh.HUMAN))["status"] == "removed"
    assert uh.record(home)["lost"] == []

    trust_path = uh.state_root(home) / "skills-trust.json"
    trust_path.write_text("[]", encoding="utf-8")
    unreadable = uh.user(af_bin, home, "trust-key", "list", "--json", env=uh.CI)
    assert uh.change(unreadable, 2)["errors"][0]["code"] == "trust_unreadable"
    excluded = _check(rp, 2)
    assert [w["reason"] for w in excluded["warnings"] if w["code"] == "W-S10"] == ["untrusted_signer"]
    assert _codes(excluded["errors"]) == ["V22"]
    refused = uh.change(uh.put(af_bin, home, _release(tmp_path, "later-skill", "1.0.0"), env=uh.CI), 2)
    assert refused["errors"][0]["code"] == "signer"
    _trust(af_bin, home, tmp_path)
    assert (uh.state_root(home) / "skills-trust.json.corrupt-1").read_text("utf-8") == "[]"
    assert _row(_check(rp), "personal-skill")["origin"] == "managed"


def test_user_skill_verbs_refuse_an_unsafe_state_root(af_bin: Path, tmp_path: Path):
    """원장 #161 — 유지(상태 루트가 symlink·다른 소유자·group/other 쓰기면 거부 — 경로 모양만으로 소유를 인정하지 않는다) — 설계 §32.x `feat/178-managed-user-skills` 4 ①."""
    release = _release(tmp_path)
    key = uh.key_file(tmp_path)

    def verbs(home: Path) -> list[subprocess.CompletedProcess[str]]:
        return [
            uh.put(af_bin, home, release, env=uh.CI),
            uh.user(af_bin, home, "remove", NAME, env=uh.CI),
            uh.user(af_bin, home, "trust-key", "add", str(key), env=uh.HUMAN),
            uh.user(af_bin, home, "trust-key", "remove", "0" * 16, env=uh.HUMAN),
        ]

    victim = tmp_path / "victim"
    victim.mkdir()
    linked_home = tmp_path / "linked-home"
    (linked_home / ".local" / "state").mkdir(parents=True)
    (linked_home / ".local" / "state" / "agent-flow").symlink_to(victim)
    open_home = tmp_path / "open-home"
    open_root = uh.state_root(open_home)
    open_root.mkdir(parents=True)
    open_root.chmod(0o777)
    foreign_home = tmp_path / "foreign-home"
    foreign_root = uh.state_root(foreign_home)
    foreign_root.mkdir(parents=True)
    homes = [linked_home, open_home]
    if os.geteuid() == 0:
        os.chown(foreign_root, 65534, 65534)
        homes.append(foreign_home)
    for home in homes:
        for result in verbs(home):
            refused = uh.change(result, 2)
            assert refused["status"] == "refused" and refused["errors"][0]["code"] == "state_root", (home, refused)
    assert sorted(p.name for p in victim.iterdir()) == []
    assert sorted(p.name for p in open_root.iterdir()) == []
    assert sorted(p.name for p in foreign_root.iterdir()) == []


def test_start_and_put_make_no_network_call_for_user_skills(af_bin: Path, tmp_path: Path):
    """원장 #164 — 유지(실시간 공유 입력 없음 — 코어는 아무것도 가져오지 않는다: 기본 원격·registry URL 없음, `put`은 로컬 파일만, `start`는 네트워크 0) — 설계 §32.x `feat/178-managed-user-skills` 11·§16."""
    rp = sh.setup(af_bin, tmp_path)
    listener = socket.socket()
    listener.bind(("127.0.0.1", 0))
    listener.listen(8)
    listener.settimeout(0.2)
    port = listener.getsockname()[1]
    proxy = f"http://127.0.0.1:{port}"
    seen: list[object] = []
    stop = threading.Event()

    def accept() -> None:
        while not stop.is_set():
            try:
                seen.append(listener.accept()[0])
            except (TimeoutError, OSError):
                continue

    thread = threading.Thread(target=accept)
    thread.start()
    env = {"HTTP_PROXY": proxy, "HTTPS_PROXY": proxy, "ALL_PROXY": proxy, "http_proxy": proxy, "https_proxy": proxy}
    try:
        assert uh.change(uh.user(af_bin, rp.home, "trust-key", "add", str(uh.key_file(tmp_path)),
                                 env={**uh.HUMAN, **env}))["status"] == "added"
        release = _release(tmp_path)
        assert _put(af_bin, rp.home, release, env={**uh.CI, **env})["status"] == "put"
        assert uh.change(sh.af(rp, "skill", "attach", NAME, "--node", "work", extra_env=env))["errors"] == []
        body, _ = sh.ok_start(rp, extra_env=env)
        assert uh.change(uh.user(af_bin, rp.home, "remove", NAME, env={**uh.CI, **env}))["status"] == "removed"
        _abort(rp, body["run"])
    finally:
        stop.set()
        thread.join()
        listener.close()
    assert seen == []


def test_uninstall_keeps_the_managed_user_tier(af_bin: Path, tmp_path: Path):
    """원장 #157 — 유지(사용자 소유 상태 루트의 사본·기록은 af가 지우지 않는다 — `af uninstall --purge-state`도 user tier·`skills-managed.json`·`skills-trust.json`을 남긴다) — 설계 §32.x `feat/178-managed-user-skills` 13."""
    rp = sh.setup(af_bin, tmp_path)
    _trust(af_bin, rp.home, tmp_path)
    _put(af_bin, rp.home, _release(tmp_path))
    root = uh.state_root(rp.home)
    kept = {name: _snapshot(root / name) if (root / name).is_dir() else (root / name).read_bytes()
            for name in ("skills", "skills-managed.json", "skills-trust.json")}
    result = ih.run(af_bin, "uninstall", "--purge-state", "--apply", cwd=rp.leader, home=rp.home)
    assert result.returncode == 0, result.stdout + result.stderr
    after = {name: _snapshot(root / name) if (root / name).is_dir() else (root / name).read_bytes()
             for name in kept}
    assert after == kept
