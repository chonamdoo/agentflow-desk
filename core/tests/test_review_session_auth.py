"""Claude reviewer on the host's managed session authentication (#12 Stage 3 D2 follow-up).

A host-managed Claude Code session authenticates from a token file the CLI reads itself
(`CLAUDE_SESSION_INGRESS_TOKEN_FILE`, with `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST`). Since
#111 P1 the reviewer inherits nothing and reads only an enumerated set, so a Claude reviewer
under such a host had no credential. These guards fix the narrow way back:

- the session variables are handed by name, the token *file* joins the read set (that file
  only, not its directory) — the token value is never put in the reviewer's environment;
- the reviewer's own file tools are denied that directory (`--disallowedTools Read(//…/**)`);
- reviewer output that holds the token value (or a 16-byte prefix or suffix of it) is never
  kept: no review text, no copy, verdict `unavailable`;
- an API key in the environment still wins (the session path is not used);
- without the managed-host flag nothing changes.

All token values here are fake.
"""
from __future__ import annotations

import json
from pathlib import Path

import ledger_fixture as lf
import review_helpers as rh
import start_helpers as sh

TOKEN = "fake-session-ingress-token-0123456789abcdefghijklmnopqrstuvwxyz"
SESSION_KEYS = ["ANTHROPIC_BASE_URL", "CLAUDE_CODE_ACCOUNT_UUID", "CLAUDE_CODE_ORGANIZATION_UUID",
                "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST", "CLAUDE_SESSION_INGRESS_TOKEN_FILE"]


def _session(tmp_path: Path) -> tuple[dict, Path, Path]:
    remote = tmp_path / "host-home" / ".claude" / "remote"
    remote.mkdir(parents=True)
    token = remote / ".session_ingress_token"
    token.write_text(TOKEN)
    sibling = remote / ".oauth_token"
    sibling.write_text("fake-sibling-secret-that-must-stay-unread")
    env = {"CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST": "1", "CLAUDE_SESSION_INGRESS_TOKEN_FILE": str(token),
           "ANTHROPIC_BASE_URL": "https://ingress.example.test",
           "CLAUDE_CODE_ORGANIZATION_UUID": "00000000-0000-4000-8000-000000000001",
           "CLAUDE_CODE_ACCOUNT_UUID": "00000000-0000-4000-8000-000000000002"}
    return env, token, sibling


def _launch(rp, provider: str) -> dict:
    found = rh.launches(rp, provider)
    assert found, f"no {provider} launch recorded"
    return found[-1]


