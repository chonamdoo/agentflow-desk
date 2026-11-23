"""Guards for verify checkout `core.symlinks=false` (G-L1/G-L2/G-L3) and clean npm parent dirs (G-N1)."""

from __future__ import annotations

import os
import shutil
import subprocess
from pathlib import Path

import review_helpers as rh
import start_helpers as sh
import verify_helpers as vh

REPO_ROOT = Path(__file__).resolve().parent.parent


def test_gl3_private_run_always_sets_core_symlinks_false():
    """원장 해당 없음 — #149 G-L3(변이 l2 대상): `verify::private_run`은 materialize·content_tree·tracked_tree 공용 경로에 `core.symlinks=false`를 전달한다."""
    src = (REPO_ROOT / "crates" / "af-cli" / "src" / "verify.rs").read_text(encoding="utf-8")
    idx = src.find("fn private_run(")
    assert idx != -1
    block = src[idx:idx + 1400]
    assert "core.symlinks=false" in block


def test_gl1_and_gl2_tracked_symlink_materializes_as_regular_file_without_checkout_changed(
    af_bin: Path, tmp_path: Path
):
    """원장 해당 없음 — #149 G-L1·G-L2: 추적 symlink는 verify checkout에 대상 문자열을 담은 일반 파일로 생성되며 `checkout_changed` 오탐 없이 green이다."""
    gate_script = vh.gate_script(
        "\n".join([
            "import os, pathlib",
            "p = pathlib.Path('../docs/link')",
            "assert not os.path.islink(p), 'expected regular file, got symlink'",
            "assert p.read_text(encoding='utf-8') == '../README.md'",
            "junit([('test_flag', 'passed')])",
        ])
    )
    paths = rh.write_fixture(tmp_path)
    rp = sh.setup(af_bin, tmp_path, files={"svc/gate.py": gate_script, "README.md": "ok\n"}, install_args=rh.install_args(paths))
    link = rp.leader / "docs/link"
    link.parent.mkdir(parents=True, exist_ok=True)
    os.symlink("../README.md", link)
    sh.commit_all(rp, "out-of-root link")
    sh.write(
        rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
        vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], judge_inputs=["svc/gate.py"]),
    )
    sh.team(rp, f"schema: 1\nstacks:\n  - {{id: svc, profile: {vh.PROFILE}, root: svc}}\n")
    body, _ = sh.ok_start(rp, "--spec", str(sh.spec_file(rp, rh.SPEC)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    vh.work(rp, body, {"svc/work.txt": "done\n"})
    res = vh.cont(rp, body, extra_env=rh.config(tmp_path, {}))
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    assert vh.decision(res) == {"decision": "done"}


def test_gn1_npm_verify_parents_have_no_package_json_node_modules_or_npmrc(af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — #149 G-N1(FIX §14.1): npm verify checkout의 상위 디렉터리에 `package.json`·`node_modules`·`.npmrc`가 없다."""
    node = shutil.which("node")
    assert node, "node is required for G-N1"
    node_path = Path(node).resolve()
    npm_cli = node_path.parent.parent / "lib" / "node_modules" / "npm" / "bin" / "npm-cli.js"
    check_js = "\n".join([
        "const fs = require('fs');",
        "const path = require('path');",
        "let cur = path.dirname(process.cwd());",
        "while (cur && cur !== path.dirname(cur)) {",
        "  for (const name of ['package.json', 'node_modules', '.npmrc']) {",
        "    if (fs.existsSync(path.join(cur, name))) { process.exit(2); }",
        "  }",
        "  cur = path.dirname(cur);",
        "}",
    ]) + "\n"
    rp = sh.setup(
        af_bin,
        tmp_path,
        files={
            "package.json": '{"name": "gn1", "version": "1.0.0", "scripts": {"test": "node check.js"}}\n',
            "check.js": check_js,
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
        vh.profile_yaml([vh.gate("test", ["npm", "test"])], judge_inputs=["package.json", "check.js", "package-lock.json"]),
    )
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    vh.work(rp, body, {"src.txt": "1\n"})
    vh.cont(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
