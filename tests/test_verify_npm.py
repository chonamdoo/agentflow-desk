"""Node `package-lock.json` → `npm ci` verify provisioning (design §32.x `feat/1b-node-npm-ci`, §9, §13 (ii)).

The fixture project has one `file:` dependency, so `npm ci` needs no
registry: the lock is generated offline with the npm of the pinned node
distribution, the same npm the controller runs.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import boundary_helpers as bh
import start_helpers as sh
import verify_helpers as vh

TOOL_BIN = "#!/usr/bin/env node\nconsole.log('TOOL-X-RAN');\n"
INSTALL_MARK = "vendor/tool-x/INSTALL_RAN"
NO_INSTALL_SCRIPT = f"process.exit(require('fs').existsSync({json.dumps(INSTALL_MARK)}) ? 1 : 0)"


def _node() -> Path:
    """The node the dev container and CI carry, and the npm of its own distribution."""
    search = os.pathsep.join([os.environ.get("PATH", ""), "/opt/node22/bin", "/usr/local/bin"])
    found = shutil.which("node", path=search)
    assert found, "node is required by the npm provisioning guards (CI and the dev container carry it)"
    node = Path(found).resolve()
    assert _npm_cli(node).is_file(), f"no npm in the node distribution of {node}"
    return node


def _npm_cli(node: Path) -> Path:
    return node.parent.parent / "lib" / "node_modules" / "npm" / "bin" / "npm-cli.js"


def _package_json(script: str = "node --test && tool-x", deps: dict | None = None) -> str:
    deps = {"tool-x": "file:vendor/tool-x"} if deps is None else deps
    return json.dumps({"name": "app", "version": "1.0.0", "private": True,
                       "scripts": {"test": script}, "dependencies": deps}, indent=2) + "\n"


FILES = {
    "package.json": _package_json(),
    "vendor/tool-x/package.json": json.dumps({
        "name": "tool-x", "version": "1.0.0", "bin": {"tool-x": "bin.js"},
        # Must never run during provisioning (`npm ci --ignore-scripts`).
        "scripts": {"install": f"node -e \"require('fs').writeFileSync('INSTALL_RAN', '')\""},
    }, indent=2) + "\n",
    "vendor/tool-x/bin.js": TOOL_BIN,
    "test/a.test.js": "const test = require('node:test');\ntest('a', () => {});\n",
}


def _lock(rp: bh.Repo, node: Path) -> None:
    """`package-lock.json` for the leader's project, offline, without running any script."""
    env = {"PATH": f"{node.parent}:/usr/bin:/bin", "HOME": str(rp.tmp / "npm-home"),
           "npm_config_cache": str(rp.tmp / "npm-cache"), "npm_config_update_notifier": "false"}
    subprocess.run([str(node), str(_npm_cli(node)), "install", "--package-lock-only", "--ignore-scripts",
                    "--offline", "--no-audit", "--no-fund"], cwd=rp.leader, env=env, check=True,
                   capture_output=True, text=True, timeout=120)


def _setup(af_bin: Path, tmp_path: Path, gates: list[dict], *, lock: bool = True,
           files: dict[str, str] | None = None) -> tuple[bh.Repo, Path]:
    node = _node()
    rp = sh.setup(af_bin, tmp_path, files=files or FILES, install_args=("--toolchain", f"node={node}"))
    (rp.leader / "vendor/tool-x/bin.js").chmod(0o755)
    rp.git("update-index", "--chmod=+x", "vendor/tool-x/bin.js")
    if lock:
        _lock(rp, node)
    sh.commit_all(rp, "lock")
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
        vh.profile_yaml(
            gates,
            judge_inputs=["package.json", "vendor/**", "test/**", "package-lock.json"],
        ),
    )
    return rp, node


def _start(rp: bh.Repo) -> dict:
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    return body


def _result(rp: bh.Repo, body: dict) -> dict:
    return vh.results(rp, body)[-1]["payload"]


