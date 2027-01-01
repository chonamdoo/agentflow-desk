"""Controller verify guards (design §9 evidence plane, §20.2 PR 10).

``continue`` observes the int ws, records ``evidence.tree`` (controller-
computed ``changed_paths`` with fixed git options), and when ``next()`` asks
for ``verify`` it runs the pinned profile's gates itself: in a detached clean
checkout of the int HEAD under the runtime root, inside the Landlock verify
profile (PR 8), with a scratch HOME and an env allowlist. Results are
``evidence.verify`` facts; agent claims are never inputs.
"""

from __future__ import annotations

import hashlib
import json
import os
import uuid
from pathlib import Path

import start_helpers as sh
import verify_helpers as vh

PASS = vh.gate_script("junit([('test_ok', 'passed')])\nprint('ok')")


def _decode(text: str) -> bytes:
    """The §9 v2.10 JSON path decoding: `%XX` → byte, everything else UTF-8 as is."""
    out = bytearray()
    i = 0
    while i < len(text):
        if text[i] == "%":
            out.append(int(text[i + 1:i + 3], 16))
            i += 3
        else:
            out.extend(text[i].encode("utf-8"))
            i += 1
    return bytes(out)


def _tree(rp, body) -> dict:
    trees = vh.of_type(rp, body, "evidence.tree")
    assert trees, [r["type"] for r in vh.records(rp, body)]
    return trees[-1]["payload"]


