"""managed render 사본은 worker 시작마다 자기 이름의 파일이다 — 형제 가지의 동시 시작이 서로의 render를 덮어쓰지 못한다.

fan-out 가지(`af run-tasks --task tN`, 별도 프로세스)는 같은 run에서 동시에 시작한다. 시작마다 같은 이름
(`render/managed.md`·`managed-prefix.md`·`managed-suffix.md`)으로 쓰면 나중 시작이 먼저 시작한 worker의 prefix(sandbox
입력 파일, 경로로 전달)와 `render.emitted`의 `render_ref`(`continue`·`af render`가 되찾는 사본)를 덮어쓴다.

`tests/test_parallel.py`의 하니스와 가짜 worker(`codex` 이름의 고정 스크립트)만 쓴다. 모델 호출은 없다.
"""

from __future__ import annotations

import hashlib
import json
from pathlib import Path

import start_helpers as sh
import test_parallel as tp

# worker: argv의 마지막 인자(첫 메시지)에서 prefix 경로를 찾아 그 바이트의 sha256 또는 errno를 scratch에 남긴다.
# `WAIT_GO`면 t1은 `go` 파일이 생길 때까지 기다린 뒤 읽는다(그 사이 t2가 시작·종료한다). 60초 안에 `go`가 없으면 읽지 않고 오류로 남겨 시험이 실패한다.
OBSERVE = r'''
import hashlib, re
def observe():
    out = {}
    if WAIT_GO and TASK == "t1":
        go = Path("go")
        deadline = time.monotonic() + 60
        while not go.exists() and time.monotonic() < deadline:
            time.sleep(0.05)
        if not go.exists():
            out["error"] = "go file never appeared"
    # The whole path between the fixed sentence boundaries (a path may hold spaces).
    found = re.search(r"^Read and follow the stable instructions in (.+) before working\.$", sys.argv[-1], re.M)
    out["path"] = found.group(1) if found else None
    if "error" in out:
        pass
    elif found is None:
        out["error"] = "no prefix path in argv"
    else:
        try:
            out["sha256"] = hashlib.sha256(Path(found.group(1)).read_bytes()).hexdigest()
        except OSError as e:
            out["errno"] = e.errno
            out["error"] = str(e)
    Path(".agent-flow-scratch").mkdir(exist_ok=True)
    Path(".agent-flow-scratch/observed.json").write_text(json.dumps(out))
observe()
own()
finish()
'''
SEQUENTIAL = "WAIT_GO = True\n" + OBSERVE
SIMULTANEOUS = "WAIT_GO = False\n" + OBSERVE


def _emitted(rp, body) -> dict[str, dict]:
    """task → 그 가지의 `render.emitted` payload (가지마다 한 건)."""
    rows = [r for r in tp.records(rp, body, "render.emitted") if r.get("task") in ("t1", "t2")]
    assert sorted(r["task"] for r in rows) == ["t1", "t2"], rows
    return {r["task"]: r["payload"] for r in rows}


def _observed(rp, body, task: str) -> dict:
    checkout = Path(tp.allocation(rp, body, task)["path"])
    return json.loads((checkout / ".agent-flow-scratch/observed.json").read_text())


def _copy(rp, body, payload: dict) -> Path:
    """`render_ref.path`(`runs/<run>/render/<name>`)가 가리키는 run 디렉터리 안의 사본."""
    prefix = f"runs/{body['run']}/render/"
    path = payload["render_ref"]["path"]
    assert path.startswith(prefix) and "/" not in path[len(prefix):] and path[len(prefix):], path
    return sh.ledger_path(rp, body["run"]).parent / "render" / path[len(prefix):]


def _both_launched(af_bin: Path, tmp_path: Path):
    """t1·t2가 같은 run에서 모두 시작하고 끝난 fan-out run."""
    rp, body = tp.setup(af_bin, tmp_path, worker=SIMULTANEOUS)
    tp.to_spawn(rp, body)
    p1 = tp.launch(rp, body, "t1")
    p2 = tp.launch(rp, body, "t2")
    for p in (p1, p2):
        rc, out, err = tp.done_with(p)
        assert rc == 0, out + err
    return rp, body


def _assert_each_copy_is_its_own(rp, body, emitted: dict[str, dict]) -> None:
    paths = {task: p["render_ref"]["path"] for task, p in emitted.items()}
    assert paths["t1"] != paths["t2"], paths
    for task, payload in emitted.items():
        data = _copy(rp, body, payload).read_bytes()
        assert hashlib.sha256(data).hexdigest() == payload["render_digest"] == payload["render_ref"]["sha256"], task
        # prefix·suffix 사본도 같은 시작의 이름을 따라가고 자기 digest를 담는다(argv·sandbox 입력 파일이 이 경로다).
        stem = _copy(rp, body, payload).name.removesuffix(".md")
        assert stem.startswith("managed-"), stem
        for part in ("prefix", "suffix"):
            held = (_copy(rp, body, payload).parent / f"{stem}-{part}.md").read_bytes()
            assert hashlib.sha256(held).hexdigest() == payload[f"{part}_digest"], (task, part)