def test_package_lock_provisions_node_modules_with_npm_ci_and_npm_gates_run(af_bin, tmp_path: Path):
    """원장 #286 — 변경(1b-node-npm-ci: `package-lock.json`@sha → checkout에서 `npm ci --ignore-scripts`, pin된 node 배포본의 npm; bare `npm`은 그 npm, 그 밖 bare 이름은 `node_modules/.bin`) — 설계 §32.x `feat/1b-node-npm-ci`.

    `npm test` runs the project script (which reaches the dependency's bin
    through npm's PATH), a bare dependency bin resolves from
    `node_modules/.bin`, and the dependency's own install script never ran.
    """
    gates = [vh.gate("test", ["npm", "test"]), vh.gate("bin", ["tool-x"]),
             vh.gate("noscript", ["node", "-e", NO_INSTALL_SCRIPT])]
    rp, node = _setup(af_bin, tmp_path, gates)
    body = _start(rp)
    vh.work(rp, body, {"src/a.js": "module.exports = 1;\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert _result(rp, body)["result"] == "green", rec
    assert rec["provisioning"]["kind"] == "npm_lock" and rec["provisioning"]["result"] == "ok", rec["provisioning"]
    assert "TOOL-X-RAN" in vh.gate_of(rec, "test")["stdout"]
    assert "TOOL-X-RAN" in vh.gate_of(rec, "bin")["stdout"]
    assert vh.gate_of(rec, "noscript")["exit_code"] == 0
    observed = {r["payload"]["tool"]: r["payload"] for r in vh.of_type(rp, body, "toolchain.observed")}
    assert {"npm", "node"} <= set(observed)
    assert observed["npm"]["path"] == str(_npm_cli(node))
    # The leader never got a node_modules: provisioning ran in the verify checkout.
    assert not (rp.leader / "node_modules").exists()


def test_start_accepts_a_package_lock_for_a_required_npm_gate_and_refuses_without_it(af_bin, tmp_path: Path):
    """원장 #286 — 변경(lock·선언 없는 필수 프로젝트 도구 gate는 `start` 거부 — 첫 방어선; 1b-node-npm-ci로 `package-lock.json`도 lock) — 설계 §32.x `feat/1b-node-npm-ci`."""
    gates = [vh.gate("test", ["npm", "test"])]
    rp, _ = _setup(af_bin, tmp_path / "nolock", gates, lock=False)
    refused = sh.refused(sh.start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp))))
    assert refused["refused"] == "undeclared_project_tool"
    assert "package-lock.json" in refused["message"] and "uv.lock" in refused["message"]

    rp2, _ = _setup(af_bin, tmp_path / "lock", gates)
    sh.ok_start(rp2, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp2)))


def test_failed_npm_ci_is_unavailable_and_blocks_without_consuming(af_bin, tmp_path: Path):
    """원장 #382 — 유지(provisioning 실패는 `unavailable` → `blocked(gate_unavailable)`, attempt·round 비소비, fix-loop 없음) — 설계 §32.x `feat/1b-node-npm-ci`: lock과 package.json이 맞지 않아 `npm ci`가 실패한다."""
    gates = [vh.gate("test", ["npm", "test"])]
    rp, _ = _setup(af_bin, tmp_path, gates)
    # The committed package.json now declares a dependency the lock does not have.
    (rp.leader / "package.json").write_text(
        _package_json(deps={"tool-x": "file:vendor/tool-x", "tool-y": "file:vendor/tool-y"}), encoding="utf-8")
    sh.commit_all(rp, "out of sync")
    body = _start(rp)
    vh.work(rp, body, {"src/a.js": "module.exports = 1;\n"})
    result = vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert _result(rp, body)["result"] == "unavailable", rec
    assert rec["provisioning"]["kind"] == "npm_lock" and rec["provisioning"]["result"] == "failed"
    gate = vh.gate_of(rec, "test")
    assert (gate["outcome"], gate["reason"], gate["exit_code"]) == ("unavailable", "provisioning_failed", None)
    assert vh.decision(result) == {"decision": "blocked", "reason": "gate_unavailable"}
    assert vh.consuming(rp, body) == []


def test_npm_never_resolves_from_the_checkout_or_path(af_bin, tmp_path: Path):
    """원장 #320 — 유지(gate runtime은 설치 탐색 경계 밖(worker 사본·호출자 PATH) 불사용) — 설계 §32.x `feat/1b-node-npm-ci`: checkout이나 호출자 PATH의 `npm`은 실행되지 않고, pin된 node 배포본의 npm만 돈다."""
    gates = [vh.gate("test", ["npm", "test"])]
    rp, _ = _setup(af_bin, tmp_path, gates)
    fake_dir = tmp_path / "fake-bin"
    fake_dir.mkdir()
    fake = fake_dir / "npm"
    fake.write_text("#!/bin/sh\necho FAKE-NPM\n")
    fake.chmod(0o755)
    body = _start(rp)
    # A worker-committed `npm` at the checkout root (the gate's cwd).
    (vh.ws(body) / "npm").write_text("#!/bin/sh\necho FAKE-NPM\n", encoding="utf-8")
    (vh.ws(body) / "npm").chmod(0o755)
    vh.work(rp, body, {"npm": (vh.ws(body) / "npm").read_text(encoding="utf-8")})
    vh.cont(rp, body, path=f"{fake_dir}:/usr/bin:/bin")
    rec = vh.receipt(rp, body)
    assert _result(rp, body)["result"] == "green", rec
    assert "FAKE-NPM" not in json.dumps(rec)
