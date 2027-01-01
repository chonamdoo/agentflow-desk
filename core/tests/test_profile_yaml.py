"""Declaration files are strict (design §6 G-P15, §7.1, §16, R14 V28, R15 V29; §20.2 PR 6)."""

from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path

import pytest

import decl_helpers as dh

DIGEST = "a" * 64
COMMIT = "b" * 40


def _stacks(af_bin: Path, root: Path) -> dict:
    return dh.ok(dh.af(af_bin, "decl", "stacks", cwd=root))


def _stacks_refused(af_bin: Path, root: Path) -> str:
    return dh.refused(dh.af(af_bin, "decl", "stacks", cwd=root))


def _team(root: Path, body: str) -> Path:
    return dh.write(root / ".agent-flow" / "team.yaml", "schema: 1\n" + body)


def _custom_profile(root: Path, pid: str) -> Path:
    return dh.write(root / ".agent-flow" / "profiles" / f"{pid}.yaml", f"id: {pid}\ngates: []\n")


# --- #300 profile keys ------------------------------------------------------------

@pytest.mark.parametrize(("body", "line", "where", "keys"), [
    ("id: probe\ngatez: []\n", 2, "", "gatez"),
    ("id: probe\nbranching:\n  stratgy: trunk\n  base: main\n", 3, "branching: ", "stratgy"),
    ("id: probe\nbranching:\n  naming:\n    prefx: feat/\n", 4, "branching.naming: ", "prefx"),
    ("id: probe\nskills:\n  external:\n    domains:\n      - {id: d, terms: [x], phase: [review]}\n", 5,
     "skills.external.domains[0]: ", "phase"),
    ("id: probe\npr:\n  target_branch: main\n  merge_stratgy: squash\n  extra: 1\n", 4, "pr: ",
     "extra, merge_stratgy"),
    ("id: probe\ntest_paths: [tests]\ntest_config_pathz: [conftest.py]\n", 3, "", "test_config_pathz"),
])
def test_profile_yaml_rejects_unknown_keys_with_path_and_line(af_bin, tmp_path: Path, body, line, where, keys):
    """원장 #300 — 유지(profile YAML의 모르는 키는 파일·줄·키 오류; G-P15 — 오타가 조용히 기본값이 되지 않는다).

    Every mapping level of the profile schema is closed, including the keys
    stage 1 adds (``test_paths``·``test_config_paths``·``provision``).
    """
    path = dh.write(tmp_path / "probe.yaml", body)
    assert dh.refused(dh.check(af_bin, "profile", path)) == f"{path}:{line}: {where}unknown keys: {keys}"


