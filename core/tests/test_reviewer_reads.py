"""The reviewer reads only what it is handed (#111 P1·P2, design §7·§8 reviewer).

A reviewer is launched by `af continue` on the run's `review` node under the
reviewer Landlock profile (``af-sandbox`` ``reviewer_profile``). The profile
is an enumerated allow-list in the managed worker's shape: the system read
set verify uses, the pinned provider's own directory, the reviewed checkout
(read only), the prompt files and CA copy the controller hands it, and its own
scratch and provider state home — nothing else, no `/` read, no `/dev/shm`,
no parent `review-<n>` directory, ``/proc/self`` only, and an environment
that names its keys instead of inheriting `continue`'s.

Each guard here runs the fixture reviewer *in the reviewer's place* and has it
try what a reviewer must not do. The fixture logs only the outcome (``read``,
``read:marker`` or the errno name), never the bytes it read. Every canary is
first shown to be readable outside the sandbox, so an ``EACCES`` inside it is
the profile's doing.

Nothing here imports the implementation.
"""

from __future__ import annotations

import os
import uuid
from pathlib import Path

import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

MARK = "AF-REVIEWER-CANARY-7f3c"


def _setup(af_bin: Path, tmp_path: Path):
    rp, body, _ = rh.setup(af_bin, tmp_path, spec="# SPEC\n\n" + rh.SECRET_REQUIREMENT)
    return rp, body


def _review(rp, body, table: dict, extra_env: dict | None = None):
    """The worker's green commit, then `continue` with ``table`` for the fixture."""
    rh.config(rp.tmp, table)
    sha = vh.work(rp, body, {"flag.txt": "x\n"})
    result = vh.cont(rp, body, extra_env=extra_env)
    return sha, result


def _approved(rp, body, result) -> None:
    assert result.returncode == 0, result.stdout + result.stderr
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    verdicts = sorted((r["payload"]["reviewer"], r["payload"]["verdict"]) for r in rh.reviews(rp, body))
    assert verdicts == [("claude", "approve"), ("codex", "approve")], verdicts


def _probes(rp, provider: str) -> dict:
    [launch] = rh.launches(rp, provider)
    return launch["probes"]


def test_reviewer_cannot_read_run_state_logins_or_the_supervisor_outside_its_paths(af_bin: Path, tmp_path: Path):
    """#111 P1 RED/GREEN — reviewer 자리의 프로세스는 run 디렉터리 ledger, 작업 worktree의 handoff.json,
    제어기 HOME의 Codex 로그인(reviewer 사본의 원본), 감독자(`continue`)의 /proc/<pid>/environ을 읽지 못한다(EACCES).
    열거 읽기 목록 밖이기 때문이다 — 차단 목록이 아니다. reviewer는 그래도 verdict를 낸다.
    (/proc/<pid>/environ은 `/` 읽기 profile에서도 EACCES였다: Landlock이 domain 밖 프로세스에 대한 ptrace
    접근을 막는다 — 여기서는 그 성질이 `/proc/self`만 여는 profile에서도 유지됨을 고정한다.)"""
    rp, body = _setup(af_bin, tmp_path)
    login = sh.write(rp.home / ".codex" / "auth.json", '{"fixture": "%s"}\n' % MARK)
    ledger = lf.run_dir(rp.common, body["run"]) / "ledger.jsonl"
    handoff = vh.ws(body) / ".agent-flow-scratch" / "handoff.json"
    probes = [str(ledger), str(handoff), str(login), "/proc/{ppid}/environ"]
    sha, result = _review(rp, body, {"*": {"probe": probes, "marker": MARK}},
                          extra_env={"AF_REVIEWER_CANARY": MARK})
    # Each canary is there and readable outside the sandbox.
    for path in (ledger, handoff, login):
        assert path.is_file() and path.read_bytes(), path
    _approved(rp, body, result)
    for provider in rh.PROVIDERS:
        assert _probes(rp, provider) == {p: "EACCES" for p in probes}, provider


def test_reviewer_environment_is_explicit_and_cannot_render_a_worker_task(af_bin: Path, tmp_path: Path):
    """#111 P2 RED/GREEN — `continue`가 AF_ATTEMPT_TOKEN·AGENT_FLOW_STATE_ROOT를 가진 채 돌아도
    reviewer 환경에는 둘 다 없고(명시 env 목록, inherit_env=false), reviewer 자리에서
    `af render --task t1`은 worker 과제 render(요구문 본문)를 받지 못한다."""
    rp, body = _setup(af_bin, tmp_path)
    token = sh.attempt_token(rp, body["run"])
    state_root = str(sh.state_root(rp))
    # The token is good outside the reviewer: the worker render carries the requirement text.
    outside = sh.af(rp, "render", "--task", "t1", "--run", body["run"],
                    extra_env={"AF_ATTEMPT_TOKEN": token, "AGENT_FLOW_STATE_ROOT": state_root})
    assert outside.returncode == 0 and "PINEAPPLE-REQUIREMENT-TEXT" in outside.stdout, outside.stdout + outside.stderr
    render = [str(af_bin), "render", "--task", "t1", "--run", body["run"]]
    sha, result = _review(rp, body, {"*": {"exec": render, "exec_cwd": str(rp.leader),
                                                 "marker": "PINEAPPLE-REQUIREMENT-TEXT"}},
                          extra_env={"AF_ATTEMPT_TOKEN": token, "AGENT_FLOW_STATE_ROOT": state_root,
                                     "AF_REVIEWER_CANARY": MARK})
    _approved(rp, body, result)
    for provider in rh.PROVIDERS:
        [launch] = rh.launches(rp, provider)
        keys = set(launch["env_keys"])
        assert not keys & {"AF_ATTEMPT_TOKEN", "AGENT_FLOW_STATE_ROOT", "AF_REVIEWER_CANARY"}, (provider, keys)
        # The property is that the worker render never reaches the reviewer.
        # Its exit code is not: without a token `af render` still answers (rc 0, no task text), and
        # whether the reviewer can exec `af` at all is the read set's business (#111 P1).
        assert launch["exec"].get("marker") is not True, (provider, launch["exec"])


