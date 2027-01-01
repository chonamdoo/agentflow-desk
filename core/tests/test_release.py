"""npm wrapper, platform packages and multi-target release dry run (design §32.x feat/1b-packaging).

Nothing here publishes. The npm guards pack local tarballs with
``tools/npm-pack-dry-run.py`` (``npm pack --ignore-scripts``) and install them
offline with lifecycle scripts disabled; the wrapper behaviour guards run
``npm/agent-flow-kit/bin/agent-flow-kit.js`` with Node against a hand-built
``node_modules`` tree whose "binary" is a shell script.
"""

from __future__ import annotations

import hashlib
import json
import re
import shutil
import signal
import subprocess
import tarfile
import time
from pathlib import Path

import pytest

from release_helpers import (
    ARM64_TARGET,
    DARWIN_TARGET,
    RELEASE_TARGETS,
    TARGET,
    build_release,
    fake_cross_binary,
    node_bin_dir,
    read_sums,
    sha256,
    tarball_name,
    workspace_version,
)

WRAPPER = "agent-flow-kit"
PLATFORM_KEYS = {TARGET: "linux-x64", ARM64_TARGET: "linux-arm64", DARWIN_TARGET: "darwin-arm64"}
LIFECYCLE = ("preinstall", "install", "postinstall", "prepare", "prepack", "postpack", "preprepare")


def _json(path: Path) -> dict:
    return json.loads(path.read_text("utf-8"))


def _env(home: Path, *prefix: Path) -> dict[str, str]:
    path = ":".join([*(str(p) for p in prefix), str(node_bin_dir()), "/usr/bin", "/bin"])
    return {"PATH": path, "HOME": str(home), "LC_ALL": "C"}


def _pack(repo: Path, out: Path, bins: dict[str, Path], *extra: str, tool_root: Path | None = None,
          home: Path | None = None) -> subprocess.CompletedProcess[str]:
    root = tool_root or repo
    args = ["python3", "-I", str(root / "tools" / "npm-pack-dry-run.py"), "--out", str(out), *extra]
    for target, path in bins.items():
        args += ["--bin", f"{target}={path}"]
    home = home or out.parent / "pack-home"
    home.mkdir(exist_ok=True)
    return subprocess.run(args, env=_env(home), capture_output=True, text=True, timeout=180, check=False)


def _cross_bins(tmp_path: Path, af_bin: Path, version: str) -> dict[str, Path]:
    bins = {TARGET: af_bin}
    for target in (ARM64_TARGET, DARWIN_TARGET):
        path = tmp_path / "bins" / target / "af"
        path.parent.mkdir(parents=True)
        path.write_bytes(fake_cross_binary(target, version))
        path.chmod(0o755)
        bins[target] = path
    return bins


def _members(tarball: Path) -> dict[str, tarfile.TarInfo]:
    with tarfile.open(tarball, "r:gz") as archive:
        return {m.name: m for m in archive.getmembers()}


def _read_member(tarball: Path, name: str) -> bytes:
    with tarfile.open(tarball, "r:gz") as archive:
        return archive.extractfile(f"package/{name}").read()


@pytest.fixture(scope="module")
def full_pack(repo: Path, af_bin: Path, tmp_path_factory) -> Path:
    """Every release target packed: the real x86_64 af and header-only cross stand-ins."""
    base = tmp_path_factory.mktemp("npm-full")
    version = workspace_version(repo)
    out = base / "npm"
    result = _pack(repo, out, _cross_bins(base, af_bin, version))
    assert result.returncode == 0, result.stderr
    return out