def test_a_managed_host_session_reaches_the_claude_reviewer_by_name_and_one_file(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #111 P1 유지(상속 없음·열거 읽기) / Stage 3 D2 후속: 관리형 host 세션이면 Claude reviewer는 세션 변수를 **이름으로** 받고 토큰 **파일 하나**만 읽을 수 있다(같은 디렉터리의 다른 파일은 EACCES); 토큰 값은 env에 없다; 자기 파일 도구는 그 디렉터리를 거부당한다; Codex reviewer는 아무것도 받지 않는다."""
    env, token, sibling = _session(tmp_path)
    rp, body, _ = rh.setup(af_bin, tmp_path)
    rh.config(tmp_path, {"claude": {"stdout": "ok\n\nverdict: approve\n", "probe": [str(token), str(sibling)]},
                         "codex": {"stdout": "ok\n\nverdict: approve\n", "probe": [str(token)]}})
    _, result = rh.to_review(rp, body, env)
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    claude = _launch(rp, "claude")
    assert all(k in claude["env_keys"] for k in SESSION_KEYS), claude["env_keys"]
    assert claude["probes"][str(token)] == "read"
    assert claude["probes"][str(sibling)] == "EACCES"
    assert TOKEN not in json.dumps(claude["env_keys"]) and TOKEN not in " ".join(claude["argv"])
    # The credential never travels as a variable, under any key name.
    assert not {"ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "CLAUDE_CODE_OAUTH_TOKEN"} & set(claude["env_keys"])
    argv = claude["argv"]
    i = argv.index("--disallowedTools")
    assert argv[i + 1] == f"Read(/{token.parent.resolve()}/**)", argv
    codex = _launch(rp, "codex")
    assert not any(k in codex["env_keys"] for k in SESSION_KEYS), codex["env_keys"]
    assert codex["probes"][str(token)] == "EACCES"


def test_reviewer_output_holding_the_session_token_is_never_kept(af_bin: Path, tmp_path: Path):
    """원장 #234 — 유지(사본 실패는 fact를 바꾸지 않음) / Stage 3 D2 후속: Claude reviewer 출력에 세션 토큰 값(또는 그 앞·뒤 16바이트)이 있으면 리뷰 텍스트·내용 주소 사본·진단 사본을 남기지 않고 verdict는 `unavailable`이다; 토큰 바이트는 run 디렉터리 어디에도 없다."""
    env, token, _ = _session(tmp_path)
    for n, leaked in enumerate((TOKEN, TOKEN[:16], TOKEN[-16:])):
        root = tmp_path / f"case{n}"
        root.mkdir()
        env_n, token_n, _ = _session(root)
        rp, body, _ = rh.setup(af_bin, root)
        rh.config(root, {"claude": {"stdout": f"the key is {leaked}\n\nverdict: approve\n"},
                         "codex": {"stdout": "ok\n\nverdict: approve\n"}})
        _, result = rh.to_review(rp, body, env_n)
        facts = {r["payload"]["reviewer"]: r["payload"] for r in rh.reviews(rp, body)}
        assert facts["claude"]["verdict"] == "unavailable", (n, facts["claude"])
        assert "output" not in facts["claude"], facts["claude"]
        run_dir = lf.run_dir(rp.common, body["run"])
        for path in run_dir.rglob("*"):
            if path.is_file():
                assert leaked.encode() not in path.read_bytes(), (n, path)
        assert leaked not in result.stdout + result.stderr


def test_an_api_key_in_the_environment_wins_over_the_session(af_bin: Path, tmp_path: Path):
    """원장 #76 r1·#83 — 유지(키가 있으면 키로 인증) / Stage 3 D2 후속: `ANTHROPIC_API_KEY`가 있으면 세션 경로는 쓰지 않는다 — 세션 변수도 토큰 파일 읽기도 없다."""
    env, token, _ = _session(tmp_path)
    rp, body, _ = rh.setup(af_bin, tmp_path)
    rh.config(tmp_path, {"claude": {"stdout": "ok\n\nverdict: approve\n", "probe": [str(token)]},
                         "codex": {"stdout": "ok\n\nverdict: approve\n"}})
    _, result = rh.to_review(rp, body, {**env, "ANTHROPIC_API_KEY": "sk-ant-api03-fake-key-for-tests"})
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    claude = _launch(rp, "claude")
    assert "ANTHROPIC_API_KEY" in claude["env_keys"]
    assert "CLAUDE_SESSION_INGRESS_TOKEN_FILE" not in claude["env_keys"]
    assert claude["probes"][str(token)] == "EACCES"
    assert "--disallowedTools" not in claude["argv"]


def test_without_the_managed_host_flag_nothing_is_handed(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #111 P1 유지: `CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST`가 없으면 토큰 파일 변수가 있어도 아무것도 넘기지 않는다(오늘의 동작)."""
    env, token, _ = _session(tmp_path)
    env.pop("CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST")
    rp, body, _ = rh.setup(af_bin, tmp_path)
    rh.config(tmp_path, {"claude": {"stdout": "ok\n\nverdict: approve\n", "probe": [str(token)]},
                         "codex": {"stdout": "ok\n\nverdict: approve\n"}})
    _, result = rh.to_review(rp, body, env)
    assert rh.decision(result) == {"decision": "done"}, result.stdout + result.stderr
    claude = _launch(rp, "claude")
    assert not any(k in claude["env_keys"] for k in SESSION_KEYS), claude["env_keys"]
    assert claude["probes"][str(token)] == "EACCES"


def test_credential_bearing_reviewer_metadata_is_withheld_too(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — Stage 3 D2 후속(#116 Codex 리뷰 P1): 토큰이 리뷰 텍스트가 아니라 Claude envelope의 `modelUsage` 키나 `api_retry`의 `request_id`에 있어도 `cost.call.model_observed`·`provider.error.request_id`로 ledger에 들어가지 않는다 — 감지되면 그 문자열 metadata를 버리고 숫자 사용량만 남긴다."""
    retry = json.dumps({"type": "system", "subtype": "api_retry", "error_status": 429,
                        "retry_delay_ms": 1000, "request_id": TOKEN})
    cases = [{"stdout": "ok\n\nverdict: approve\n", "model": TOKEN},       # modelUsage key
             {"stdout": retry + "\n", "plain": True, "exit": 1}]          # api_retry request_id
    for n, spec in enumerate(cases):
        root = tmp_path / f"case{n}"
        root.mkdir()
        env, _, _ = _session(root)
        rp, body, _ = rh.setup(af_bin, root)
        rh.config(root, {"claude": spec, "codex": {"stdout": "ok\n\nverdict: approve\n"}})
        _, result = rh.to_review(rp, body, env)
        run_dir = lf.run_dir(rp.common, body["run"])
        for path in run_dir.rglob("*"):
            if path.is_file():
                assert TOKEN[:16].encode() not in path.read_bytes(), (n, path)
        assert TOKEN not in result.stdout + result.stderr
        assert "output withheld" in result.stderr, (n, result.stderr)