def test_reviewer_cannot_read_controller_files_beside_its_own_review_paths(af_bin: Path, tmp_path: Path):
    """#111 P1 — reviewer는 자기 `review-<n>` 안에서도 자기에게 건넨 경로만 읽는다: `review-<n>` 자체와
    제어기의 `ctl/`(reviewer pid 기록) 목록, 먼저 돈 다른 reviewer의 provider 상태 home은 EACCES다(디렉터리째 허용 아님)."""
    rp, body = _setup(af_bin, tmp_path)
    # Paths relative to `review-<n>`, the parent of the reviewer's HOME. The
    # peer's home exists only for the reviewer that runs second.
    table = {name: {"probe_base": [".", "ctl", f"home-{other}"]}
             for name, other in (("claude", "codex"), ("codex", "claude"))}
    sha, result = _review(rp, body, table)
    _approved(rp, body, result)
    peers = []
    for provider in rh.PROVIDERS:
        [launch] = rh.launches(rp, provider)
        other = "codex" if provider == "claude" else "claude"
        base = Path(launch["home"]).parent
        assert (base / "ctl").is_dir() and (base / f"home-{other}").is_dir()
        got = launch["probes_base"]
        assert {k: got[k] for k in (".", "ctl")} == {".": "EACCES", "ctl": "EACCES"}, (provider, got)
        assert got[f"home-{other}"] in ("EACCES", "ENOENT"), (provider, got)
        peers.append(got[f"home-{other}"])
    assert sorted(peers) == ["EACCES", "ENOENT"], peers


def test_reviewer_has_no_shared_memory_directory(af_bin: Path, tmp_path: Path):
    """#111 P1 — reviewer profile에는 `/dev/shm`이 없다: 다른 프로세스가 둔 canary를 읽지 못하고(EACCES)
    거기에 쓰지도 못한다. 장치 파일(/dev/null 등)은 그대로다."""
    rp, body = _setup(af_bin, tmp_path)
    canary = Path("/dev/shm") / f"af-reviewer-canary-{uuid.uuid4().hex}"
    canary.write_text(MARK, encoding="utf-8")
    try:
        sha, result = _review(rp, body, {"*": {"probe": [str(canary), "/dev/null"], "marker": MARK,
                                               "create": [f"/dev/shm/af-reviewer-made-{uuid.uuid4().hex}"]}})
        _approved(rp, body, result)
        for provider in rh.PROVIDERS:
            [launch] = rh.launches(rp, provider)
            assert launch["probes"] == {str(canary): "EACCES", "/dev/null": "read"}, provider
            assert set(launch["created"].values()) == {"EACCES"}, (provider, launch["created"])
    finally:
        canary.unlink()
        for leftover in Path("/dev/shm").glob("af-reviewer-made-*"):
            leftover.unlink()


def test_reviewer_gets_its_own_auth_keys_the_proxy_and_a_controller_copy_of_the_ca_by_name(
        af_bin: Path, tmp_path: Path):
    """#111 P1 — 명시 env 목록의 양성 쪽: 각 reviewer는 자기 provider의 인증 키만(`launch::auth_env`),
    검증된 proxy 설정, 그리고 CA 변수를 받는다. CA 변수는 원본 경로가 아니라 제어기가 `review-<n>/ca-<provider>/`에
    둔 사본을 가리키고 reviewer는 그 사본만 읽는다(원본 디렉터리는 읽기 목록 밖: EACCES)."""
    rp, body = _setup(af_bin, tmp_path)
    ca_dir = tmp_path / "ca-origin"
    ca = sh.write(ca_dir / "bundle.pem", "-----BEGIN CERTIFICATE-----\n%s\n-----END CERTIFICATE-----\n" % MARK)
    env = {"ANTHROPIC_API_KEY": "fixture-anthropic", "OPENAI_API_KEY": "fixture-openai",
           "HTTPS_PROXY": "http://proxy.example:3128", "NO_PROXY": "localhost",
           "SSL_CERT_FILE": str(ca), "NODE_EXTRA_CA_CERTS": str(ca)}
    table = {"*": {"env_paths": ["SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS"], "probe": [str(ca)], "marker": MARK,
                   "env_values": ["HTTPS_PROXY", "https_proxy", "NO_PROXY", "no_proxy"]}}
    sha, result = _review(rp, body, table, extra_env=env)
    _approved(rp, body, result)
    own = {"claude": "ANTHROPIC_API_KEY", "codex": "OPENAI_API_KEY"}
    for provider in rh.PROVIDERS:
        [launch] = rh.launches(rp, provider)
        keys = set(launch["env_keys"])
        other = own["codex" if provider == "claude" else "claude"]
        assert own[provider] in keys and other not in keys, (provider, keys)
        assert launch["env_values"] == {"HTTPS_PROXY": "http://proxy.example:3128",
                                        "https_proxy": "http://proxy.example:3128",
                                        "NO_PROXY": "localhost", "no_proxy": "localhost"}, provider
        base = Path(launch["home"]).parent
        for key in ("SSL_CERT_FILE", "NODE_EXTRA_CA_CERTS"):
            got = launch["env_paths"][key]
            assert got == {"value": str(base / f"ca-{provider}" / f"{key}.pem"), "read": "read:marker"}, (provider, got)
        assert launch["probes"] == {str(ca): "EACCES"}, provider