def test_a_running_worker_reads_its_own_prefix_after_a_sibling_launch(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — t1 worker가 시작한 뒤(prefix 경로는 argv에 있다) t2가 시작·종료해도, t1은 자기 argv의 prefix 경로에서
    자기 `render.emitted.prefix_digest`의 바이트를 읽는다. 시작마다 같은 이름이면 t2의 시작이 그 파일을 새 inode로 바꿔
    Landlock이 t1 입력 파일 규칙으로 묶은 inode를 잃고 t1은 자기 prefix를 읽지 못한다(EACCES; macOS Seatbelt는 같은 이름의
    t2 prefix를 읽을 것으로 추정한다 — 미측정). 두 가지의 `render_ref.path`는 서로 다르고 각 사본은 자기 `render_digest`를 담는다."""
    rp, body = tp.setup(af_bin, tmp_path, worker=SEQUENTIAL)
    tp.to_spawn(rp, body)
    p1 = tp.launch(rp, body, "t1")
    tp.wait(lambda: tp.of_task(rp, body, "managed.started", "t1"))
    p2 = tp.launch(rp, body, "t2")
    tp.wait(lambda: tp.of_task(rp, body, "managed.started", "t2"))
    rc2, out2, err2 = tp.done_with(p2)
    assert rc2 == 0, out2 + err2
    (Path(tp.allocation(rp, body, "t1")["path"]) / "go").write_text("go")
    rc1, out1, err1 = tp.done_with(p1)
    assert rc1 == 0, out1 + err1
    emitted = _emitted(rp, body)
    observed = _observed(rp, body, "t1")
    assert observed.get("sha256") == emitted["t1"]["prefix_digest"], observed
    assert emitted["t1"]["prefix_digest"] != emitted["t2"]["prefix_digest"]
    _assert_each_copy_is_its_own(rp, body, emitted)


SIMULTANEOUS_RUNS = 4


def test_simultaneous_branch_launches_each_read_their_own_prefix(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 두 가지를 동시에 시작해도 각 worker는 자기 argv의 prefix 경로에서 자기 `render.emitted.prefix_digest`의
    바이트를 읽는다(다른 가지의 prefix도, 오류도 아니다). 두 가지의 `render_ref.path`는 서로 다르고 각 사본은 자기
    `render_digest`를 담는다. 시작 순서가 시각에 달려 있으므로 따로 만든 run 네 개(`SIMULTANEOUS_RUNS`)에서 매번, 두 가지 모두에
    대해 확인한다. 수정 전 코드(같은 이름)에서는 관찰한 16회 모두 한쪽이 자기 prefix를 읽지 못했지만 이는 시각에 달린
    관찰이다 — 수정 전 코드에서 결정적으로 RED가 되는 것은 두 `render_ref.path`가 서로 다르다는 단언이다."""
    for i in range(SIMULTANEOUS_RUNS):
        root = tmp_path / f"run{i}"
        root.mkdir()
        rp, body = _both_launched(af_bin, root)
        emitted = _emitted(rp, body)
        assert emitted["t1"]["prefix_digest"] != emitted["t2"]["prefix_digest"]
        for task in ("t1", "t2"):
            observed = _observed(rp, body, task)
            assert observed.get("sha256") == emitted[task]["prefix_digest"], (i, task, observed)
        _assert_each_copy_is_its_own(rp, body, emitted)


def test_the_earlier_launch_render_is_refound_after_a_sibling_launch(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — 같은 run에서 두 가지를 모두 시작한 뒤에도 `af render --task <id>`(해당 attempt token)는 각 가지의 기록된
    render를 그 바이트 그대로 다시 낸다(출력 sha256 == `render.emitted.render_digest`). managed render의 digest는 원장에서 다시
    계산한 본문이 아니라 prefix + managed 접미부라 사본에서만 되찾을 수 있다: 사본이 시작마다 덮어써지면 먼저 시작한 가지의
    render는 되찾지 못하고(`render unavailable`, 빈 출력) 사본이 필요한 `continue`는 `blocked(bundle_invalid)`다."""
    rp, body = _both_launched(af_bin, tmp_path)
    emitted = _emitted(rp, body)
    for task in ("t1", "t2"):
        result = sh.af(rp, "render", "--task", task, "--run", body["run"],
                       extra_env={"AF_ATTEMPT_TOKEN": sh.attempt_token(rp, body["run"], task)})
        assert result.returncode == 0, result.stdout + result.stderr
        assert "render unavailable" not in result.stderr, result.stderr
        assert hashlib.sha256(result.stdout.encode()).hexdigest() == emitted[task]["render_digest"], (task, result.stderr)