def test_evidence_tree_records_controller_computed_changed_paths_with_fixed_git_options(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 R15 K-P4·D-P13(A#6): `evidence.tree`는 제어기가 고정 옵션 `diff-tree -r --name-only -z --no-renames <base> <target>`으로 계산한 `changed_paths`(rename은 양쪽, raw 바이트순·dedup, digest = sha256(NUL join))를 기록한다 — 사용자 git 설정(`diff.renames`·`core.quotePath`)·worker 산출물·미커밋 변경은 입력이 아니다."""
    rp, body = vh.setup(af_bin, tmp_path, [], files={"old name.txt": "x\n", "keep.txt": "k\n"})
    # User settings that would change a naive `git diff` listing (the repository
    # config is a security-digest input, so it is not touched here).
    (rp.home / ".gitconfig").write_text("[diff]\n\trenames = copies\n[core]\n\tquotePath = true\n")
    root = vh.ws(body)
    rp.git("mv", "old name.txt", "new name.txt", cwd=root)
    head = vh.work(rp, body, {"ü/b.txt": "b\n", "a.txt": "a\n",
                              "changed_paths.json": json.dumps(["forged.txt"])})
    result = vh.cont(rp, body)
    tree = _tree(rp, body)
    created = sh.one(rp, body["run"], "run.created")
    # `.agent-flow/spec.md` is the run's committed spec artifact (design §9).
    expected = sorted({"a.txt", "changed_paths.json", "new name.txt", "old name.txt", "ü/b.txt", sh.SPEC_PATH},
                      key=lambda p: p.encode("utf-8"))
    assert tree["sha"] == head
    assert tree["clean"] is True
    assert tree["diff"] == {"base_oid": created["integration_base_oid"], "target_oid": head}
    assert tree["changed_paths"] == expected
    assert tree["changed_paths_digest"] == hashlib.sha256(b"\0".join(p.encode("utf-8") for p in expected)).hexdigest()
    assert tree["changed_paths_truncated"] is False
    # The tree is the verify target: the controller verified exactly that sha.
    assert [r["payload"]["sha"] for r in vh.results(rp, body)] == [head]
    # verify green → review; no reviewer is pinned here (§9, PR 12).
    assert vh.decision(result) == {"decision": "blocked", "reason": "review_unavailable"}, result.stdout

    # An uncommitted change is never evidenced: no verify for a dirty tree.
    (root / "a.txt").write_text("dirty\n")
    before = len(vh.results(rp, body))
    vh.cont(rp, body)
    assert _tree(rp, body)["clean"] is False
    assert len(vh.results(rp, body)) == before
    # Re-observing the same tree records nothing new.
    count = len(vh.of_type(rp, body, "evidence.tree"))
    vh.cont(rp, body)
    assert len(vh.of_type(rp, body, "evidence.tree")) == count


def test_changed_paths_escape_non_utf8_bytes_and_percent_bijectively(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 v2.10(PR 2 모호점 9): `changed_paths` 항목은 UTF-8로 무효인 바이트와 리터럴 `%`만 `%XX`(대문자 hex)로 escape한 문자열이다 — 전단사이고 정렬·dedup·digest는 raw 바이트 기준."""
    rp, body = vh.setup(af_bin, tmp_path, [])
    root = vh.ws(body)
    raw = [b"bad\xff\xfe.txt", b"100%.txt", b"%41.txt", "é.txt".encode("utf-8"), b"plain.txt"]
    spec = sh.SPEC_PATH.encode()  # the committed spec artifact (design §9)
    for name in raw:
        with open(os.path.join(os.fsencode(root), name), "wb") as handle:
            handle.write(b"x\n")
    rp.git("add", "-A", cwd=root)
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "bytes", cwd=root)
    vh.cont(rp, body)
    tree = _tree(rp, body)
    want_raw = sorted([*raw, spec])
    assert tree["changed_paths"] == ["%2541.txt", sh.SPEC_PATH, "100%25.txt", "bad%FF%FE.txt", "plain.txt", "é.txt"]
    assert [_decode(p) for p in tree["changed_paths"]] == want_raw
    assert len(set(tree["changed_paths"])) == len(raw) + 1
    assert tree["changed_paths_digest"] == hashlib.sha256(b"\0".join(want_raw)).hexdigest()


def test_default_verify_stacks_is_all_and_affected_requires_team_declaration(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 R15 D-P5·§7.1: `policy.verify.stacks` 기본은 `all`이고 `affected`는 팀 envelope 선언이 있을 때만 pin된다; 1a 단일 스택에서 verify가 도는 스택은 그 스택 하나(affected 함수 연결)이고 cwd는 그 스택의 root다."""
    gates = [vh.gate("test", ["python3", "gate.py"])]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={"gate.py": PASS},
                        extra_env={"AGENT_FLOW_VERIFY_STACKS": "affected"}, judge_inputs=["gate.py"])
    pinned = sh.one(rp, body["run"], "bundle.pinned")["profile"]
    assert pinned["policy"]["verify"]["stacks"] == "all"
    vh.work(rp, body, {"src/a.py": "a = 1\n"})
    vh.cont(rp, body)
    [done] = vh.results(rp, body)
    assert (done["payload"]["stack_id"], done["payload"]["result"]) == ("default", "green")
    assert vh.receipt(rp, body)["root"] == "."
    sh.af(rp, "abort", "--run", body["run"])

    # A team declaration may choose `affected`; the single stack still runs at its root.
    team = tmp_path / "team"
    rp2 = sh.setup(af_bin, team, files={"svc/gate.py": PASS})
    sh.write(rp2.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml(gates, judge_inputs=["svc/gate.py"]))
    sh.team(rp2, "schema: 1\nstacks:\n  - {id: svc, profile: fixture, root: svc}\n"
                 "policy_envelope:\n  verify: {stacks: affected}\n")
    body2, _ = sh.ok_start(rp2, "--spec", str(sh.spec_file(rp2)))
    sh.to_work(rp2, body2["run"], ws=sh.ws_of(body2))
    pinned2 = sh.one(rp2, body2["run"], "bundle.pinned")["profile"]
    assert pinned2["policy"]["verify"]["stacks"] == "affected"
    assert [s["id"] for s in pinned2["stacks"]] == ["svc"]
    vh.work(rp2, body2, {"docs/readme.md": "unclassified path → all\n"})
    vh.cont(rp2, body2)
    [done2] = vh.results(rp2, body2)
    assert (done2["payload"]["stack_id"], done2["payload"]["result"]) == ("svc", "green")
    assert vh.receipt(rp2, body2)["root"] == "svc"
    assert vh.gate_of(vh.receipt(rp2, body2), "test")["cwd"] == "svc"


def test_flaky_verify_keeps_fail_and_is_never_readopted(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 product-gaps G-P10: `fail`은 `rerun_on_fail`(기본 1)만큼 같은 sha·같은 checkout에서 재실행하고, 결과가 다르면 `evidence.verify{flaky: true}`이되 key는 `fail` 그대로다 — flaky receipt는 같은 sha에서 green으로 재채택되지 않는다."""
    marker = Path("/dev/shm") / f"af-flaky-{uuid.uuid4().hex}"
    script = vh.gate_script(f"""
import pathlib
m = pathlib.Path({str(marker)!r})
if m.exists():
    junit([('test_ok', 'passed')])
    raise SystemExit(0)
m.write_text('1')
junit([('test_ok', 'failed')])
raise SystemExit(1)
""")
    try:
        rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": script},
                            judge_inputs=["gate.py"])
        assert sh.one(rp, body["run"], "policy.pinned")["verify"]["rerun_on_fail"] == 1
        head = vh.work(rp, body, {"a.txt": "a\n"})
        result = vh.cont(rp, body)
        done = vh.results(rp, body)
        final = done[-1]["payload"]
        assert final["sha"] == head
        assert final["result"] == "fail" and final["flaky"] is True
        assert final["rerun_seq"] == done[0]["seq"]
        assert not any(r["payload"]["result"] == "green" for r in done)
        assert vh.decision(result)["decision"] not in {"done", "advance", "review"}
        # The flaky fail stands on this sha: continuing again does not re-adopt or re-run it.
        n = len(vh.of_type(rp, body, "evidence.verify"))
        vh.cont(rp, body)
        assert len(vh.of_type(rp, body, "evidence.verify")) == n
    finally:
        marker.unlink(missing_ok=True)


def test_verify_runs_with_scratch_home_and_no_provider_keys(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9·§13(c) product-gaps G-P8: verify env = allowlist ∩ 비밀 제외 + `HOME=<scratch>`·`XDG_*=<scratch>` + `GIT_CONFIG_NOSYSTEM=1`·`GIT_OPTIONAL_LOCKS=0`; provider API 키·env 비밀은 전달되지 않는다. `run.created`는 `cost.coverage: controller_spawned_only`·`verify_network`(1a `inherit` 미강제 → 1b §32.x `feat/1b-network-gates`: host probe가 가용이면 `none_enforced`)를 기록하고 verify는 `cost.call`을 만들지 않는다."""
    script = vh.gate_script("""
import json, os, pathlib
home = pathlib.Path(os.environ['HOME'])
(home / '.cache').mkdir(parents=True, exist_ok=True)
(home / '.cache' / 'tool-cache').write_text('cached')
print('ENV=' + json.dumps(dict(os.environ), sort_keys=True))
junit([('test_env', 'passed')])
""")
    secrets = {"ANTHROPIC_API_KEY": "sk-ant-api03-" + "a" * 40, "OPENAI_API_KEY": "sk-proj-" + "b" * 40,
               "GH_TOKEN": "ghp_" + "c" * 36, "AWS_SECRET_ACCESS_KEY": "d" * 40, "MY_SERVICE_PASSWORD": "hunter2",
               "LANG": "C.UTF-8",
               # Not secret-shaped, still outside the allowlist: provider routing and leaked env.
               "ANTHROPIC_BASE_URL": "https://proxy.invalid", "PYTHONPATH": "/leader/src",
               "AF_FIXTURE_UNLISTED": "plain"}
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": script},
                        judge_inputs=["gate.py"])
    created = sh.one(rp, body["run"], "run.created")
    assert created["cost"] == {"coverage": "controller_spawned_only"}
    # 1b (§32.x feat/1b-network-gates): the start probe pins the mode — `none_enforced` where
    # this host can make a network namespace, `inherit` (with the probe's errno) where not.
    assert created["verify_network"] == ("none_enforced" if vh.host_isolates() else "inherit")
    assert created["verify_network_probe"]["available"] is (created["verify_network"] == "none_enforced")
    calls = len(vh.of_type(rp, body, "cost.call"))
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body, extra_env=secrets)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    rec = vh.receipt(rp, body)
    out = vh.gate_of(rec, "test")["stdout"]
    env = json.loads(out.split("ENV=", 1)[1].splitlines()[0])
    for key in secrets:
        if key != "LANG":
            assert key not in env, key
    for key, value in secrets.items():
        if key != "LANG":
            assert value not in out
    home = env["HOME"]
    # The scratch is the per-verify directory; the receipt writes it as `$VERIFY_SCRATCH`
    # (§9 v2.10.13 output paths) — never the user's HOME.
    assert home == "$VERIFY_SCRATCH"
    for key in ("XDG_CONFIG_HOME", "XDG_CACHE_HOME", "XDG_DATA_HOME", "XDG_STATE_HOME", "TMPDIR"):
        assert env[key].startswith(home), key
    assert env["GIT_CONFIG_NOSYSTEM"] == "1" and env["GIT_OPTIONAL_LOCKS"] == "0"
    assert env.get("LANG") == "C.UTF-8"
    assert rec["env_keys"] == sorted(env)
    assert not (rp.home / ".cache" / "tool-cache").exists()
    assert len(vh.of_type(rp, body, "cost.call")) == calls


def test_verify_cannot_read_credential_canaries_outside_the_enumerated_set(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 G-P8 v2.10(high 4; PR 8 profile 단위 → PR 10 verify 경로): 제어기 verify 경로의 gate는 `$HOME/.ssh`·`$HOME/.config/gh`·runtime root ledger·다른 checkout(leader·int ws)·열거 밖 임시 루트의 canary를 읽을 수 없다; 자기 checkout과 열거된 시스템 경로는 읽는다."""
    rp = sh.setup(af_bin, tmp_path, files={"README.md": "base\n"})
    outside = tmp_path / "outside" / "canary.txt"
    canaries = {
        "ssh": rp.home / ".ssh" / "id_ed25519",
        "gh": rp.home / ".config" / "gh" / "hosts.yml",
        "leader": rp.leader / "leader-canary.txt",
        "outside": outside,
    }
    for path in canaries.values():
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("CANARY-SECRET\n")
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml([vh.gate("probe", ["python3", "probe.py"])], judge_inputs=["README.md"]))
    body, _ = sh.ok_start(rp, "--profile", "fixture", "--allow-dirty", "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    canaries["ledger"] = sh.ledger_path(rp, body["run"])
    canaries["int_ws"] = vh.ws(body) / "README.md"
    probe = vh.gate_script(f"""
import json
targets = {json.dumps({k: str(v) for k, v in canaries.items()})}
seen = {{}}
for name, path in targets.items():
    try:
        with open(path) as handle:
            seen[name] = 'READ:' + handle.read(6)
    except OSError as error:
        seen[name] = 'denied'
with open('probe.py') as own:
    seen['own_checkout'] = 'READ' if own.read(10) else 'empty'
with open('/usr/bin/env', 'rb') as system:
    seen['system'] = 'READ' if system.read(4) else 'empty'
print('SEEN=' + json.dumps(seen, sort_keys=True))
leaked = [k for k, v in seen.items() if v.startswith('READ:')]
junit([('test_canaries', 'failed' if leaked else 'passed')])
raise SystemExit(1 if leaked else 0)
""")
    vh.work(rp, body, {"probe.py": probe})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    seen = json.loads(vh.gate_of(rec, "probe")["stdout"].split("SEEN=", 1)[1].splitlines()[0])
    assert {k: seen[k] for k in canaries} == {k: "denied" for k in canaries}
    assert seen["own_checkout"] == "READ" and seen["system"] == "READ"
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"


def test_spec_evidence_comes_from_the_controller_receipt_and_the_diff(af_bin, tmp_path: Path):
    """원장 #118·#134 — 유지(criterion마다 verifier 1개: `kind=test`는 제어기 재실행 JUnit에서 같은 이름의 테스트가 통과했을 때만, `kind=symbol`은 `base_oid..HEAD` diff 추가 줄에 있을 때만 met; `manual`은 승인 레코드 몫이라 여기서 기록하지 않는다)."""
    script = vh.gate_script("""
import pathlib
ok = pathlib.Path('flag.txt').exists()
junit([('test_flag', 'passed' if ok else 'failed'), ('test_other', 'passed')])
raise SystemExit(0 if ok else 1)
""")
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": script})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]))
    spec = sh.write(tmp_path / "spec.md", "# SPEC\n\n"
                    "- S1: adds a flag (verify: test test_flag)\n"
                    "- S2: the option string exists (verify: symbol --flag)\n"
                    "- S3: documented (verify: manual)\n")
    body, _ = sh.ok_start(rp, "--profile", "fixture", "--spec", str(spec))
    sh.to_work(rp, body["run"], sh.plan_body(("S1", "S2", "S3")))
    # First commit: the symbol is added, the test still fails.
    first = vh.work(rp, body, {".agent-flow/spec.md": spec.read_text(), "cli.py": "OPTION = '--flag'\n"})
    vh.cont(rp, body)
    specs = {(r["payload"]["spec_id"], r["payload"]["sha"]): r["payload"] for r in vh.of_type(rp, body, "evidence.spec")}
    assert specs[("S1", first)]["met"] is False
    assert specs[("S2", first)]["met"] is True
    assert specs[("S1", first)]["verifier"] == {"kind": "test", "target": "test_flag"}
    assert ("S3", first) not in specs
    # A worker-written JUnit file claiming test_flag passed is not the receipt.
    second = vh.work(rp, body, {"flag.txt": "x\n"})
    vh.cont(rp, body)
    specs = {(r["payload"]["spec_id"], r["payload"]["sha"]): r["payload"] for r in vh.of_type(rp, body, "evidence.spec")}
    assert specs[("S1", second)]["met"] is True and specs[("S1", second)]["spec_rev"] == 1
    assert all(r["payload"]["spec_id"] != "S3" for r in vh.of_type(rp, body, "evidence.spec"))


def test_a_test_target_naming_a_class_is_met_only_when_every_case_of_the_class_passed(af_bin, tmp_path: Path):
    """원장 #118·#134 — 유지(제어기 재실행 JUnit만, 통과하지 않은 같은 이름이 있으면 미충족) — 동결표 G1-a: `verify: test <대상>`이 JUnit `classname`과 같으면(JVM `--tests FQCN` 표기) 그 클래스 case가 1개 이상이고 전부 passed일 때만 met이다; case가 없는 클래스는 미충족이고 `classname.name` 표기는 그대로다."""
    script = vh.gate_script("""
import pathlib
ok = pathlib.Path('flag.txt').exists()
junit([('test_a', 'passed'), ('test_b', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")
    rp = sh.setup(af_bin, tmp_path, files={"gate.py": script})
    sh.write(rp.leader / ".agent-flow" / "profiles" / "fixture.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["gate.py"]))
    spec = sh.write(tmp_path / "spec.md", "# SPEC\n\n"
                    "- S1: the class works (verify: test fixture)\n"
                    "- S2: one case works (verify: test fixture.test_a)\n"
                    "- S3: another class (verify: test other)\n")
    body, _ = sh.ok_start(rp, "--profile", "fixture", "--spec", str(spec))
    sh.to_work(rp, body["run"], sh.plan_body(("S1", "S2", "S3")))
    met = lambda sha: {r["payload"]["spec_id"]: r["payload"]["met"]  # noqa: E731
                       for r in vh.of_type(rp, body, "evidence.spec") if r["payload"]["sha"] == sha}
    first = vh.work(rp, body, {".agent-flow/spec.md": spec.read_text()})
    vh.cont(rp, body)
    assert met(first) == {"S1": False, "S2": True, "S3": False}
    second = vh.work(rp, body, {"flag.txt": "x\n"})
    vh.cont(rp, body)
    assert met(second) == {"S1": True, "S2": True, "S3": False}