def test_npm_packages_have_no_lifecycle_scripts_and_exact_platform_pins(repo: Path, full_pack: Path):
    """원장 #359 — 유지(npm 패키지 구성원은 고정 집합 — evals/·maintainer/·references/ 0) + packaging r1 §3.2(G5·H2-8): lifecycle script 0·바이너리 동봉·정확 버전 pin(§32.x `feat/1b-packaging`)."""
    version = workspace_version(repo)
    sources = [repo / "npm" / WRAPPER / "package.json"]
    sources += sorted((repo / "npm" / "platforms").glob("*/package.json"))
    assert {p.parent.name for p in sources[1:]} == set(PLATFORM_KEYS.values())
    assert not list((repo / "npm").rglob("binding.gyp"))
    for path in sources:
        manifest = _json(path)
        assert "scripts" not in manifest and "gypfile" not in manifest, path
        for key in ("dependencies", "peerDependencies", "bundleDependencies", "bundledDependencies"):
            assert key not in manifest, (path, key)
    wrapper = _json(sources[0])
    assert wrapper["optionalDependencies"] == {f"{WRAPPER}-{key}": version for key in PLATFORM_KEYS.values()}
    for spec in wrapper["optionalDependencies"].values():
        assert re.fullmatch(r"\d+\.\d+\.\d+(-[0-9A-Za-z.]+)?", spec), spec

    expected = {f"{WRAPPER}-{version}.tgz"} | {f"{WRAPPER}-{k}-{version}.tgz" for k in PLATFORM_KEYS.values()}
    assert {p.name for p in full_pack.iterdir()} == expected | {"SHA256SUMS"}
    assert read_sums(full_pack / "SHA256SUMS") == {name: sha256(full_pack / name) for name in expected}

    wrapper_tgz = full_pack / f"{WRAPPER}-{version}.tgz"
    members = _members(wrapper_tgz)
    assert set(members) == {f"package/{n}" for n in
                            ("package.json", "LICENSE", "bin/agent-flow-kit.js", "manifest.json")}
    assert members["package/bin/agent-flow-kit.js"].mode & 0o111 == 0o111
    packed = json.loads(_read_member(wrapper_tgz, "package.json"))
    assert "scripts" not in packed and "gypfile" not in packed
    assert packed["optionalDependencies"] == wrapper["optionalDependencies"]
    assert _read_member(wrapper_tgz, "bin/agent-flow-kit.js") == (
        repo / "npm" / WRAPPER / "bin" / "agent-flow-kit.js").read_bytes()
    manifest = json.loads(_read_member(wrapper_tgz, "manifest.json"))

    for target, key in PLATFORM_KEYS.items():
        tgz = full_pack / f"{WRAPPER}-{key}-{version}.tgz"
        members = _members(tgz)
        assert set(members) == {"package/package.json", "package/LICENSE", "package/bin/af"}
        assert members["package/bin/af"].isfile() and members["package/bin/af"].mode & 0o777 == 0o755
        platform = json.loads(_read_member(tgz, "package.json"))
        assert "scripts" not in platform and "bin" not in platform and "gypfile" not in platform
        assert platform["os"] == [key.split("-")[0]] and platform["cpu"] == [key.split("-")[1]]
        entry = manifest["platforms"][key]
        assert entry == {"package": f"{WRAPPER}-{key}", "target": target, "path": "bin/af",
                         "sha256": hashlib.sha256(_read_member(tgz, "bin/af")).hexdigest()}
    assert _read_member(full_pack / f"{WRAPPER}-linux-x64-{version}.tgz", "LICENSE") == (
        repo / "LICENSE").read_bytes()


def _tool_tree(repo: Path, tmp_path: Path) -> Path:
    root = tmp_path / "src"
    (root / "tools").mkdir(parents=True)
    shutil.copy2(repo / "tools" / "npm-pack-dry-run.py", root / "tools")
    shutil.copytree(repo / "npm", root / "npm")
    shutil.copy2(repo / "Cargo.toml", root)
    shutil.copy2(repo / "LICENSE", root)
    return root


def _edit(path: Path, change) -> None:
    value = _json(path)
    change(value)
    path.write_text(json.dumps(value, indent=2) + "\n", encoding="utf-8")