def test_profile_override_may_only_name_the_overridable_sections(af_bin, tmp_path: Path):
    """원장 #300 — 유지(`.local.yaml` override도 같은 규칙; 덮을 수 없는 키(`id` 등)는 무시가 아니라 거부)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    dh.write(profiles / "probe.yaml", dh.PROFILE)
    local = dh.write(profiles / "probe.local.yaml", "pr:\n  merge_strategy: rebase\nid: other\n")
    assert dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root)) == (
        f"{local}:3: id: not overridable in a .local.yaml"
    )


def test_profile_digest_is_the_raw_bytes_and_overrides_merge_deep_with_list_replacement(af_bin, tmp_path: Path):
    """원장 #300 — 유지(`bundle.pinned.profile.digest`는 원문 바이트; override 병합은 dict 깊게·리스트 치환, 최종 canonical digest는 `local_override_digest` — R15 D-P3)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    base = dh.write(profiles / "probe.yaml", dh.PROFILE + "# trailing comment changes the digest\n")
    plain = dh.ok(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert plain["digest"] == hashlib.sha256(base.read_bytes()).hexdigest()
    assert plain["source"] == "project"
    assert plain["local_override_digest"] is None and plain["overrides"] == []

    dh.write(profiles / "probe.local.yaml",
             "pr:\n  merge_strategy: rebase\ngates:\n  - id: lint\n    command: [ruff, check]\n")
    dh.write(profiles / "probe@api.local.yaml", "branching:\n  base: develop\n  integration: develop\n"
             "pr:\n  target_branch: develop\n")
    merged = dh.ok(dh.af(af_bin, "decl", "profile", "probe", "--stack", "api", cwd=root))
    assert merged["digest"] == plain["digest"]
    profile = merged["profile"]
    assert profile["pr"] == {"target_branch": "develop", "merge_strategy": "rebase"}
    assert profile["branching"]["strategy"] == "trunk" and profile["branching"]["base"] == "develop"
    assert [g["id"] for g in profile["gates"]] == ["lint"]
    canonical = json.dumps(profile, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode()
    assert merged["local_override_digest"] == hashlib.sha256(canonical).hexdigest()
    assert [Path(p).name for p in merged["overrides"]] == ["probe.local.yaml", "probe@api.local.yaml"]
    without_stack = dh.ok(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert without_stack["profile"]["pr"]["target_branch"] == "main"


def test_override_target_branch_must_stay_the_integration_branch(af_bin, tmp_path: Path):
    """원장 #20 — 유지(profile이 선언한 branching·PR target 계약을 override가 어긋나게 만들 수 없다; `pr.target_branch`는 `run.created.target_ref`로 pin될 값)."""
    root = dh.checkout(af_bin, tmp_path)
    profiles = root / ".agent-flow" / "profiles"
    dh.write(profiles / "probe.yaml", dh.PROFILE)
    local = dh.write(profiles / "probe.local.yaml", "pr:\n  target_branch: develop\n")
    message = dh.refused(dh.af(af_bin, "decl", "profile", "probe", cwd=root))
    assert message.startswith(f"{local}:2: pr.target_branch: ")
    assert "branching.integration" in message


def test_profile_id_must_match_its_file_name(af_bin, tmp_path: Path):
    """원장 #300 — 유지(profile 해석 경로가 하나: id ≠ 파일 이름은 오류, 없는 id는 빈 profile이 아니라 오류)."""
    path = dh.write(tmp_path / "probe.yaml", "id: other\n")
    assert dh.refused(dh.check(af_bin, "profile", path)) == (
        f"{path}:1: id: 'other' does not match the file name 'probe'"
    )
    unknown = dh.refused(dh.af(af_bin, "decl", "profile", "nope", cwd=dh.checkout(af_bin, tmp_path)))
    assert "no such profile 'nope'" in unknown


def test_project_profile_copy_wins_over_the_catalog_and_falls_back_when_absent(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §6 `decl`·§32.7(v2.10.6 profile 해석 순서; #147 설치 사본과 같은 경로): 설치본 profile 사본은 프로젝트 정본 — `.agent-flow/profiles/<id>.yaml`이 있으면 그것, 없으면 내장 카탈로그; 같은 id는 shadow 오류가 아니다."""
    root = dh.checkout(af_bin, tmp_path)
    # design §14.1 v2.10.4: install leaves a project copy of `generic`; the
    # catalog case starts without it (fixture prep only).
    (root / ".agent-flow" / "profiles" / "generic.yaml").unlink()
    catalog = dh.ok(dh.af(af_bin, "decl", "profile", "generic", cwd=root))
    assert catalog["source"] == "catalog" and catalog["path"] == "kit:profiles/generic.yaml"

    copy = dh.write(root / ".agent-flow" / "profiles" / "generic.yaml", "id: generic\ngates: []\n")
    project = dh.ok(dh.af(af_bin, "decl", "profile", "generic", cwd=root))
    assert project["source"] == "project" and project["path"] == str(copy)
    assert project["digest"] == hashlib.sha256(copy.read_bytes()).hexdigest()

    dh.write(copy, "id: generic\ngates:\n  - {id: lint, command: [ruff, check]}\n")
    edited = dh.ok(dh.af(af_bin, "decl", "profile", "generic", cwd=root))
    assert edited["digest"] != project["digest"]
    assert [g["id"] for g in edited["profile"]["gates"]] == ["lint"]

    dh.write(root / ".agent-flow" / "profiles" / "generic.local.yaml", "pr: {merge_strategy: rebase}\n")
    merged = dh.ok(dh.af(af_bin, "decl", "profile", "generic", cwd=root))
    assert merged["source"] == "project" and merged["profile"]["pr"] == {"merge_strategy": "rebase"}

    copy.unlink()
    fallback = dh.ok(dh.af(af_bin, "decl", "profile", "generic", cwd=root))
    assert fallback["source"] == "catalog" and fallback["digest"] == catalog["digest"]
    # The catalog `generic` declares its own `pr` section since install-min:
    # the override still merges deep onto whatever the catalog declares.
    assert fallback["profile"]["pr"] == {**(catalog["profile"].get("pr") or {}), "merge_strategy": "rebase"}


# --- R14 V28 skill declarations -------------------------------------------------

TEAM_SKILLS = (
    "skill_sources:\n  - {id: sec, kind: git, url: 'git@example.com:org/skills.git', ref: main}\n"
    "skills:\n"
    f"  - {{name: security-review, source: sec, path: skills/security-review, commit: '{COMMIT}', digest: '{DIGEST}', lock: true}}\n"
    "  - {name: house-rules, source: repo, path: .agent-flow/project-skills/house-rules, shadowable: true}\n"
    "  - {name: tdd, source: kit}\n"
    "attach:\n  core-stage1@1:\n    work: [house-rules, tdd]\n    review: [security-review]\n"
)


@pytest.mark.parametrize(("body", "line", "expected"), [
    ("skills:\n  - {name: tdd, source: kit, shadowabel: true}\n", 3, "skills[0]: unknown keys: shadowabel"),
    ("skills:\n  - {name: Security_Review, source: kit}\n", 3, "skills[0].name: 'Security_Review' must match [a-z0-9-]{1,64}"),
    ("skills:\n  - {name: tdd, source: kit}\n  - {name: tdd, source: kit}\n", 4, "skills[1].name: duplicate skill name 'tdd'"),
    ("skills:\n  - {name: tdd, source: kit, path: skills/tdd}\n", 3, "skills[0].path: not allowed for source kit"),
    ("skills:\n  - {name: r, source: repo, path: /abs/skill}\n", 3, "skills[0].path: '/abs/skill' must be a normalized relative path"),
    ("skills:\n  - {name: r, source: repo, path: ../outside}\n", 3, "skills[0].path: '../outside' must be a normalized relative path"),
    ("skills:\n  - {name: r, source: repo}\n", 3, "skills[0]: missing required key 'path'"),
    (f"skills:\n  - {{name: s, source: nope, path: p, commit: '{COMMIT}', digest: '{DIGEST}'}}\n", 3,
     "skills[0].source: 'nope' is not kit, repo or a declared skill_sources id"),
    ("skill_sources:\n  - {id: sec, kind: git, url: 'https://example.com/s.git', ref: main}\n"
     "skills:\n  - {name: s, source: sec, path: p, commit: abc, digest: x}\n", 5,
     "skills[0].commit: must be 40 lowercase hex characters"),
    ("skill_sources:\n  - {id: sec, kind: git, url: 'http://example.com/s.git', ref: main}\n", 3,
     "skill_sources[0].url: only https://, ssh://, file:// or scp-like host:path (no plain-text transports)"),
    ("skill_sources:\n  - {id: sec, kind: git, url: 'https://tok@example.com/s.git', ref: main}\n", 3,
     "skill_sources[0].url: must not carry userinfo (credentials go to the credential helper or the proxy, never into team.yaml)"),
    ("skill_sources:\n  - {id: t, kind: tarball, url: 'http://example.com/x.tgz', sha256: '" + DIGEST + "'}\n", 3,
     "skill_sources[0].url: plain http:// only to the loopback interface (127.0.0.1, localhost, [::1]); use https://"),
    # §32.x feat/1b-freeze-defaults K3: a remote https archive is never pinned from its first fetch.
    ("skill_sources:\n  - {id: t, kind: tarball, url: 'https://e.com/x.tgz'}\n", 3,
     "skill_sources[0]: missing required key 'sha256'"),
    ("skill_sources:\n  - {id: p, kind: path, url: /srv/skills}\n", 3,
     "skill_sources[0].url: a path source is a normalized relative path from the checkout (leading ../ allowed, no absolute path)"),
    ("skill_sources:\n  - {id: t, kind: tarball, url: 'https://e.com/x.tgz', sha256: '" + DIGEST + "'}\n"
     "skills:\n  - {name: s, source: t, path: p, commit: '" + COMMIT + "', digest: '" + DIGEST + "'}\n", 5,
     "skills[0].commit: not allowed for a tarball or path source (the tree digest is the pin)"),
    ("attach:\n  core-stage1:\n    work: [tdd]\n", 3, "attach: 'core-stage1' must be <composition>@<version>"),
    ("attach:\n  core-stage1@1:\n    work: tdd\n", 4, "attach.core-stage1@1.work: expected a list"),
    ("attach:\n  core-stage1@1:\n    work: [tdd, tdd]\n", 4, "attach.core-stage1@1.work: duplicate skill name 'tdd'"),
])
def test_skill_declaration_files_follow_the_strict_yaml_rules(af_bin, tmp_path: Path, body, line, expected):
    """원장 #300 — 유지(R14 V28: `team.yaml` skills/attach·`skills.local.yaml`도 strict — 중복·비문자열·merge·모르는 키·이름 규칙·절대 경로).

    The full v2.7 example of R14 §2.2 is accepted as written.
    """
    ok = dh.write(tmp_path / "ok" / "team.yaml", "schema: 1\nprofile: generic\n" + TEAM_SKILLS)
    dh.ok(dh.check(af_bin, "team", ok))
    path = dh.write(tmp_path / "team.yaml", "schema: 1\n" + body)
    assert dh.refused(dh.check(af_bin, "team", path)) == f"{path}:{line}: {expected}"


@pytest.mark.parametrize(("body", "line", "expected"), [
    ("skills:\n  - {name: mine, source: kit}\n", 2, "skills[0].source: must be one of path"),
    ("skills:\n  - {name: mine, source: path, path: /home/me/skill}\n", 2,
     "skills[0].path: '/home/me/skill' must be a normalized relative path"),
    ("detach:\n  core-stage1@1:\n    work: [tdd]\n    review: {x: 1}\n", 4, "detach.core-stage1@1.review: expected a list"),
    ("atach: {}\n", 1, "unknown keys: atach"),
])
def test_personal_skill_overlay_follows_the_same_rules(af_bin, tmp_path: Path, body, line, expected):
    """원장 #300 — 유지(R14 V28 `skills.local.yaml`: `skills[]{name, source: path, path}`·`attach`·`detach`만)."""
    good = dh.write(tmp_path / "ok" / "skills.local.yaml",
                    "skills:\n  - {name: mine, source: path, path: notes/mine}\n"
                    "attach:\n  core-stage1@1:\n    work: [mine]\ndetach:\n  core-stage1@1:\n    review: [tdd]\n")
    dh.ok(dh.check(af_bin, "skills-local", good))
    path = dh.write(tmp_path / "skills.local.yaml", body)
    message = dh.refused(dh.check(af_bin, "skills-local", path))
    assert message.startswith(f"{path}:{line}: {expected}"), message


# --- R15 V29 stacks -------------------------------------------------------------

@pytest.mark.parametrize(("stacks", "expected"), [
    ("[{id: api, profile: generic, root: /srv/api}]", "stacks[0].root: '/srv/api' must be a normalized relative path"),
    ("[{id: api, profile: generic, root: ../api}]", "stacks[0].root: '../api' must be a normalized relative path"),
    ("[{id: api, profile: generic, root: a/../b}]", "stacks[0].root: 'a/../b' must be a normalized relative path"),
    ("[{id: api, profile: generic, root: ./api}]", "stacks[0].root: './api' must be a normalized relative path"),
    ("[{id: api, profile: generic, root: 'api/'}]", "stacks[0].root: 'api/' must be a normalized relative path"),
    ("[{id: api, profile: generic, root: api, provision_root: '..'}]",
     "stacks[0].provision_root: '..' must be a normalized relative path"),
    ("[{id: api, profile: generic, root: link/api}]", "stacks[0].root: 'link/api' has a symlink component 'link'"),
    ("[{id: API, profile: generic, root: .}]", "stacks[0].id: 'API' must match [a-z0-9-]{1,64}"),
    ("[{id: a, profile: generic, root: .}, {id: a, profile: generic, root: x}]", "stacks[1].id: duplicate stack id 'a'"),
    ("[{id: a, profile: generic, root: x}, {id: b, profile: generic, root: x}]",
     "stacks[1]: duplicate (profile, root) ('generic', 'x') — first at stacks[0]"),
    ("[{id: a, profile: generic, root: x, depends_on: [zz]}]", "stacks[0].depends_on: unknown stack id 'zz'"),
    ("[{id: a, profile: generic, root: x, depends_on: [b]}, {id: b, profile: generic, root: y, depends_on: [a]}]",
     "stacks: depends_on cycle a -> b -> a"),
    ("[{id: a, profile: nope, root: x}]", "stacks[0].profile: no such profile 'nope' (catalog or .agent-flow/profiles/nope.yaml)"),
    ("[{id: a, profile: generic, root: x, gates_alwayz: true}]", "stacks[0]: unknown keys: gates_alwayz"),
])
def test_stacks_schema_follows_strict_yaml_rules_and_rejects_escaping_roots(af_bin, tmp_path: Path, stacks, expected):
    """원장 #300 — 유지(R15 V29: `stacks[]` strict — id 규칙·유일, `root`/`provision_root`는 checkout 상대 정규화 경로(절대·`..`·symlink 구성요소 거부), `(profile, root)` 중복·`depends_on` 미지·순환 거부, profile은 카탈로그 또는 custom)."""
    root = dh.checkout(af_bin, tmp_path)
    os.symlink(tmp_path, root / "link")
    team = _team(root, f"stacks: {stacks}\n")
    message = _stacks_refused(af_bin, root)
    assert message.startswith(f"{team}:2: "), message
    assert message == f"{team}:2: {expected}"


def test_stack_defaults_are_explicit_in_the_normalized_declaration(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·R15 §2.3: `provision_root` 기본 = `root`(상위 자동 탐색 없음), `depends_on: []`, `gates_always: false` — 각 스택은 profile 원문 digest를 가진다."""
    root = dh.checkout(af_bin, tmp_path)
    custom = _custom_profile(root, "web")
    _team(root, "stacks:\n  - {id: web, profile: web, root: apps/web}\n"
          "  - {id: lib, profile: generic, root: libs/lib, provision_root: ., depends_on: [web], gates_always: true}\n")
    out = _stacks(af_bin, root)
    assert out["stacks"] == [
        {"id": "web", "profile": "web", "root": "apps/web", "provision_root": "apps/web", "depends_on": [],
         "gates_always": False, "digest": hashlib.sha256(custom.read_bytes()).hexdigest(),
         "local_override_digest": None},
        {"id": "lib", "profile": "generic", "root": "libs/lib", "provision_root": ".", "depends_on": ["web"],
         "gates_always": True, "digest": out["stacks"][1]["digest"], "local_override_digest": None},
    ]
    assert out["team"] is not None and out["local"] is None


def test_profile_sugar_line_equals_single_default_stack(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §3·§7.1·R15 §2.3: `profile: <id>` 한 줄은 `stacks: [{id: default, profile: <id>, root: .}]`와 같은 선언(정규화·declaration digest 동일); 둘을 같이 쓰면 오류."""
    sugar_root = dh.checkout(af_bin, tmp_path / "sugar")
    _team(sugar_root, "profile: generic\n")
    long_root = dh.checkout(af_bin, tmp_path / "long")
    _team(long_root, "stacks:\n  - id: default\n    profile: generic\n    root: .\n")
    sugar, long = _stacks(af_bin, sugar_root), _stacks(af_bin, long_root)
    assert sugar["stacks"] == long["stacks"]
    assert [s["id"] for s in sugar["stacks"]] == ["default"]
    assert sugar["stacks"][0]["root"] == sugar["stacks"][0]["provision_root"] == "."
    assert sugar["declaration_digest"] == long["declaration_digest"]
    both = _team(sugar_root, "profile: generic\nstacks: [{id: default, profile: generic, root: .}]\n")
    assert _stacks_refused(af_bin, sugar_root) == f"{both}:3: stacks: not allowed together with profile"


def test_stack_local_override_merges_by_id_and_restores_team_on_delete(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §7.1·R15 D-P4: `stacks.local.yaml`은 stack id 단위 병합(같은 id 치환·새 id 추가·`remove: [id]`), 파일 삭제 = 팀 선언 복원; 팀 선언이 있으면 `allow_override`에 `local`이 있을 때만 적용(없으면 무시 + `ignored_overrides`)."""
    root = dh.checkout(af_bin, tmp_path)
    _custom_profile(root, "web")
    team_body = ("stacks:\n  - {id: default, profile: generic, root: .}\n  - {id: web, profile: web, root: apps/web}\n"
                 "  - {id: docs, profile: generic, root: docs}\n")
    _team(root, team_body + "policy_envelope:\n  stacks: {allow_override: [local]}\n")
    team_only = _stacks(af_bin, root)
    local = dh.write(root / ".agent-flow" / "stacks.local.yaml",
                     "stacks:\n  - {id: web, profile: generic, root: apps/web2}\n  - {id: api, profile: web, root: api}\n"
                     "remove: [docs]\n")
    merged = _stacks(af_bin, root)
    assert [(s["id"], s["profile"], s["root"]) for s in merged["stacks"]] == [
        ("default", "generic", "."), ("web", "generic", "apps/web2"), ("api", "web", "api"),
    ]
    assert merged["local_applied"] is True and merged["ignored_overrides"] == []
    assert merged["declaration_digest"] != team_only["declaration_digest"]

    local.unlink()
    assert _stacks(af_bin, root) == team_only

    dh.write(local, "remove: [ghost]\n")
    assert _stacks_refused(af_bin, root) == f"{local}:1: remove: unknown stack id 'ghost'"

    _team(root, team_body)
    dh.write(local, "stacks:\n  - {id: web, profile: generic, root: apps/web2}\n")
    ignored = _stacks(af_bin, root)
    assert ignored["local_applied"] is False and ignored["ignored_overrides"] == ["local"]
    assert ignored["stacks"] == _stacks(af_bin, root)["stacks"]
    assert [s["root"] for s in ignored["stacks"]] == [".", "apps/web", "docs"]

    (root / ".agent-flow" / "team.yaml").unlink()
    alone = _stacks(af_bin, root)
    assert alone["team"] is None and alone["local_applied"] is True
    assert [(s["id"], s["root"]) for s in alone["stacks"]] == [("web", "apps/web2")]


# --- policy envelope and pinned keys -----------------------------------------------

ENVELOPE = """policy_envelope:
  max_attempts: 3
  max_plan_revs: 2
  review_rounds_max: 3
  max_plan_submissions: 5
  max_revisions: 3
  max_revision_acks: 2
  max_node_invocations: null
  provider_retry: {max: 3, backoff_s: [30, 120, 600]}
  verify: {rerun_on_fail: 1, stacks: all}
  changed_paths_max: 4096
  max_schema_errors: 10
  attempt: {max_turns: 60, budget_usd: null}
  render: {max_tokens: 8000}
  stale_run_days: 7
  stale_lock_min_age_s: 30
  model: {fallback: forbid}
  skills: {max_bytes: {per_skill: 32768, per_node: 131072}, local_detach: allow}
  require_gates: warn
  stacks: {allow_override: [explicit, local, staging]}
  override_max: {provider_retry.max: 10, max_schema_errors: 30}
"""


@pytest.mark.parametrize(("replace", "line", "expected"), [
    ("model: {fallback: forbid}", 19, "policy_envelope.model.fallback: must be one of forbid"),
    ("require_gates: warn", 21, "policy_envelope.require_gates: must be one of warn, refuse"),
    ("verify: {rerun_on_fail: 1, stacks: all}", 12, "policy_envelope.verify.stacks: must be one of all, affected"),
    ("stacks: {allow_override: [explicit, local, staging]}", 22,
     "policy_envelope.stacks.allow_override[0]: must be one of explicit, local, staging"),
    ("override_max: {provider_retry.max: 10, max_schema_errors: 30}", 23,
     "policy_envelope.override_max: unknown keys: render.max_tokens"),
    ("attempt: {max_turns: 60, budget_usd: null}", 15, "policy_envelope.attempt: unknown keys: max_turn"),
    ("max_attempts: 3", 4, "policy_envelope.max_attempts: must be between 1 and 4294967295"),
    ("provider_retry: {max: 3, backoff_s: [30, 120, 600]}", 11, "policy_envelope.provider_retry: unknown keys: retries"),
])
def test_policy_envelope_names_every_pinned_policy_key_and_nothing_else(af_bin, tmp_path: Path, replace, line, expected):
    """원장 해당 없음 — 설계 §5 `policy.pinned` 키 전수·§16 `policy_envelope`(skills·render·verify·require_gates·stacks·override_max)·G-P15: 열거 키만, 닫힌 enum(`model.fallback: forbid`는 1a 유일값 §31)."""
    good = dh.write(tmp_path / "ok" / "team.yaml", "schema: 1\nprofile: generic\n" + ENVELOPE)
    dh.ok(dh.check(af_bin, "team", good))
    bad_value = {
        "model: {fallback: forbid}": "model: {fallback: allow}",
        "require_gates: warn": "require_gates: maybe",
        "verify: {rerun_on_fail: 1, stacks: all}": "verify: {rerun_on_fail: 1, stacks: some}",
        "stacks: {allow_override: [explicit, local, staging]}": "stacks: {allow_override: [env]}",
        "override_max: {provider_retry.max: 10, max_schema_errors: 30}": "override_max: {render.max_tokens: 9000}",
        "attempt: {max_turns: 60, budget_usd: null}": "attempt: {max_turn: 60, budget_usd: null}",
        "max_attempts: 3": "max_attempts: -1",
        "provider_retry: {max: 3, backoff_s: [30, 120, 600]}": "provider_retry: {max: 3, backoff_s: [30], retries: 2}",
    }[replace]
    path = dh.write(tmp_path / "team.yaml", "schema: 1\nprofile: generic\n" + ENVELOPE.replace(replace, bad_value))
    assert dh.refused(dh.check(af_bin, "team", path)) == f"{path}:{line}: {expected}"


def test_team_pin_file_schema_version_and_shape_are_closed(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §16 팀 pin 파일(`schema: 1`·`kit{min_version, pin}`·`composition{id, version}`): 미지원 schema는 빈 선언이 아니라 오류."""
    cases = {
        "profile: generic\n": (1, "missing required key 'schema'"),
        "schema: 2\nprofile: generic\n": (1, "schema: unsupported schema 2 (this kit reads 1)"),
        "schema: 1\nkit: {min_version: '2.0.0-alpha.7', pin: loose}\n": (2, "kit.pin: must be one of exact, compatible"),
        "schema: 1\ncomposition: {id: core-stage1, version: 1, digest: x}\n": (2, "composition: unknown keys: digest"),
    }
    for body, (line, expected) in cases.items():
        path = dh.write(tmp_path / "team.yaml", body)
        assert dh.refused(dh.check(af_bin, "team", path)) == f"{path}:{line}: {expected}", body


# --- G-P15 general --------------------------------------------------------------

def _entry(kind: str, **extra) -> dict:
    base = {"seq": 1, "op": "attach" if kind == "skills" else "set", "scope": "local",
            "expected_declaration_digest": DIGEST, "by": "human", "ts": "2026-10-27T00:00:00Z"}
    if kind == "skills":
        base.update(name="tdd", node="work", content_digest=None)
    else:
        base.update(id="api", stack={"id": "api", "profile": "generic", "root": "api", "provision_root": "api",
                                     "depends_on": [], "gates_always": False})
    base.update(extra)
    return base


def _staging(kind: str, *entries: dict, **top) -> str:
    doc = {"schema": 1, "entries": list(entries)}
    doc.update(top)
    return json.dumps(doc, indent=1) + "\n"


def _conformance(**claude_extra) -> str:
    asset = Path(__file__).resolve().parent.parent / "assets" / "conformance.json"
    doc = json.loads(asset.read_text("utf-8")) if asset.is_file() else {"hosts": {"claude": {}}}
    doc["hosts"]["claude"].update(claude_extra)
    return json.dumps(doc, indent=1) + "\n"


UNKNOWN_KEY_CASES = {
    "profile-local": ("probe.local.yaml", "review_angles:\n  - {id: a, prompt: p.md, path_glob: ['*']}\n", 2,
                      "review_angles[0]: unknown keys: path_glob"),
    "team": ("team.yaml", "schema: 1\nkit: {min_version: '2', pin: exact, max: '3'}\n", 2, "kit: unknown keys: max"),
    "skills-local": ("skills.local.yaml", "skills:\n  - {name: a, source: path, path: p, lock: true}\n", 2,
                     "skills[0]: unknown keys: lock"),
    "stacks-local": ("stacks.local.yaml", "stacks: []\nremoved: [a]\n", 2, "unknown keys: removed"),
    "skills-staging": ("skills-staging.json", _staging("skills", _entry("skills", note="x")), '"note"',
                       "entries[0]: unknown keys: note"),
    "stacks-staging": ("stacks-staging.json", _staging("stacks", _entry("stacks"), version=2), '"version"',
                       "unknown keys: version"),
    # §32.x feat/1b-host-conformance: the shipped host conformance record.
    "conformance": ("conformance.json", _conformance(note="x"), '"note"', "hosts.claude: unknown keys: note"),
}


@pytest.mark.parametrize("kind", sorted(UNKNOWN_KEY_CASES))
def test_every_declaration_file_rejects_unknown_keys_with_path_and_line(af_bin, tmp_path: Path, kind):
    """원장 #300 — 유지(product-gaps G-P15: profile 계열·`team.yaml`·`skills.local.yaml`·`stacks.local.yaml`·staging 전부 unknown key = 오류, 파일·줄·키 경로)."""
    name, body, line, expected = UNKNOWN_KEY_CASES[kind]
    if isinstance(line, str):
        line = next(n for n, text in enumerate(body.splitlines(), 1) if line in text)
    path = dh.write(tmp_path / name, body)
    assert dh.refused(dh.check(af_bin, kind, path)) == f"{path}:{line}: {expected}"


# --- staging common part --------------------------------------------------------

@pytest.mark.parametrize("kind", ["skills", "stacks"])
def test_staging_is_read_strictly_and_never_as_empty(af_bin, tmp_path: Path, kind):
    """원장 해당 없음 — 설계 §3·§5(INV-8 공유 입력)·R14 §2.2·R15 §4.1: `<common>/agent-flow/<kind>-staging.json`의 부재는 pending 0이지만 손상·미지원 schema·seq 불연속은 오류(빈 상태로 읽지 않음)."""
    root = dh.checkout(af_bin, tmp_path)
    _team(root, "profile: generic\n")
    empty = _stacks(af_bin, root)
    assert empty["staging_entries"] == 0
    staging = dh.staging_file(root, kind)
    good = dh.write(staging, _staging(kind, _entry(kind)))
    assert dh.ok(dh.check(af_bin, f"{kind}-staging", good))["value"]["entries"][0]["seq"] == 1
    for body, fragment in [
        ('{"schema": 1, "entries": [', ""),
        (_staging(kind, schema=2), "schema: unsupported schema 2 (this kit reads 1)"),
        (_staging(kind, _entry(kind), _entry(kind)), "entries[1].seq: expected 2"),
        (_staging(kind, _entry(kind, expected_declaration_digest="nothex")), "expected_declaration_digest"),
        (_staging(kind, _entry(kind, op="apply")), "entries[0].op: must be one of"),
    ]:
        dh.write(staging, body)
        message = dh.refused(dh.check(af_bin, f"{kind}-staging", staging))
        assert message.startswith(f"{staging}:") and fragment in message, (body, message)
        if kind == "stacks":
            assert dh.refused(dh.af(af_bin, "decl", "stacks", cwd=root)) == message


def test_declaration_digest_covers_team_local_and_staging(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §5 `stacks_declaration_digest`(선언 입력 team ∪ local ∪ staging의 canonical digest, staging CAS 입력)."""
    root = dh.checkout(af_bin, tmp_path)
    _team(root, "profile: generic\npolicy_envelope:\n  stacks: {allow_override: [local, staging]}\n")
    first = _stacks(af_bin, root)["declaration_digest"]
    dh.write(dh.staging_file(root, "stacks"), _staging("stacks", _entry("stacks")))
    second = _stacks(af_bin, root)
    assert second["staging_entries"] == 1 and second["declaration_digest"] != first
    dh.write(root / ".agent-flow" / "stacks.local.yaml", "stacks: [{id: x, profile: generic, root: x}]\n")
    assert _stacks(af_bin, root)["declaration_digest"] not in {first, second["declaration_digest"]}
    (root / ".agent-flow" / "stacks.local.yaml").unlink()
    dh.staging_file(root, "stacks").unlink()
    dh.write(root / ".agent-flow" / "team.yaml", "# a comment does not change the declaration\nschema: 1\n"
             "profile: generic\npolicy_envelope:\n  stacks: {allow_override: [local, staging]}\n")
    assert _stacks(af_bin, root)["declaration_digest"] == first


def test_gradle_profiles_put_their_build_scripts_in_the_test_closure():
    """원장 해당 없음 — §9 `evidence.test_first`(#12 T, 2026-11-08): Gradle 스택은 build script가 어떤 테스트를 돌릴지 정한다. 그래서 JVM 프로필은 `test_config_paths`에 build script와 version catalog를 선언한다. 선언이 없으면 test closure가 pytest 기본값으로 떨어져 build script로 테스트를 끄는 우회를 RED/GREEN 결속이 보지 못한다."""
    import pathlib
    import yaml
    root = pathlib.Path(__file__).resolve().parent.parent / "assets" / "profiles"
    for name in ("android", "spring", "ktor"):
        profile = yaml.safe_load((root / f"{name}.yaml").read_text())
        config = profile.get("test_config_paths") or []
        assert "**/build.gradle.kts" in config and "gradle/libs.versions.toml" in config, (name, config)
