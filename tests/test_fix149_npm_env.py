"""Guards for verify `npm_env` config isolation (two distinct zero-byte config files)."""

from __future__ import annotations

import shutil
import subprocess
from pathlib import Path

import start_helpers as sh
import verify_helpers as vh


def test_npm_env_uses_two_distinct_zero_byte_config_files(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 `npm_env` 계약: `npm_config_userconfig`와 `npm_config_globalconfig`가 서로 다른 두 0바이트 파일이고 update-notifier가 꺼져 있다."""
    node = shutil.which("node")
    assert node, "node is required for npm_env guard"
    node_path = Path(node).resolve()
    npm_cli = node_path.parent.parent / "lib" / "node_modules" / "npm" / "bin" / "npm-cli.js"
    probe_js = "\n".join([
        "const fs = require('fs');",
        "const u = process.env.npm_config_userconfig;",
        "const g = process.env.npm_config_globalconfig;",
        "const un = process.env.npm_config_update_notifier;",
        "if (!u || !g || u === g || fs.realpathSync(u) === fs.realpathSync(g)) process.exit(1);",
        "if (fs.statSync(u).size !== 0 || fs.statSync(g).size !== 0) process.exit(2);",
        "if (un !== 'false') process.exit(3);",
    ]) + "\n"
    rp = sh.setup(
        af_bin,
        tmp_path,
        files={
            "package.json": '{"name": "npm-env", "version": "1.0.0", "scripts": {"test": "node probe.js"}}\n',
            "probe.js": probe_js,
        },
        install_args=("--toolchain", f"node={node_path}"),
    )
    subprocess.run(
        [str(node_path), str(npm_cli), "install", "--package-lock-only", "--ignore-scripts", "--offline"],
        cwd=rp.leader,
        env={"PATH": f"{node_path.parent}:/usr/bin:/bin", "HOME": str(tmp_path / "npm-home")},
        check=True,
        capture_output=True,
    )
    sh.commit_all(rp, "lock")
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
        vh.profile_yaml([vh.gate("test", ["npm", "test"])], judge_inputs=["package.json", "probe.js", "package-lock.json"]),
    )
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    vh.work(rp, body, {"a.txt": "1\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green", rec
    assert {"npm_config_userconfig", "npm_config_globalconfig", "npm_config_update_notifier"} <= set(rec["env_keys"])