@pytest.mark.parametrize(
    "case",
    ("platform_version", "wrapper_version", "range_pin", "missing_pin", "postinstall", "prepare", "gypfile"),
)
def test_npm_wrapper_and_platform_packages_match_cargo_version(repo: Path, af_bin: Path, full_pack: Path,
                                                               tmp_path: Path, case: str):
    """원장 #345·#363 — 유지(되살아남: `Cargo.toml` = wrapper·플랫폼 3 `package.json` = 정확 pin = pack된 manifest; 어긋나면 packer가 거부, 출력 0)."""
    version = workspace_version(repo)
    for path in [repo / "npm" / WRAPPER / "package.json", *(repo / "npm" / "platforms").glob("*/package.json")]:
        assert _json(path)["version"] == version, path
    manifest = json.loads(_read_member(full_pack / f"{WRAPPER}-{version}.tgz", "manifest.json"))
    assert manifest["schema"] == 1 and manifest["version"] == version
    for key in PLATFORM_KEYS.values():
        assert json.loads(_read_member(full_pack / f"{WRAPPER}-{key}-{version}.tgz", "package.json"))[
            "version"] == version

    root = _tool_tree(repo, tmp_path)
    wrapper = root / "npm" / WRAPPER / "package.json"
    arm = root / "npm" / "platforms" / "linux-arm64" / "package.json"
    if case == "platform_version":
        _edit(arm, lambda v: v.__setitem__("version", "2.0.0-alpha.99"))
    elif case == "wrapper_version":
        _edit(wrapper, lambda v: v.__setitem__("version", "2.0.0-alpha.99"))
    elif case == "range_pin":
        _edit(wrapper, lambda v: v["optionalDependencies"].__setitem__(f"{WRAPPER}-linux-x64", f"^{version}"))
    elif case == "missing_pin":
        _edit(wrapper, lambda v: v["optionalDependencies"].pop(f"{WRAPPER}-darwin-arm64"))
    elif case == "postinstall":
        _edit(arm, lambda v: v.__setitem__("scripts", {"postinstall": "node x.js"}))
    elif case == "prepare":
        _edit(wrapper, lambda v: v.__setitem__("scripts", {"prepare": "true"}))
    else:
        _edit(arm, lambda v: v.__setitem__("gypfile", True))
    out = tmp_path / "out"
    result = _pack(repo, out, {TARGET: af_bin}, "--allow-partial", tool_root=root)
    assert result.returncode == 1, result.stdout
    assert "npm-pack-dry-run:" in result.stderr
    assert not out.exists()


def test_only_one_runtime_claims_the_agent_flow_name(repo: Path, full_pack: Path):
    """원장 해당 없음 — packaging r1 K3(v1 `test_cli.py:4810` 유지): npm bin은 `agent-flow-kit` 하나 — `agent-flow`·`af`는 어느 패키지도 두지 않는다."""
    version = workspace_version(repo)
    assert _json(repo / "npm" / WRAPPER / "package.json")["bin"] == {WRAPPER: "bin/agent-flow-kit.js"}
    packed = json.loads(_read_member(full_pack / f"{WRAPPER}-{version}.tgz", "package.json"))
    assert packed["name"] == WRAPPER and packed["bin"] == {WRAPPER: "bin/agent-flow-kit.js"}
    for key in PLATFORM_KEYS.values():
        assert "bin" not in _json(repo / "npm" / "platforms" / key / "package.json")
        assert "bin" not in json.loads(_read_member(full_pack / f"{WRAPPER}-{key}-{version}.tgz", "package.json"))


# --- wrapper behaviour (hand-built node_modules, shell-script "binary") ---

def _tree(repo: Path, tmp_path: Path, script: str, *, key: str = "linux-x64", digest: str | None = None,
          platform_version: str | None = None, nested: bool = False) -> Path:
    """node_modules/{agent-flow-kit, agent-flow-kit-<key>}; returns the wrapper entry point."""
    version = workspace_version(repo)
    modules = tmp_path / "prefix" / "node_modules"
    wrapper = modules / WRAPPER
    (wrapper / "bin").mkdir(parents=True)
    shutil.copy2(repo / "npm" / WRAPPER / "package.json", wrapper / "package.json")
    entry = wrapper / "bin" / "agent-flow-kit.js"
    shutil.copy2(repo / "npm" / WRAPPER / "bin" / "agent-flow-kit.js", entry)
    name = f"{WRAPPER}-{key}"
    platform = (wrapper / "node_modules" / name) if nested else (modules / name)
    (platform / "bin").mkdir(parents=True)
    (platform / "package.json").write_text(json.dumps({"name": name, "version": platform_version or version}))
    binary = platform / "bin" / "af"
    binary.write_text(script)
    binary.chmod(0o755)
    manifest = {"schema": 1, "version": version, "platforms": {key: {
        "package": name, "target": "x", "path": "bin/af",
        "sha256": digest or hashlib.sha256(script.encode()).hexdigest()}}}
    (wrapper / "manifest.json").write_text(json.dumps(manifest))
    return entry


def _decoys(tmp_path: Path) -> tuple[Path, Path]:
    """PATH entries named like the kit that record being run."""
    bin_dir = tmp_path / "decoys"
    bin_dir.mkdir()
    marker = tmp_path / "decoy-ran"
    for name in ("agent-flow-kit", "af", "agent-flow"):
        (bin_dir / name).write_text(f"#!/bin/sh\necho {name} >> '{marker}'\n")
        (bin_dir / name).chmod(0o755)
    return bin_dir, marker


def _node(entry: Path, tmp_path: Path, *args: str, stdin: str = "", preload: Path | None = None,
          extra_env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    decoys = tmp_path / "decoys"
    if not decoys.exists():
        _decoys(tmp_path)
    home = tmp_path / "home"
    home.mkdir(exist_ok=True)
    env = _env(home, decoys) | (extra_env or {})
    node = ["node"] + (["--require", str(preload)] if preload else [])
    return subprocess.run([*node, str(entry), *args], input=stdin, env=env, cwd=tmp_path,
                          capture_output=True, text=True, timeout=60, check=False)


RAN = "#!/bin/sh\necho ran > \"$HOME/../binary-ran\"\necho ok\n"


def test_npm_wrapper_refuses_a_digest_mismatch_without_running_the_binary(repo: Path, tmp_path: Path):
    """원장 해당 없음 — §32.x `feat/1b-packaging` 판정 5: `bin/af` 바이트의 sha256이 manifest와 다르면 rc 2·실행 0·PATH fallback 0."""
    entry = _tree(repo, tmp_path, RAN)
    ok = _node(entry, tmp_path)
    assert ok.returncode == 0 and ok.stdout == "ok\n", ok.stderr
    (tmp_path / "binary-ran").unlink()

    binary = tmp_path / "prefix" / "node_modules" / f"{WRAPPER}-linux-x64" / "bin" / "af"
    binary.write_text(RAN + "echo tampered\n")
    result = _node(entry, tmp_path, "--version")
    assert result.returncode == 2 and result.stdout == ""
    expected = hashlib.sha256(RAN.encode()).hexdigest()
    actual = hashlib.sha256((RAN + "echo tampered\n").encode()).hexdigest()
    assert f"sha256 mismatch for {binary}: expected {expected}, got {actual}; refusing to run it" in result.stderr
    assert "install.sh" in result.stderr
    assert not (tmp_path / "binary-ran").exists()
    assert not (tmp_path / "decoy-ran").exists()


@pytest.mark.parametrize("case", ("omitted", "version", "symlink", "not_file", "manifest", "schema", "nested_ok"))
def test_npm_wrapper_fails_closed_without_platform_binary(repo: Path, tmp_path: Path, case: str):
    """원장 해당 없음 — packaging r1 §3.2(G5): 플랫폼 패키지 부재(`--omit=optional`)·버전 불일치·symlink·manifest 손상은 PATH fallback 없이 rc 2(메시지에 install.sh 안내); 중첩 배치는 정상."""
    entry = _tree(repo, tmp_path, RAN, nested=case == "nested_ok",
                  platform_version="2.0.0-alpha.99" if case == "version" else None)
    platform = tmp_path / "prefix" / "node_modules" / f"{WRAPPER}-linux-x64"
    wrapper = tmp_path / "prefix" / "node_modules" / WRAPPER
    version = workspace_version(repo)
    if case == "omitted":
        shutil.rmtree(platform)
    elif case == "symlink":
        real = tmp_path / "elsewhere-af"
        (platform / "bin" / "af").rename(real)
        (platform / "bin" / "af").symlink_to(real)
    elif case == "not_file":
        (platform / "bin" / "af").unlink()
        (platform / "bin" / "af").mkdir()
    elif case == "manifest":
        (wrapper / "manifest.json").unlink()
    elif case == "schema":
        (wrapper / "manifest.json").write_text(json.dumps({"schema": 2, "version": version, "platforms": {}}))
    result = _node(entry, tmp_path, "status")
    if case == "nested_ok":
        assert result.returncode == 0 and result.stdout == "ok\n", result.stderr
        return
    assert result.returncode == 2 and result.stdout == ""
    assert result.stderr.startswith("agent-flow-kit: ") and result.stderr.count("\n") == 1
    message = {
        "omitted": f"platform package {WRAPPER}-linux-x64@{version} is not installed",
        "version": f"platform package mismatch: found {WRAPPER}-linux-x64@2.0.0-alpha.99",
        "symlink": "is not a regular file",
        "not_file": "is not a regular file",
        "manifest": "package manifest is unreadable",
        "schema": "is not a schema 1 agent-flow-kit manifest",
    }[case]
    assert message in result.stderr
    if case == "omitted":
        assert "--omit=optional" in result.stderr and "install.sh" in result.stderr
    assert not (tmp_path / "binary-ran").exists()
    assert not (tmp_path / "decoy-ran").exists()


@pytest.mark.parametrize(("platform", "arch"), (("win32", "x64"), ("linux", "ia32"), ("darwin", "x64")))
def test_npm_wrapper_refuses_an_unsupported_platform(repo: Path, tmp_path: Path, platform: str, arch: str):
    """원장 해당 없음 — packaging r1 §3.2·H§5: manifest에 없는 `<platform>/<arch>`(Windows 포함)는 "unsupported platform" rc 2, PATH의 다른 `agent-flow-kit`·`af` 미실행."""
    entry = _tree(repo, tmp_path, RAN)
    preload = tmp_path / "fake-platform.js"
    preload.write_text(
        "Object.defineProperty(process, 'platform', {value: process.env.FAKE_PLATFORM});\n"
        "Object.defineProperty(process, 'arch', {value: process.env.FAKE_ARCH});\n"
    )
    result = _node(entry, tmp_path, "--version", preload=preload,
                   extra_env={"FAKE_PLATFORM": platform, "FAKE_ARCH": arch})
    assert result.returncode == 2 and result.stdout == ""
    version = workspace_version(repo)
    assert (f"unsupported platform: {platform}/{arch} (agent-flow-kit {version} ships linux-x64); "
            "no other agent-flow-kit or af on PATH is used instead") in result.stderr
    assert not (tmp_path / "binary-ran").exists()
    assert not (tmp_path / "decoy-ran").exists()


def test_npm_wrapper_forwards_argv_stdin_exit_code_and_signals(repo: Path, tmp_path: Path):
    """원장 #137 — 유지(첫 홉: npm wrapper → 플랫폼 바이너리로 argv·stdin 그대로, exit code·신호 그대로; wrapper가 받은 SIGTERM은 바이너리에 전달)."""
    script = (
        "#!/bin/sh\n"
        'printf "%s\\n" "$#"\n'
        'for a in "$@"; do printf "[%s]\\n" "$a"; done\n'
        "cat\n"
        "exit 7\n"
    )
    entry = _tree(repo, tmp_path, script)
    result = _node(entry, tmp_path, "frobnicate", "--x", "a b", "--", "-y", "", stdin="line one\nline two\n")
    assert result.returncode == 7, result.stderr
    assert result.stdout == "6\n[frobnicate]\n[--x]\n[a b]\n[--]\n[-y]\n[]\nline one\nline two\n"
    assert result.stderr == ""

    shutil.rmtree(tmp_path / "prefix")
    entry = _tree(repo, tmp_path, "#!/bin/sh\nkill -TERM $$\nsleep 5\n")
    killed = _node(entry, tmp_path)
    assert killed.returncode == -signal.SIGTERM

    shutil.rmtree(tmp_path / "prefix")
    entry = _tree(repo, tmp_path, "#!/bin/sh\ntrap 'echo got-term; exit 9' TERM\necho ready\n"
                                  "while :; do sleep 0.05; done\n")
    home = tmp_path / "home"
    proc = subprocess.Popen(["node", str(entry)], env=_env(home), cwd=tmp_path, stdout=subprocess.PIPE,
                            stderr=subprocess.PIPE, text=True)
    try:
        assert proc.stdout.readline() == "ready\n"
        time.sleep(0.2)
        proc.send_signal(signal.SIGTERM)
        out, err = proc.communicate(timeout=30)
    finally:
        if proc.poll() is None:
            proc.kill()
    assert proc.returncode == 9, err
    assert out == "got-term\n"


def test_npm_wrapper_uses_only_node_builtins(repo: Path):
    """원장 #62 — 유지(Node routing 복원 금지: wrapper는 바이너리를 찾아 digest 대조 뒤 spawn만) + packaging r1 §9: 전이 의존 0·셸 없음·PATH 탐색 없음."""
    source = (repo / "npm" / WRAPPER / "bin" / "agent-flow-kit.js").read_text("utf-8")
    assert source.startswith("#!/usr/bin/env node\n")
    required = re.findall(r"require\(\s*(['\"])(.*?)\1\s*\)", source)
    assert {name for _, name in required} == {"node:crypto", "node:fs", "node:os", "node:path",
                                              "node:child_process"}
    assert len(re.findall(r"\brequire\b", source)) == len(required)
    assert "import(" not in source and not re.search(r"^\s*import\s", source, re.M)
    code = "\n".join(line for line in source.splitlines() if not line.lstrip().startswith("//"))
    for forbidden in ("execSync", "execFile", "exec(", "spawnSync", "shell:", "process.env",
                      "require.resolve", "NODE_PATH", "fetch("):
        assert forbidden not in code, forbidden


def test_npm_pack_requires_every_target_and_checks_each_binary_header(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — §32.x `feat/1b-packaging`: 기본은 세 타깃 전부(부분은 `--allow-partial`만, wrapper 의존 표가 그만큼 좁아짐), target과 다른 헤더의 바이너리는 거부, 출력 0."""
    version = workspace_version(repo)
    missing = _pack(repo, tmp_path / "a", {TARGET: af_bin})
    assert missing.returncode == 1 and "missing" in missing.stderr and not (tmp_path / "a").exists()
    wrong = _pack(repo, tmp_path / "b", {ARM64_TARGET: af_bin}, "--allow-partial")
    assert wrong.returncode == 1 and f"is not a {ARM64_TARGET} executable" in wrong.stderr
    assert not (tmp_path / "b").exists()
    darwin_as_linux = _cross_bins(tmp_path, af_bin, version)[DARWIN_TARGET]
    wrong = _pack(repo, tmp_path / "c", {ARM64_TARGET: darwin_as_linux}, "--allow-partial")
    assert wrong.returncode == 1 and not (tmp_path / "c").exists()
    partial = _pack(repo, tmp_path / "d", {TARGET: af_bin}, "--allow-partial")
    assert partial.returncode == 0, partial.stderr
    packed = json.loads(_read_member(tmp_path / "d" / f"{WRAPPER}-{version}.tgz", "package.json"))
    assert packed["optionalDependencies"] == {f"{WRAPPER}-linux-x64": version}
    manifest = json.loads(_read_member(tmp_path / "d" / f"{WRAPPER}-{version}.tgz", "manifest.json"))
    assert set(manifest["platforms"]) == {"linux-x64"}
    assert manifest["platforms"]["linux-x64"]["sha256"] == sha256(af_bin)


def test_install_smoke_npm_installs_offline_and_records_an_npm_origin(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — §20 1b 종료 조건 `install-smoke-npm`(§32.x): 로컬 tarball을 offline·`--ignore-scripts`로 설치 → launcher `--version` → `install` → kit.json `kit_origin.kind = npm`·digest = manifest → `status` rc 0."""
    npm_dir = tmp_path / "npm"
    packed = _pack(repo, npm_dir, {TARGET: af_bin}, "--allow-partial")
    assert packed.returncode == 0, packed.stderr
    home = tmp_path / "home"
    home.mkdir()
    work = tmp_path / "work"
    result = subprocess.run(["sh", str(repo / "tools" / "install-smoke-npm.sh"), str(npm_dir), str(work)],
                            env=_env(home), capture_output=True, text=True, timeout=300, check=False)
    assert result.returncode == 0, result.stdout + result.stderr
    version = workspace_version(repo)
    assert f"install-smoke-npm: ok (linux-x64, af {version}, kit_origin npm)" in result.stdout
    bin_dir = work / "prefix" / "node_modules" / ".bin"
    assert sorted(p.name for p in bin_dir.iterdir()) == [WRAPPER]
    kit = _json(work / "repo" / ".git" / "agent-flow" / "kit" / "kit.json")
    installed = work / "prefix" / "node_modules" / f"{WRAPPER}-linux-x64" / "bin" / "af"
    assert kit["kit_origin"]["kind"] == "npm"
    assert kit["kit_origin"]["path"] == str(installed.resolve())
    assert installed.read_bytes() == af_bin.read_bytes()


def test_release_dry_run_packs_every_target_into_one_sums_file(repo: Path, af_bin: Path, tmp_path: Path):
    """원장 해당 없음 — packaging r1 §3.4(1b: +linux-arm64·darwin-arm64): 타깃마다 tarball(af + LICENSE), `SHA256SUMS` 하나; 교차 바이너리는 헤더·버전 문자열로 판정, `--all-targets`는 전부 필수, 실패면 출력 0."""
    version = workspace_version(repo)
    bins = _cross_bins(tmp_path, af_bin, version)
    args = ("--all-targets", "--bin", f"{ARM64_TARGET}={bins[ARM64_TARGET]}",
            "--bin", f"{DARWIN_TARGET}={bins[DARWIN_TARGET]}")
    out = tmp_path / "dist"
    result = build_release(repo, af_bin, out, extra=args)
    assert result.returncode == 0, result.stderr
    names = {tarball_name(version, t) for t in RELEASE_TARGETS}
    assert {p.name for p in out.iterdir()} == names | {"SHA256SUMS", "install.sh"}
    assert read_sums(out / "SHA256SUMS") == {n: sha256(out / n) for n in names | {"install.sh"}}
    for target in RELEASE_TARGETS:
        with tarfile.open(out / tarball_name(version, target), "r:gz") as archive:
            assert sorted(m.name for m in archive.getmembers()) == ["LICENSE", "af"]
            assert archive.extractfile("af").read() == bins[target].read_bytes()

    no_arm = build_release(repo, af_bin, tmp_path / "x", extra=("--all-targets",))
    assert no_arm.returncode == 1 and f"no binary for {ARM64_TARGET}" in no_arm.stderr
    mislabeled = build_release(repo, af_bin, tmp_path / "y", extra=("--bin", f"{ARM64_TARGET}={af_bin}"))
    assert mislabeled.returncode == 1 and f"is not a {ARM64_TARGET} executable" in mislabeled.stderr
    unversioned = tmp_path / "unversioned"
    unversioned.write_bytes(fake_cross_binary(ARM64_TARGET, "0.0.0"))
    unversioned.chmod(0o755)
    stale = build_release(repo, af_bin, tmp_path / "z", extra=("--bin", f"{ARM64_TARGET}={unversioned}"))
    assert stale.returncode == 1 and f"does not carry version {version}" in stale.stderr
    twice = build_release(repo, af_bin, tmp_path / "w", extra=("--bin", f"{TARGET}={af_bin}"))
    assert twice.returncode == 1 and "given twice" in twice.stderr
    assert not any((tmp_path / d).exists() for d in ("x", "y", "z", "w"))


@pytest.mark.parametrize("keyed", (False, True), ids=("bare-path", "target-keyed"))
def test_release_dry_run_refuses_a_bin_path_with_a_newline(repo: Path, af_bin: Path, tmp_path: Path, keyed: bool):
    """원장 해당 없음 — 설계 §32.x feat/1b-packaging(`tools/release-dry-run.sh` 줄바꿈 거부): `--bin` 값에 줄바꿈이 있으면(실제로 존재하는 실행 파일이어도) 거부하고 종료 코드 1, 출력 디렉터리는 만들지 않는다. 줄바꿈이 "<target> <path>" 목록 줄을 위조하는 길을 막는다."""
    tricky = tmp_path / f"af\n{TARGET} forged"
    shutil.copy(af_bin, tricky)
    tricky.chmod(0o755)
    assert tricky.is_file() and "\n" in tricky.name
    value = f"{TARGET}={tricky}" if keyed else str(tricky)
    out = tmp_path / "dist"
    result = subprocess.run(
        ["sh", str(repo / "tools" / "release-dry-run.sh"), "--bin", value, "--out", str(out)],
        cwd=repo,
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C", "SOURCE_DATE_EPOCH": "0"},
        capture_output=True,
        text=True,
        timeout=120,
        check=False,
    )
    assert result.returncode == 1, result.stdout + result.stderr
    assert "release-dry-run: --bin path must not contain a newline" in result.stderr
    assert not out.exists()
