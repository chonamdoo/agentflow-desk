"""JVM/Android verify (design §21 L8, §32.x `feat/1a-jvm-android-verify`).

A stack whose profile declares ``provision.gradle{ro_dep_cache?}`` is a JVM
stack: verify gives its gates the pinned ``java`` (JAVA_HOME) and
``android-sdk`` directories (and the ``/etc/java-*`` entries the JDK's
``conf``/``lib`` symlinks point at) in the read set, the declared read-only
Gradle dependency cache, a writable run-scoped ``GRADLE_USER_HOME`` and the
env ``JAVA_HOME``·``ANDROID_HOME``·``GRADLE_USER_HOME``·``GRADLE_RO_DEP_CACHE``·
``JAVA_TOOL_OPTIONS=-Djava.io.tmpdir=<scratch>``. Before the gates it runs
the pinned ``java -version`` under the same profile: a toolchain that dies
reading outside the verify set is ``unavailable(toolchain_unreadable)``,
never ``fail``.

The run Gradle home is provisioned only from the declaration (§32.x
``feat/1a-gradle-home-provision``): ``wrapper_dists`` complete installs are
mirrored read-only (a real ``<dist>/<hash>/`` with the ``.ok`` marker and a
symlink to the unpacked distribution), and ``init_scripts`` are pinned at
``start`` (bundle copies + stack pin digests) and copied byte-exact into
``init.d/`` before every verify.

The black-box guards use fake toolchains (a shell-script ``java``); the last
guard runs a real JDK + Gradle gate only when this host carries them.
"""

from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest

import decl_helpers as dh
import install_helpers as ih
import start_helpers as sh
import verify_helpers as vh

FAKE_JAVA = r'''#!/bin/sh
# A stand-in JVM: like OpenJDK it loads conf/security/java.security before
# anything else and dies when it cannot read it.
home=$(cd "$(dirname "$0")/.." && pwd)
if ! cat "$home/conf/security/java.security" > /dev/null 2>&1; then
  echo 'Error: java.lang.InternalError: Error loading java.security file' >&2
  exit 1
fi
case "$1" in
  --version) echo 'openjdk 21.0.99-fixture 2026-10-29'; exit 0 ;;
  -version) echo 'openjdk version "21.0.99-fixture"' >&2; exit 0 ;;
esac
# "Run the test class": the first argument names a file holding pass|fail.
[ "$(cat "$1")" = pass ]
'''

# The gate: reports what it sees, then runs the "test" through $JAVA_HOME/bin/java.
JVM_GATE = vh.gate_script(r'''
import json, os, pathlib, subprocess

def readable(path):
    try:
        pathlib.Path(path).read_text()
        return True
    except OSError:
        return False

def writable(directory):
    try:
        probe = pathlib.Path(directory) / 'af-probe'
        probe.write_text('x')
        probe.unlink()
        return True
    except OSError:
        return False

keys = ['JAVA_HOME', 'ANDROID_HOME', 'GRADLE_USER_HOME', 'GRADLE_RO_DEP_CACHE', 'JAVA_TOOL_OPTIONS',
        'AF_VERIFY_GRADLE_BUILD_DIR']
seen = {k: os.environ.get(k) for k in keys}
checks = {}
outside = open('outside.txt').read().strip()
checks['outside_readable'] = readable(outside)
if seen['GRADLE_RO_DEP_CACHE']:
    checks['ro_cache_readable'] = readable(seen['GRADLE_RO_DEP_CACHE'] + '/modules-2/marker.txt')
    checks['ro_cache_writable'] = writable(seen['GRADLE_RO_DEP_CACHE'])
if seen['GRADLE_USER_HOME']:
    checks['gradle_home_writable'] = writable(seen['GRADLE_USER_HOME'])
    props = pathlib.Path(seen['GRADLE_USER_HOME']) / 'gradle.properties'
    checks['gradle_properties'] = props.read_text() if props.is_file() else None
if seen['ANDROID_HOME']:
    checks['sdk_readable'] = readable(seen['ANDROID_HOME'] + '/platforms/marker.txt')
if seen['JAVA_TOOL_OPTIONS']:
    checks['tmpdir_writable'] = writable(seen['JAVA_TOOL_OPTIONS'].split('=', 1)[1])
# Hex: the receipt replaces host-local paths in gate output with `<local>` (§9 output paths).
shown = {k: (v.encode().hex() if v is not None else None) for k, v in seen.items()}
print('JVM=' + json.dumps({'env': shown, 'checks': checks}, sort_keys=True))
if seen['JAVA_HOME']:
    rc = subprocess.run([seen['JAVA_HOME'] + '/bin/java', 'mode.txt']).returncode
else:
    rc = 3
junit([('test_jvm', 'passed' if rc == 0 else 'failed')])
raise SystemExit(rc)
''')


@pytest.fixture
def home(tmp_path: Path) -> Path:
    path = tmp_path / "home"
    path.mkdir()
    return path


@pytest.fixture
def leader(tmp_path: Path) -> Path:
    return ih.make_repo(tmp_path / "leader")


def fake_jdk(root: Path, *, security_target: Path | None = None) -> Path:
    """A JAVA_HOME with ``bin/java``; ``conf/security/java.security`` is a file, or a symlink to ``security_target``."""
    (root / "bin").mkdir(parents=True)
    java = root / "bin" / "java"
    java.write_text(FAKE_JAVA)
    java.chmod(0o755)
    security = root / "conf" / "security"
    security.mkdir(parents=True)
    if security_target is None:
        (security / "java.security").write_text("security.provider.1=fixture\n")
    else:
        security_target.parent.mkdir(parents=True, exist_ok=True)
        security_target.write_text("security.provider.1=fixture\n")
        (security / "java.security").symlink_to(security_target)
    return root


def fake_sdk(root: Path) -> Path:
    (root / "platforms").mkdir(parents=True)
    (root / "platforms" / "marker.txt").write_text("sdk\n")
    return root


def _jvm(rec: dict) -> dict:
    out = vh.gate_of(rec, "test")["stdout"]
    seen = json.loads(out.split("JVM=", 1)[1].splitlines()[0])
    seen["env"] = {k: (bytes.fromhex(v).decode() if v is not None else None) for k, v in seen["env"].items()}
    return seen


def _final(rp, body) -> dict:
    done = vh.results(rp, body)
    assert done, [r["type"] for r in vh.records(rp, body)]
    return done[-1]["payload"]


def test_a_toolchain_reading_outside_the_verify_set_is_unavailable_not_fail(af_bin, tmp_path: Path):
    """원장 #382 — 유지(시작할 수 없는 필수 gate는 `fail`이 아니라 `unavailable` → `blocked`, fix-loop·attempt 소비 없음) / 설계 §21 L8 (iii), §32.x `feat/1a-jvm-android-verify`: pin된 JDK가 열거 밖(`/etc/java-*`가 아닌 곳)으로 가는 symlink 설정 파일을 읽지 못해 기동 전에 죽으면, 같은 profile·env의 사전 probe(`java -version`)가 실패하고 그 스택의 gate는 실행되지 않은 채 `unavailable(toolchain_unreadable)` → `blocked(gate_unavailable)`; 환경 조치 뒤 같은 run의 `continue`가 다시 verify해 전진한다(resume-closed)."""
    outside_conf = tmp_path / "host-etc" / "java-fixture" / "security" / "java.security"
    jdk = fake_jdk(tmp_path / "jdk", security_target=outside_conf)
    files = {"gate.py": JVM_GATE, "mode.txt": "pass\n", "outside.txt": str(outside_conf) + "\n"}
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])], files=files,
                        gradle={}, install_args=("--toolchain", f"java={jdk}"), judge_inputs=["gate.py"])
    assert ih.kit_json(rp.leader)["toolchain"]["java"]["read_dirs"] == [str(jdk.resolve())]
    vh.work(rp, body, {"a.txt": "a\n"})
    first = vh.cont(rp, body)
    assert first.returncode == 2, first.stdout + first.stderr
    assert vh.decision(first) == {"decision": "blocked", "reason": "gate_unavailable"}
    assert (_final(rp, body)["result"], _final(rp, body)["reason"]) == ("unavailable", "gate_unavailable")
    rec = vh.receipt(rp, body)
    gate = vh.gate_of(rec, "test")
    assert (gate["outcome"], gate["reason"]) == ("unavailable", "toolchain_unreadable"), rec
    # The gate never ran: no exit code, no output.
    assert gate["exit_code"] is None and gate["stdout"] == ""
    probe = rec["toolchain_probe"]
    assert probe["tool"] == "java" and probe["result"] == "failed" and probe["exit_code"] == 1
    assert probe["argv"] == ["$JAVA_HOME/bin/java", "-version"]
    assert "Error loading java.security file" in probe["stderr"]
    assert vh.consuming(rp, body) == []

    # Environment action (no file under the runtime root touched): the JDK's
    # configuration becomes readable inside the verify set; the same run resumes.
    link = jdk / "conf" / "security" / "java.security"
    link.unlink()
    link.write_text("security.provider.1=fixture\n")
    again = vh.cont(rp, body)
    assert _final(rp, body)["result"] == "green", vh.receipt(rp, body)
    assert vh.receipt(rp, body)["toolchain_probe"]["result"] == "ok"
    assert vh.decision(again) == {"decision": "blocked", "reason": "review_unavailable"}
    assert vh.consuming(rp, body) == []


def test_a_gradle_stack_gets_the_pinned_jvm_env_and_read_set_and_a_failing_test_still_fails(af_bin, tmp_path: Path):
    """원장 #320 — 유지(gate runtime은 install pin·선언 경로만 — HOME·worker 사본 탐색 없음) / 설계 §21 L8 실측 (a)–(d), §32.x `feat/1a-jvm-android-verify`: `provision.gradle{ro_dep_cache: ~/…}` 스택의 gate는 `JAVA_HOME`·`ANDROID_HOME`(pin)·`GRADLE_USER_HOME`(run 캐시 아래, 쓰기 가능)·`GRADLE_RO_DEP_CACHE`(읽기 전용)·`JAVA_TOOL_OPTIONS=-Djava.io.tmpdir=<scratch>`를 받고, 읽기 집합 밖 경로는 여전히 못 읽으며, probe가 통과한 뒤 테스트 실패는 그대로 `fail`(숨기지 않음)."""
    jdk = fake_jdk(tmp_path / "jdk")
    sdk = fake_sdk(tmp_path / "android-sdk")
    outside = tmp_path / "outside" / "secret.txt"
    outside.parent.mkdir()
    outside.write_text("no\n")
    files = {"gate.py": JVM_GATE, "mode.txt": "pass\n", "outside.txt": str(outside) + "\n"}
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])], files=files,
                        gradle={"ro_dep_cache": "~/.gradle/caches"},
                        install_args=("--toolchain", f"java={jdk}", "--toolchain", f"android-sdk={sdk}"),
                        judge_inputs=["gate.py"])
    ro = rp.home / ".gradle" / "caches"
    (ro / "modules-2").mkdir(parents=True)
    (ro / "modules-2" / "marker.txt").write_text("cached\n")
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    assert _final(rp, body)["result"] == "green", vh.receipt(rp, body)
    rec = vh.receipt(rp, body)
    seen = _jvm(rec)
    # Per-stack gate caches (§32.x feat/1b-stack-verify): `<run cache>/stack/<id>/gradle-home`.
    gradle_home = rp.common / "agent-flow" / "cache" / body["run"] / "stack" / "default" / "gradle-home"
    env = seen["env"]
    tmpdir = env.pop("JAVA_TOOL_OPTIONS")
    build = env.pop("AF_VERIFY_GRADLE_BUILD_DIR")
    assert env == {
        "JAVA_HOME": str(jdk.resolve()), "ANDROID_HOME": str(sdk.resolve()),
        "GRADLE_USER_HOME": str(gradle_home.resolve()), "GRADLE_RO_DEP_CACHE": str(ro.resolve()),
    }
    # Both point into the per-verify scratch (removed after the verify).
    # The stack's own scratch (§32.x feat/1b-stack-verify): `scratch/stacks/<id>/`.
    assert tmpdir.startswith("-Djava.io.tmpdir=") and tmpdir.endswith("/scratch/stacks/default/tmp"), tmpdir
    assert build.endswith("/scratch/stacks/default/gradle-build")
    assert Path(tmpdir.split("=", 1)[1]).parent == Path(build).parent
    assert not Path(build).parent.exists()
    assert seen["checks"]["outside_readable"] is False
    assert seen["checks"]["ro_cache_readable"] is True and seen["checks"]["ro_cache_writable"] is False
    assert seen["checks"]["gradle_home_writable"] is True and seen["checks"]["sdk_readable"] is True
    assert seen["checks"]["tmpdir_writable"] is True
    # The controller-owned Gradle files keep project caches and build outputs out of the checkout.
    assert seen["checks"]["gradle_properties"] is not None
    props = (gradle_home / "gradle.properties").read_text()
    assert "org.gradle.daemon=false" in props
    assert f"org.gradle.projectcachedir={(gradle_home.parent / 'gradle-project-cache').resolve()}" in props
    assert (gradle_home / "init.d" / "agent-flow-verify.gradle").is_file()
    assert {"JAVA_HOME", "ANDROID_HOME", "GRADLE_USER_HOME", "GRADLE_RO_DEP_CACHE",
            "JAVA_TOOL_OPTIONS"} <= set(rec["env_keys"])
    assert rec["toolchain_probe"]["result"] == "ok"
    assert rec["provisioning"]["gradle"]["ro_dep_cache"] == str(ro.resolve())
    tools = {r["payload"]["tool"]: r["payload"] for r in vh.of_type(rp, body, "toolchain.observed")}
    assert tools["java"]["path"] == str(jdk.resolve())
    assert tools["java"]["digest"] == ih.sha256(jdk / "bin" / "java")
    assert tools["android-sdk"]["path"] == str(sdk.resolve())

    # A real test failure after a passing probe is `fail`, not `unavailable`.
    head = vh.work(rp, body, {"mode.txt": "fail\n"})
    vh.cont(rp, body)
    final = _final(rp, body)
    assert (final["sha"], final["result"]) == (head, "fail")
    gate = vh.gate_of(vh.receipt(rp, body), "test")
    assert (gate["outcome"], gate["reason"]) == ("fail", "exit_1")


def test_a_stack_without_provision_gradle_keeps_the_kit_env(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 G-P8, §32.x `feat/1a-jvm-android-verify`: java·android-sdk pin이 있어도 `provision.gradle`을 선언하지 않은 스택의 env·읽기 집합은 그대로다(JVM env 키 0, JDK 디렉터리 읽기 불가, probe 없음)."""
    jdk = fake_jdk(tmp_path / "jdk")
    sdk = fake_sdk(tmp_path / "android-sdk")
    files = {"gate.py": JVM_GATE, "mode.txt": "pass\n",
             "outside.txt": str(jdk.resolve() / "conf" / "security" / "java.security") + "\n"}
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])], files=files,
                        install_args=("--toolchain", f"java={jdk}", "--toolchain", f"android-sdk={sdk}"),
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    seen = _jvm(rec)
    assert all(v is None for v in seen["env"].values()), seen
    assert seen["checks"]["outside_readable"] is False
    assert not any(k.startswith(("JAVA", "GRADLE", "ANDROID")) for k in rec["env_keys"])
    assert rec.get("toolchain_probe") is None
    # The gate's own "java" exit (3: no JAVA_HOME) is an ordinary failure.
    assert _final(rp, body)["result"] == "fail"


@pytest.mark.parametrize(("case", "detail"), [
    ("java_unpinned", "java_unpinned"),
    ("ro_cache_missing", "ro_dep_cache_missing"),
    ("ro_cache_is_home", "ro_dep_cache_refused"),
    ("ro_cache_in_leader", "ro_dep_cache_refused"),
])
def test_a_jvm_stack_that_cannot_be_provisioned_is_unavailable_not_fail(af_bin, tmp_path: Path, case, detail):
    """원장 #382 — 유지 / 설계 §32.x `feat/1a-jvm-android-verify`: java pin 없음·RO 캐시 부재·RO 캐시가 HOME 자체이거나 leader 안이면 provisioning `failed`(detail로 구분) → gate 전부 `unavailable(provisioning_failed)` → `blocked(gate_unavailable)`, 아무것도 실행되지 않는다."""
    jdk = fake_jdk(tmp_path / "jdk")
    install = () if case == "java_unpinned" else ("--toolchain", f"java={jdk}")
    home = tmp_path / "run" / "home"
    ro = {"java_unpinned": None, "ro_cache_missing": str(tmp_path / "no-cache"), "ro_cache_is_home": str(home),
          "ro_cache_in_leader": str(tmp_path / "run" / "leader" / "vendor")}[case]
    files = {"gate.py": JVM_GATE, "mode.txt": "pass\n", "outside.txt": "/nonexistent\n", "vendor/x.txt": "x\n"}
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])], files=files,
                        gradle={} if ro is None else {"ro_dep_cache": ro}, install_args=install,
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "gate_unavailable"}, result.stdout
    rec = vh.receipt(rp, body)
    assert rec["provisioning"]["result"] == "failed" and rec["provisioning"]["detail"] == detail, rec
    gate = vh.gate_of(rec, "test")
    assert (gate["outcome"], gate["reason"], gate["exit_code"]) == ("unavailable", "provisioning_failed", None)
    assert rec["toolchain_probe"] is None
    assert vh.consuming(rp, body) == []


def test_java_and_android_sdk_are_explicit_directory_pins_checked_like_executables(af_bin: Path, leader: Path,
                                                                                    home: Path, tmp_path: Path):
    """원장 #200 — 유지(toolchain 후보는 대상 checkout·worktree·runtime root·node_modules 아래면 거부, canonical 경로로 pin) / 설계 §32.x `feat/1a-jvm-android-verify`: `--toolchain java=<JAVA_HOME>`·`android-sdk=<root>`는 명시로만 pin되는 디렉터리 pin이다 — PATH의 `java`는 pin하지 않고, `read_dirs`에는 그 디렉터리와 JDK symlink가 가리키는 기존 `/etc/java-*`만 들어간다."""
    on_path = tmp_path / "path-bin"
    on_path.mkdir()
    (on_path / "java").write_text("#!/bin/sh\necho 'openjdk 1'\n")
    (on_path / "java").chmod(0o755)
    path = f"{on_path}:/usr/bin:/bin"
    ih.ok_install(af_bin, leader, home, path=path)
    assert not {"java", "android-sdk"} & set(ih.kit_json(leader)["toolchain"])

    jdk = fake_jdk(tmp_path / "real-jdk")
    # Symlinks the JDK carries: one into a missing /etc/java-* entry, one to an arbitrary host path.
    (jdk / "conf" / "net.properties").symlink_to("/etc/java-af-fixture-missing/net.properties")
    elsewhere = tmp_path / "elsewhere" / "logging.properties"
    elsewhere.parent.mkdir()
    elsewhere.write_text("x\n")
    (jdk / "conf" / "logging.properties").symlink_to(elsewhere)
    alias = tmp_path / "jdk-alias"
    alias.symlink_to(jdk)
    sdk = fake_sdk(tmp_path / "sdk")
    ih.ok_install(af_bin, leader, home, "--toolchain", f"java={alias}", "--toolchain", f"android-sdk={sdk}",
                  path=path)
    tools = ih.kit_json(leader)["toolchain"]
    assert tools["java"] == {"path": str(jdk.resolve()), "version": "openjdk 21.0.99-fixture 2026-10-29",
                             "sha256": ih.sha256(jdk / "bin" / "java"), "read_dirs": [str(jdk.resolve())]}
    assert tools["android-sdk"] == {"path": str(sdk.resolve()), "version": None, "sha256": None,
                                    "read_dirs": [str(sdk.resolve())]}

    not_a_jdk = tmp_path / "empty-dir"
    not_a_jdk.mkdir()
    a_file = tmp_path / "plain-file"
    a_file.write_text("x\n")
    inside = leader / "vendor" / "jdk"
    fake_jdk(inside)
    for arg in (f"java={not_a_jdk}", f"java={a_file}", f"android-sdk={a_file}", f"java={inside}",
                "java=relative/jdk", f"android-sdk={tmp_path / 'missing'}"):
        result = ih.install(af_bin, leader, home, "--toolchain", arg, path=path)
        assert result.returncode == 2, (arg, result.stdout, result.stderr)
        if arg == f"java={inside}":
            assert "inside" in result.stderr, result.stderr
    # The refusals wrote nothing: the earlier pins stand.
    assert ih.kit_json(leader)["toolchain"]["java"]["path"] == str(jdk.resolve())


@pytest.mark.parametrize(("gradle", "accepted"), [
    ("{}", True),
    ("{ro_dep_cache: /var/cache/gradle-ro}", True),
    ("{ro_dep_cache: ~/.gradle/caches}", True),
    ("{ro_dep_cache: relative/caches}", False),
    ("{ro_dep_cache: /a/../b}", False),
    ("{ro_dep_cache: ''}", False),
    ("{ro_dep_cache: [a]}", False),
    ("{ro_dep_cache: /x, home: /y}", False),
    ("true", False),
    # §32.x feat/1a-gradle-home-provision: the wrapper distributions and the init scripts.
    ("{wrapper_dists: ~/.gradle/wrapper/dists}", True),
    ("{wrapper_dists: /opt/gradle-dists, ro_dep_cache: /var/cache/g}", True),
    ("{init_scripts: [~/.gradle/init.d/mirror.gradle.kts, /etc/gradle/init.gradle]}", True),
    ("{init_scripts: []}", True),
    ("{wrapper_dists: relative/dists}", False),
    ("{wrapper_dists: [/a]}", False),
    ("{init_scripts: /a/mirror.gradle}", False),
    ("{init_scripts: [relative/mirror.gradle]}", False),
    ("{init_scripts: [/a/../mirror.gradle]}", False),
    ("{init_scripts: [/a/mirror.txt]}", False),
    ("{init_scripts: [/a/mirror.gradle, /b/mirror.gradle]}", False),
    ("{init_scripts: [/a/agent-flow-verify.gradle]}", False),
    ("{init_scripts: [7]}", False),
    # §32.x feat/1b-stack-verify: declared JVM read directories (`~/.m2/repository`).
    ("{read_dirs: [~/.m2/repository, /opt/maven-repo]}", True),
    ("{read_dirs: []}", True),
    ("{read_dirs: ~/.m2/repository}", False),
    ("{read_dirs: [relative/repo]}", False),
    ("{read_dirs: [/a/../b]}", False),
    ("{read_dirs: [/a, /a]}", False),
    ("{read_dirs: [7]}", False),
    # §32.x feat/1b-gradle-prefetch (#103 안 A2): a boolean only.
    ("{prefetch: true}", True),
    ("{prefetch: false}", True),
    ("{prefetch: yes-please}", False),
    ("{prefetch: [true]}", False),
])
def test_provision_gradle_is_a_closed_mapping_with_an_absolute_or_home_path(af_bin, tmp_path: Path, gradle, accepted):
    """원장 #300 — 유지(profile YAML은 모든 층이 닫혀 있다) / 설계 §32.x `feat/1a-jvm-android-verify`·`feat/1a-gradle-home-provision`: `provision.gradle`은 키 `ro_dep_cache`·`wrapper_dists`(절대 경로 또는 `~/…`, `..` 없음)·`init_scripts`(그런 경로의 목록, basename은 `.gradle`/`.gradle.kts`, 서로 다르고 제어기 스크립트 이름이 아님)만 갖는 mapping이다."""
    path = dh.write(tmp_path / "probe.yaml", f"id: probe\ngates: []\nprovision:\n  gradle: {gradle}\n")
    result = dh.check(af_bin, "profile", path)
    if accepted:
        assert result.returncode == 0, result.stdout + result.stderr
    else:
        assert result.returncode != 0 and "provision.gradle" in (result.stdout + result.stderr), result


# --- the run Gradle home provisioning (§32.x feat/1a-gradle-home-provision) ------------------------

# A gate that reports what the run Gradle home holds: its init.d (names and bytes), the mirrored
# wrapper distribution, and whether the gate can read / write through the mirror; it then plants
# files a later verify must not run.
HOME_GATE = vh.gate_script(r"""
import json, os, pathlib

home = pathlib.Path(os.environ['GRADLE_USER_HOME'])
init = home / 'init.d'
seen = {'init': {p.name: p.read_bytes().hex() for p in sorted(init.iterdir())} if init.is_dir() else None}
dists = home / 'wrapper' / 'dists'
def listing(root):
    out = []
    for at, dirs, names in os.walk(root):  # never descends into a symlinked directory
        out.extend(os.path.relpath(os.path.join(at, n), root) for n in dirs + names)
    return sorted(out)
seen['dists'] = listing(dists) if dists.is_dir() else None
for rel in open('hash-dirs.txt').read().split() if os.path.exists('hash-dirs.txt') else []:
    hashed = dists / rel
    marker = hashed / 'gradle-9.9' / 'lib' / 'marker.txt'
    entry = {'ok_marker': (hashed / 'gradle-9.9-bin.zip.ok').is_file(),
             'is_link': (hashed / 'gradle-9.9').is_symlink()}
    try:
        entry['marker'] = marker.read_text()
    except OSError:
        entry['marker'] = None
    try:
        (hashed / 'gradle-9.9-bin.zip.lck').write_text('')
        entry['lock_writable'] = True
    except OSError:
        entry['lock_writable'] = False
    try:
        with open(marker, 'a') as handle:
            handle.write('tampered')
        entry['dist_writable'] = True
    except OSError:
        entry['dist_writable'] = False
    try:
        (hashed / 'gradle-9.9' / 'planted.txt').write_text('x')
        entry['dist_dir_writable'] = True
    except OSError:
        entry['dist_dir_writable'] = False
    seen[rel] = entry
print('HOME=' + json.dumps(seen, sort_keys=True))
# Plant what a later verify must not run or see.
if init.is_dir():
    (init / 'planted.gradle').write_text('throw new GradleException("planted")\n')
    for p in init.iterdir():
        if p.name != 'planted.gradle':
            p.write_text('// overwritten by a gate\n')
(home / 'init.gradle').write_text('throw new GradleException("planted")\n')
if dists.is_dir():
    (dists / 'gradle-6.6-bin').mkdir(exist_ok=True)
raise SystemExit(0)
""")


def _home_seen(rec: dict) -> dict:
    out = vh.gate_of(rec, "test")["stdout"]
    return json.loads(out.split("HOME=", 1)[1].splitlines()[0])


def wrapper_hash(url: str) -> str:
    """The Gradle wrapper's distribution directory name for ``url`` (``PathAssembler``: MD5, base 36)."""
    n = int(hashlib.md5(url.encode()).hexdigest(), 16)
    digits = "0123456789abcdefghijklmnopqrstuvwxyz"
    out = ""
    while n:
        n, r = divmod(n, 36)
        out = digits[r] + out
    return out or "0"


DIST_URL = "https://services.gradle.org/distributions/gradle-9.9-bin.zip"


def wrapper_properties(url: str = DIST_URL) -> str:
    return ("distributionBase=GRADLE_USER_HOME\ndistributionPath=wrapper/dists\n"
            f"distributionUrl={url.replace(':', chr(92) + ':', 1)}\n"
            "zipStoreBase=GRADLE_USER_HOME\nzipStorePath=wrapper/dists\n")


def fake_dists(root: Path, url: str = DIST_URL) -> dict[str, Path]:
    """A user ``wrapper/dists``: one complete install of ``url``, one incomplete (no ``.ok``) and a symlinked entry."""
    done = root / "gradle-9.9-bin" / wrapper_hash(url)
    (done / "gradle-9.9" / "lib").mkdir(parents=True)
    (done / "gradle-9.9" / "lib" / "marker.txt").write_text("dist\n")
    (done / "gradle-9.9-bin.zip.ok").write_text("")
    (done / "gradle-9.9-bin.zip.lck").write_text("")
    half = root / "gradle-9.9-bin" / "halfdone"
    (half / "gradle-9.9").mkdir(parents=True)
    elsewhere = root.parent / "elsewhere-dist"
    (elsewhere / "gradle-9.9").mkdir(parents=True)
    (elsewhere / "gradle-9.9-bin.zip.ok").write_text("")
    (root / "gradle-9.9-bin" / "linked").symlink_to(elsewhere)
    return {"done": done, "half": half}


def _tree(root: Path) -> dict[str, bytes | None]:
    return {str(p.relative_to(root)): (p.read_bytes() if p.is_file() and not p.is_symlink() else None)
            for p in sorted(root.rglob("*"))}


def test_declared_wrapper_dists_are_mirrored_read_only_into_the_run_gradle_home(af_bin, tmp_path: Path):
    """원장 #320 — 유지(gate runtime은 install pin·선언 경로만) / 설계 §32.x `feat/1a-gradle-home-provision`: `provision.gradle.wrapper_dists`의 완료된 설치(`*.zip.ok`가 있는 `<dist>/<hash>/`)만 run Gradle 홈 `wrapper/dists`에 실제 디렉터리 + 빈 `.ok` + 압축 해제 디렉터리 symlink로 비춘다 — gate는 배포본을 읽고 `.lck`를 만들 수 있지만 배포본(사용자 원본)에는 쓸 수 없고, 원본 트리는 바이트 그대로이며, gate가 남긴 것은 다음 verify 전에 지워진다."""
    jdk = fake_jdk(tmp_path / "jdk")
    home = tmp_path / "run" / "home"
    dists = home / ".gradle" / "wrapper" / "dists"
    made = fake_dists(dists)
    before = _tree(dists)
    done_rel = f"gradle-9.9-bin/{made['done'].name}"
    files = {"gate.py": HOME_GATE, "hash-dirs.txt": f"{done_rel}\ngradle-9.9-bin/halfdone\n",
             "gradle/wrapper/gradle-wrapper.properties": wrapper_properties()}
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])], files=files,
                        gradle={"wrapper_dists": "~/.gradle/wrapper/dists"},
                        install_args=("--toolchain", f"java={jdk}"), judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert _final(rp, body)["result"] == "green", rec
    seen = _home_seen(rec)
    # The complete install only (no `.lck`, no incomplete or symlinked entry); the distribution is a symlink.
    assert seen["dists"] == ["gradle-9.9-bin", done_rel, f"{done_rel}/gradle-9.9", f"{done_rel}/gradle-9.9-bin.zip.ok"], seen
    entry = seen[done_rel]
    assert entry == {"ok_marker": True, "is_link": True, "marker": "dist\n", "lock_writable": True,
                     "dist_writable": False, "dist_dir_writable": False}, entry
    assert seen["gradle-9.9-bin/halfdone"]["ok_marker"] is False
    assert _tree(dists) == before
    gradle = rec["provisioning"]["gradle"]
    assert gradle["wrapper_dists"] == str(dists.resolve())
    assert gradle["wrapper"] == {"dist": done_rel, "available": True}
    assert str(dists.resolve()) in gradle["read_dirs"]

    # The next verify rebuilds the mirror: what the gate planted there is gone.
    vh.work(rp, body, {"b.txt": "b\n"})
    vh.cont(rp, body)
    again = _home_seen(vh.receipt(rp, body))
    assert again["dists"] == seen["dists"]
    assert _tree(dists) == before


@pytest.mark.parametrize(("case", "detail"), [
    ("dist_missing", "wrapper_dist_missing"),
    ("dists_missing", "wrapper_dists_missing"),
    ("dists_is_home", "wrapper_dists_refused"),
])
def test_a_wrapper_distribution_the_declaration_lacks_is_unavailable_not_fail(af_bin, tmp_path: Path, case, detail):
    """원장 #382 — 유지(시작할 수 없는 필수 gate는 `unavailable` → `blocked`) / 설계 §32.x `feat/1a-gradle-home-provision`: checkout의 `gradle-wrapper.properties`가 가리키는 배포본(`<dist>/<MD5 base36>`)이 선언된 `wrapper_dists`에 없거나, `wrapper_dists`가 없거나 HOME 자체면 provisioning `failed` → gate 전부 `unavailable(provisioning_failed)` → `blocked(gate_unavailable)` — 내려받기를 시도하다 죽는 `fail`(rework)이 되지 않는다."""
    jdk = fake_jdk(tmp_path / "jdk")
    home = tmp_path / "run" / "home"
    dists = home / ".gradle" / "wrapper" / "dists"
    fake_dists(dists)
    url = DIST_URL.replace("9.9", "9.8") if case == "dist_missing" else DIST_URL
    declared = {"dist_missing": "~/.gradle/wrapper/dists", "dists_missing": "~/no-dists", "dists_is_home": str(home)}
    files = {"gate.py": HOME_GATE, "gradle/wrapper/gradle-wrapper.properties": wrapper_properties(url)}
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])], files=files,
                        gradle={"wrapper_dists": declared[case]}, install_args=("--toolchain", f"java={jdk}"),
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"a.txt": "a\n"})
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "gate_unavailable"}, result.stdout
    rec = vh.receipt(rp, body)
    assert (rec["provisioning"]["result"], rec["provisioning"]["detail"]) == ("failed", detail), rec
    gate = vh.gate_of(rec, "test")
    assert (gate["outcome"], gate["reason"], gate["exit_code"]) == ("unavailable", "provisioning_failed", None)
    assert vh.consuming(rp, body) == []
    if case == "dist_missing":
        # Environment action (the user installs that distribution): the same run resumes.
        hashed = dists / "gradle-9.8-bin" / wrapper_hash(url)
        (hashed / "gradle-9.8" / "lib").mkdir(parents=True)
        (hashed / "gradle-9.8-bin.zip.ok").write_text("")
        vh.cont(rp, body)
        assert _final(rp, body)["result"] == "green", vh.receipt(rp, body)
        assert vh.consuming(rp, body) == []


MIRROR_SCRIPT = "// a repository mirror (user-approved)\nallprojects { repositories { maven { url = uri('https://mirror.invalid/m2/') } } }\n"


def _stack_pin(rp, body) -> dict:
    [stack] = sh.one(rp, body["run"], "bundle.pinned")["profile"]["stacks"]
    return stack


def test_init_scripts_are_pinned_at_start_and_copied_byte_exact_into_each_verify(af_bin, tmp_path: Path):
    """원장 #224 — 유지(run은 pin한 정의로만 재개, 최신 원본으로 대체하지 않음) / 설계 §32.x `feat/1a-gradle-home-provision`: `provision.gradle.init_scripts[]`는 `start`가 바이트를 읽어 bundle 사본과 스택 pin `gradle_init[{source, name, sha256}]`으로 고정하고, 매 verify 전 run Gradle 홈 `init.d/`는 제어기 스크립트 + pin된 사본(바이트 그대로)뿐이다 — `start` 뒤 사용자 원본의 변경도, 앞 verify의 gate가 남긴 init script도 실행되지 않는다."""
    jdk = fake_jdk(tmp_path / "jdk")
    home = tmp_path / "run" / "home"
    user_init = home / ".gradle" / "init.d" / "mirror.gradle.kts"
    user_init.parent.mkdir(parents=True)
    user_init.write_text(MIRROR_SCRIPT)
    other = tmp_path / "team-gradle" / "extra.gradle"
    other.parent.mkdir()
    other.write_bytes(b"// extra\r\nprintln 'x'\n")
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])],
                        files={"gate.py": HOME_GATE},
                        gradle={"init_scripts": ["~/.gradle/init.d/mirror.gradle.kts", str(other)]},
                        install_args=("--toolchain", f"java={jdk}"), judge_inputs=["gate.py"])
    stack = _stack_pin(rp, body)
    assert stack["gradle_init"] == [
        {"source": "~/.gradle/init.d/mirror.gradle.kts", "name": "mirror.gradle.kts",
         "sha256": hashlib.sha256(MIRROR_SCRIPT.encode()).hexdigest()},
        {"source": str(other), "name": "extra.gradle", "sha256": hashlib.sha256(other.read_bytes()).hexdigest()},
    ]
    copy = vh.run_dir(rp, body) / "bundle" / f"gradle-init.{stack['id']}.mirror.gradle.kts"
    assert copy.read_text() == MIRROR_SCRIPT
    # The user edits the original after start: this run never picks it up.
    user_init.write_text("throw new GradleException('edited after start')\n")
    for sha_files in ({"a.txt": "a\n"}, {"b.txt": "b\n"}):
        vh.work(rp, body, sha_files)
        vh.cont(rp, body)
        rec = vh.receipt(rp, body)
        assert _final(rp, body)["result"] == "green", rec
        init = {k: bytes.fromhex(v) for k, v in _home_seen(rec)["init"].items()}
        assert sorted(init) == ["agent-flow-verify.gradle", "extra.gradle", "mirror.gradle.kts"], sorted(init)
        assert init["mirror.gradle.kts"] == MIRROR_SCRIPT.encode()
        assert init["extra.gradle"] == other.read_bytes()


def test_a_stack_without_init_scripts_has_no_gradle_init_pin(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §32.x `feat/1a-gradle-home-provision`: init script를 선언하지 않은 스택의 pin에는 `gradle_init` 키가 없다(기존 pin 바이트 그대로)."""
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "pass.py"])], files={"pass.py": "pass\n"},
                        judge_inputs=["pass.py"])
    assert "gradle_init" not in _stack_pin(rp, body)
    rp2, body2 = vh.setup(af_bin, tmp_path / "run2", [vh.gate("test", ["python3", "pass.py"])], files={"pass.py": "pass\n"}, gradle={},
                          judge_inputs=["pass.py"])
    assert "gradle_init" not in _stack_pin(rp2, body2)


@pytest.mark.parametrize("damage", ["changed", "missing"])
def test_a_changed_init_script_bundle_copy_is_never_run(af_bin, tmp_path: Path, damage):
    """원장 #224 — 유지(bundle 복사본 불일치는 blocked) / 설계 §32.x `feat/1a-gradle-home-provision`: pin과 다른(또는 없는) init script 사본은 profile 사본 손상과 같은 번들 무결성 경로 — `bundle.observed{state}` → `blocked(bundle_invalid)`, verify 결과 0(gate 실행 0)."""
    jdk = fake_jdk(tmp_path / "jdk")
    script = tmp_path / "user-init" / "mirror.gradle"
    script.parent.mkdir()
    script.write_text(MIRROR_SCRIPT)
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "gate.py"])],
                        files={"gate.py": HOME_GATE}, gradle={"init_scripts": [str(script)]},
                        install_args=("--toolchain", f"java={jdk}"), judge_inputs=["gate.py"])
    copy = vh.run_dir(rp, body) / "bundle" / f"gradle-init.{_stack_pin(rp, body)['id']}.mirror.gradle"
    assert copy.is_file()
    if damage == "changed":
        copy.write_text("throw new GradleException('tampered')\n")
    else:
        copy.unlink()
    vh.work(rp, body, {"a.txt": "a\n"})
    result = vh.cont(rp, body)
    assert vh.decision(result) == {"decision": "blocked", "reason": "bundle_invalid"}, result.stdout
    observed = vh.of_type(rp, body, "bundle.observed")
    assert observed and observed[-1]["payload"]["state"] == ("mismatch" if damage == "changed" else "missing")
    assert vh.results(rp, body) == []


@pytest.mark.parametrize("case", ["missing", "directory", "in_leader", "secret", "too_large", "not_utf8"])
def test_start_refuses_an_init_script_it_cannot_pin(af_bin, tmp_path: Path, case):
    """원장 해당 없음 — 설계 §32.x `feat/1a-gradle-home-provision`, §5·§13(d): init script는 verify 안에서 실행되는 코드라 `start`가 pin할 수 없으면(없음·정규 파일 아님·에이전트가 쓸 수 있는 leader 안·비밀 모양·64 KiB 초과·비 UTF-8) run을 만들지 않는다(rc 2, 비밀이면 code `secret_shaped`이고 본문을 내보내지 않는다)."""
    run_root = tmp_path / "run"
    user = tmp_path / "user-init"
    user.mkdir()
    secret = "ghp_" + "a1B2c3D4e5" * 4
    target = {
        "missing": user / "absent.gradle",
        "directory": user / "dir.gradle",
        "in_leader": run_root / "leader" / "tools" / "mirror.gradle",
        "secret": user / "secret.gradle",
        "too_large": user / "large.gradle",
        "not_utf8": user / "latin.gradle",
    }[case]
    if case == "directory":
        target.mkdir()
    elif case == "secret":
        target.write_text(f"// token\ndef token = '{secret}'\n")
    elif case == "too_large":
        target.write_text("// x\n" * (70 * 1024 // 5))
    elif case == "not_utf8":
        target.write_bytes(b"// caf\xe9\n")
    files = {"pass.py": "pass\n", **({"tools/mirror.gradle": MIRROR_SCRIPT} if case == "in_leader" else {})}
    rp = sh.setup(af_bin, run_root, files=files)
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
             vh.profile_yaml([vh.gate("test", ["python3", "pass.py"])], gradle={"init_scripts": [str(target)]},
                             judge_inputs=["pass.py"]))
    result = sh.start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    body = sh.refused(result)
    out = result.stdout + result.stderr
    assert "provision.gradle.init_scripts[0]" in out, out
    if case == "secret":
        assert body["refused"] == "secret_shaped" and secret not in out
    else:
        assert body["refused"] == "provision_gradle", body
    assert not (rp.common / "agent-flow" / "runs").exists() or not any((rp.common / "agent-flow" / "runs").iterdir())


# --- Gradle test-results, declared JVM read directories (§32.x feat/1b-stack-verify) ---------------

# A stand-in Gradle wrapper: test-like tasks write JUnit results under the redirected build directory
# like Gradle does (`<build dir>/<project>/test-results/<task>/TEST-*.xml`); `mode-<task>.txt` says what.
FAKE_GRADLEW = r"""#!/bin/sh
rc=0
for task in "$@"; do
  case "$task" in -*) continue ;; esac
  mode=none
  [ -f "mode-$task.txt" ] && mode=$(cat "mode-$task.txt")
  out="$AF_VERIFY_GRADLE_BUILD_DIR/_root/test-results/$task"
  case "$mode" in
    none) ;;
    pass) mkdir -p "$out"
          printf '<?xml version="1.0"?><testsuite name="a.B" tests="1"><testcase classname="a.B" name="works"/></testsuite>' > "$out/TEST-a.B.xml" ;;
    fail) mkdir -p "$out"
          printf '<?xml version="1.0"?><testsuite name="a.B" tests="1"><testcase classname="a.B" name="breaks"><failure message="x"/></testcase></testsuite>' > "$out/TEST-a.B.xml"
          rc=1 ;;
    skipped) mkdir -p "$out"
          printf '<?xml version="1.0"?><testsuite name="a.B" tests="1"><testcase classname="a.B" name="later"><skipped/></testcase></testsuite>' > "$out/TEST-a.B.xml" ;;
    damaged) mkdir -p "$out"
          printf '<testsuite name="a.B"><testcase classname="a.B" name="cut' > "$out/TEST-a.B.xml" ;;
  esac
done
exit $rc
"""


def _commit_executable(rp, body, rel: str, text: str) -> None:
    path = vh.ws(body) / rel
    path.write_text(text)
    path.chmod(0o755)
    rp.git("add", "-f", "--", rel, cwd=vh.ws(body))
    rp.git("-c", "user.name=w", "-c", "user.email=w@e", "commit", "-q", "-m", "gradlew", cwd=vh.ws(body))
    # Design §35 4: work leaves only with a handoff bound to this commit
    # that states its open decisions (here: none).
    vh.attest_handoff(rp, body)


def _outcomes(rec: dict) -> dict:
    return {g["id"]: (g["outcome"], g["reason"]) for g in rec["gates"]}


def test_gradle_test_results_are_the_receipt_and_obey_the_zero_executed_rule(af_bin, tmp_path: Path):
    """원장 #382 — 유지(환경 사유는 `fail`이 아님) / 설계 §9 (2)·(4)·§32.x `feat/1-verify-zero-executed`·`feat/1b-stack-verify`(L8 잔여): JVM 스택의 Gradle test gate(`./gradlew test`·`testDebugUnitTest`)는 build dir 아래 `test-results/**/TEST-*.xml`이 receipt다 — 통과 case는 `green`(cases·`junit_source: gradle_test_results`), 결과 없음·skipped만은 `fail(no_tests)`, 손상은 `error(receipt_damaged)`; 같은 스택 앞 gate의 결과는 다음 test gate에 섞이지 않고, test task가 아닌 Gradle gate(`assembleDebug`)는 exit 코드만 본다."""
    jdk = fake_jdk(tmp_path / "jdk")
    gates = [vh.gate("test", ["./gradlew", "test"]), vh.gate("assemble", ["./gradlew", "assembleDebug"]),
             vh.gate("unit", ["./gradlew", "testDebugUnitTest"])]
    rp, body = vh.setup(af_bin, tmp_path / "run", gates, files={"mode-test.txt": "pass\n"}, gradle={},
                        install_args=("--toolchain", f"java={jdk}"))
    _commit_executable(rp, body, "gradlew", FAKE_GRADLEW)
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert _outcomes(rec) == {"test": ("green", "exit_0"), "assemble": ("green", "exit_0"),
                              "unit": ("fail", "no_tests")}, rec
    test = vh.gate_of(rec, "test")
    assert test["cases"] == [{"name": "works", "classname": "a.B", "outcome": "passed"}]
    assert test["junit_source"] == "gradle_test_results" and test["tests"] == 1
    assert vh.gate_of(rec, "assemble")["junit_source"] is None
    assert vh.gate_of(rec, "unit")["tests"] == 0 and vh.gate_of(rec, "unit")["cases"] == []
    assert vh.results(rp, body)[-1]["payload"]["result"] == "fail"

    # Skipped only is not an executed test; a failing case fails.
    vh.work(rp, body, {"mode-test.txt": "skipped\n", "mode-testDebugUnitTest.txt": "fail\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert _outcomes(rec)["test"] == ("fail", "no_tests"), rec
    assert _outcomes(rec)["unit"] == ("fail", "exit_1"), rec

    # A damaged result file is the environment's receipt failure, not a test failure.
    vh.work(rp, body, {"mode-test.txt": "damaged\n", "mode-testDebugUnitTest.txt": "pass\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert _outcomes(rec)["test"] == ("error", "receipt_damaged"), rec
    assert _outcomes(rec)["unit"] == ("green", "exit_0"), rec
    assert vh.results(rp, body)[-1]["payload"]["result"] == "error"


READ_GATE = vh.gate_script("""
import os, pathlib
target = pathlib.Path(open('m2.txt').read().strip()) / 'marker.txt'
try:
    print('READ=' + target.read_text().strip())
except OSError:
    print('READ=none')
junit([('test_read', 'passed')])
""")


def test_declared_jvm_read_dirs_join_the_read_set_and_credential_dirs_are_refused(af_bin, tmp_path: Path):
    """원장 #320 — 유지(gate runtime은 install pin·선언 경로만) / 설계 §32.x `feat/1b-stack-verify`(`~/.m2` 선언): `provision.gradle.read_dirs[]`의 디렉터리는 읽기 집합에만 들어간다 — 없으면 provisioning `read_dirs_missing` → `unavailable` → blocked(환경 조치 뒤 같은 run이 전진), 바로 아래 build tool 자격 증명 파일(`settings.xml`)이 있으면 `read_dirs_refused`."""
    jdk = fake_jdk(tmp_path / "jdk")
    home = tmp_path / "ok" / "home"
    repo = home / ".m2" / "repository"
    rp, body = vh.setup(af_bin, tmp_path / "ok", [vh.gate("test", ["python3", "gate.py"])],
                        files={"gate.py": READ_GATE, "m2.txt": str(repo) + "\n"},
                        gradle={"read_dirs": ["~/.m2/repository"]}, install_args=("--toolchain", f"java={jdk}"),
                        judge_inputs=["gate.py"])
    assert rp.home == home
    vh.work(rp, body, {"a.txt": "a\n"})
    first = vh.cont(rp, body)
    assert vh.decision(first) == {"decision": "blocked", "reason": "gate_unavailable"}
    rec = vh.receipt(rp, body)
    assert rec["provisioning"]["detail"] == "read_dirs_missing", rec
    assert _outcomes(rec)["test"] == ("unavailable", "provisioning_failed")
    repo.mkdir(parents=True)
    (repo / "marker.txt").write_text("cached\n")
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green", rec
    assert "READ=cached" in vh.gate_of(rec, "test")["stdout"].splitlines()
    assert rec["provisioning"]["gradle"]["declared_read_dirs"] == [str(repo.resolve())]
    assert vh.consuming(rp, body) == []

    # `~/.m2` itself holds the Maven credentials file: refused, never read.
    bad_home = tmp_path / "bad" / "home"
    rp2, body2 = vh.setup(af_bin, tmp_path / "bad", [vh.gate("test", ["python3", "gate.py"])],
                          files={"gate.py": READ_GATE, "m2.txt": str(bad_home / ".m2") + "\n"},
                          gradle={"read_dirs": ["~/.m2"]}, install_args=("--toolchain", f"java={jdk}"),
                          judge_inputs=["gate.py"])
    (bad_home / ".m2").mkdir(parents=True)
    (bad_home / ".m2" / "settings.xml").write_text("<settings><servers/></settings>\n")
    (bad_home / ".m2" / "marker.txt").write_text("secret\n")
    vh.work(rp2, body2, {"a.txt": "a\n"})
    vh.cont(rp2, body2)
    rec2 = vh.receipt(rp2, body2)
    assert rec2["provisioning"]["detail"] == "read_dirs_refused", rec2
    assert _outcomes(rec2)["test"] == ("unavailable", "provisioning_failed")
    assert "secret" not in json.dumps(rec2)


# --- opt-in: the real JDK, Android SDK and Gradle caches of this host ------------------------------

REAL_JDK = Path("/usr/lib/jvm/java-21-openjdk-amd64")
REAL_SDK = Path("/opt/android-sdk")
REAL_CACHES = Path("/root/.gradle/caches")
REAL_DISTS = Path("/root/.gradle/wrapper/dists")
REAL_DIST = REAL_DISTS / "gradle-9.0.0-bin"
# The user's repository-mirror init script: the RO cache entries are keyed to that mirror.
REAL_MIRROR_INIT = Path("/root/.gradle/init.d/cskill-maven-mirror.gradle.kts")
HOST_GRADLE = Path("/opt/gradle/bin/gradle")


def _real_jvm_host() -> str | None:
    if os.environ.get("AF_REAL_JVM") == "0":
        return "AF_REAL_JVM=0"
    for need in (REAL_JDK / "bin" / "java", REAL_SDK, REAL_CACHES / "modules-2", REAL_DIST, REAL_MIRROR_INIT,
                 HOST_GRADLE):
        if not need.exists():
            return f"{need} is not on this host"
    jars = list((REAL_CACHES / "modules-2" / "files-2.1" / "junit" / "junit" / "4.13.2").rglob("*.jar"))
    if not jars:
        return "junit 4.13.2 is not in the Gradle cache"
    return None


def test_opt_in_real_jdk_and_gradle_gate_is_green_under_the_verify_profile(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §21 L8 실측, §32.x `feat/1a-jvm-android-verify`·`feat/1a-gradle-home-provision` opt-in 검사: 이 호스트에 실제 JDK(`/etc/java-21-openjdk` symlink)·Android SDK·`~/.gradle/caches`·wrapper 배포본·미러 init script가 있으면 실제 `./gradlew --offline test`(JUnit 4, `mavenCentral()`, 의존성은 RO 캐시) gate가 verify profile 안에서 `green`이고 checkout bracket이 깨지지 않는다(없으면 skip). run Gradle 홈은 선언된 provisioning(`wrapper_dists`·`init_scripts`)만으로 채워진다 — 테스트는 아무것도 미리 넣지 않고, 사용자 `~/.gradle`은 바뀌지 않는다."""
    why = _real_jvm_host()
    if why:
        pytest.skip(why)
    # The wrapper files, generated outside the run by the host's Gradle.
    gen = tmp_path / "wrapper-gen"
    gen.mkdir()
    (gen / "settings.gradle").write_text("rootProject.name = 'gen'\n")
    env = {"PATH": "/usr/bin:/bin", "HOME": str(tmp_path / "gen-home"), "JAVA_HOME": str(REAL_JDK),
           "GRADLE_USER_HOME": str(tmp_path / "gen-gradle-home")}
    made = subprocess.run([str(HOST_GRADLE), "wrapper", "--gradle-version", "9.0.0", "--offline", "-q"], cwd=gen,
                          env=env, capture_output=True, text=True, timeout=300, check=False)
    if made.returncode != 0:
        pytest.skip(f"the host Gradle cannot generate a wrapper: {made.stderr[-400:]}")
    files = {
        "settings.gradle": "rootProject.name = 'tiny'\n",
        "build.gradle": "plugins { id 'java' }\n"
                        "repositories { mavenCentral() }\n"
                        "dependencies { testImplementation 'junit:junit:4.13.2' }\n",
        "src/main/java/a/A.java": "package a; public class A { public static int one() { return 1; } }\n",
        "src/test/java/a/ATest.java": "package a; public class ATest { @org.junit.Test public void one() "
                                      "{ org.junit.Assert.assertEquals(1, A.one()); } }\n",
    }
    for rel in ("gradlew", "gradle/wrapper/gradle-wrapper.properties"):
        files[rel] = (gen / rel).read_text()
    gates = [vh.gate("test", ["./gradlew", "--offline", "-q", "test"], timeout_s=600)]
    stamp = {p: p.stat().st_mtime_ns for p in (REAL_DIST, *REAL_DIST.iterdir(), REAL_MIRROR_INIT)}
    gradle = {"ro_dep_cache": str(REAL_CACHES), "wrapper_dists": str(REAL_DISTS),
              "init_scripts": [str(REAL_MIRROR_INIT)]}
    rp, body = vh.setup(af_bin, tmp_path / "run", gates, files=files, gradle=gradle,
                        install_args=("--toolchain", f"java={REAL_JDK}", "--toolchain", f"android-sdk={REAL_SDK}"))
    java = ih.kit_json(rp.leader)["toolchain"]["java"]
    assert "/etc/java-21-openjdk" in java["read_dirs"], java
    # Binary files the text helper cannot carry, committed by the worker.
    root = vh.ws(body)
    (root / "gradle" / "wrapper").mkdir(parents=True, exist_ok=True)
    shutil.copy2(gen / "gradle" / "wrapper" / "gradle-wrapper.jar", root / "gradle" / "wrapper" / "gradle-wrapper.jar")
    (root / "gradlew").chmod(0o755)
    rp.git("add", "-A", "-f", "--", "gradle", "gradlew", cwd=root)
    head = vh.work(rp, body, {"README.md": "tiny\n"})
    vh.cont(rp, body, timeout=900)
    final = _final(rp, body)
    rec = vh.receipt(rp, body)
    assert (final["sha"], final["result"]) == (head, "green"), json.dumps(rec, indent=1)[-4000:]
    assert rec["toolchain_probe"]["result"] == "ok"
    assert vh.gate_of(rec, "test")["exit_code"] == 0
    assert rec["provisioning"]["gradle"]["wrapper"]["available"] is True
    # The user's Gradle home is untouched (no lock, no marker, no install written there).
    assert {p: p.stat().st_mtime_ns for p in stamp} == stamp
    assert sorted(p.name for p in REAL_DIST.iterdir()) == sorted(p.name for p in stamp if p.parent == REAL_DIST)


@pytest.mark.parametrize(("files", "init", "robolectric"), [
    pytest.param({}, None, False, id="gradle_stack"),
    pytest.param({"gradle/libs.versions.toml": 'robolectric = "4.14.1"\n'}, None, True, id="robolectric_unset"),
    pytest.param({"app/build.gradle.kts": 'testImplementation("org.robolectric:robolectric:4.14.1")\n'},
                 "systemProperty 'robolectric.offline', 'true'\n", False, id="robolectric_offline_pinned"),
])
def test_start_warns_what_offline_gradle_verify_cannot_classify_yet(af_bin, tmp_path: Path, files, init, robolectric):
    """원장 #286 — 유지(verify 환경은 대상 sha에서 만든다; 경고는 gate·Decision을 바꾸지 않는다) — 설계 §32.x `feat/1a-gradle-home-provision` 한계(#103, 안 D): `provision.gradle`을 선언한 스택마다 `start`가 `W-GRADLE-OFFLINE`(RO 캐시에 없는 의존성은 아직 `fail`·rework로 기록됨 — 먼저 gate task를 밖에서 한 번 돌려 캐시를 채운다)을 내고, Gradle 파일이 Robolectric을 쓰는데 pin된 init script 어디에도 `robolectric.offline`이 없으면 `W-ROBOLECTRIC`을 더 낸다; 선언이 없는 스택에는 둘 다 없다. 경고 전용 — run은 생긴다."""
    jdk = fake_jdk(tmp_path / "jdk")
    gradle: dict = {}
    if init is not None:
        script = tmp_path / "team-gradle" / "robolectric.gradle"
        script.parent.mkdir()
        script.write_text(init)
        gradle["init_scripts"] = [str(script)]
    rp, body = vh.setup(af_bin, tmp_path / "run", [vh.gate("test", ["python3", "pass.py"])],
                        files={"pass.py": "pass\n", **files}, gradle=gradle, install_args=("--toolchain", f"java={jdk}"),
                        judge_inputs=["pass.py"])
    codes = [b["code"] for b in body["banners"]]
    assert codes.count("W-GRADLE-OFFLINE") == 1 and "#103" in json.dumps(body["banners"])
    assert ("W-ROBOLECTRIC" in codes) is robolectric
    _, plain = vh.setup(af_bin, tmp_path / "plain", [vh.gate("test", ["python3", "pass.py"])],
                        files={"pass.py": "pass\n", **files}, judge_inputs=["pass.py"])
    assert not {"W-GRADLE-OFFLINE", "W-ROBOLECTRIC"} & {b["code"] for b in plain["banners"]}


# --- the base-commit dependency prefetch (§32.x feat/1b-gradle-prefetch, #103 안 A2) -----------------

# A fake wrapper. In the base checkout (no WORK-ONLY.txt) it "downloads" a dependency into the
# Gradle home, recording which tree it ran on and how often, and exits 3 (an exit the prefetch
# never judges). In the agent's commit it is the gate: green only when the dependency is cached.
PREFETCH_GRADLEW = r"""#!/bin/sh
home="$GRADLE_USER_HOME"
if [ -f WORK-ONLY.txt ]; then
  if [ -f "$home/caches/fake-dep.jar" ]; then echo "dep from $(cat "$home/caches/fake-dep.jar")"; exit 0; fi
  echo "Could not resolve fake-dep (offline)"; exit 1
fi
mkdir -p "$home/caches"
cat VERSION > "$home/caches/fake-dep.jar"
n=$(cat "$home/prefetch-count" 2>/dev/null || echo 0)
echo $((n + 1)) > "$home/prefetch-count"
exit 3
"""


def _prefetch_run(af_bin, tmp_path: Path, prefetch: bool):
    jdk = fake_jdk(tmp_path / "jdk")
    rp = sh.setup(af_bin, tmp_path, files={"VERSION": "base\n"}, install_args=("--toolchain", f"java={jdk}"))
    wrapper = rp.leader / "gradlew"
    wrapper.write_text(PREFETCH_GRADLEW)
    wrapper.chmod(0o755)
    sh.commit_all(rp, "base with gradlew")
    gates = [vh.gate("build", ["./gradlew", "assembleDebug"])]
    sh.write(rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
             vh.profile_yaml(gates, gradle={"prefetch": prefetch}))
    body, _ = sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp)))
    sh.to_work(rp, body["run"], ws=sh.ws_of(body))
    return rp, body


def test_gradle_prefetch_fills_the_run_cache_from_the_base_commit_once(af_bin, tmp_path: Path):
    """원장 #286 — 유지(verify 환경은 대상 sha에서 만들고 gate 판정 입력은 대상 sha 그대로) — 설계 §32.x `feat/1b-gradle-prefetch`(#103 안 A2): `provision.gradle.prefetch: true`면 첫 verify의 provisioning이 run의 base commit(에이전트 commit이 아님)을 별도 checkout에 추출해 `gradlew` gate를 같은 인자로 1회 돌려 run Gradle 홈 캐시를 채우고(exit code는 판정에 쓰지 않음), 그 다음 gate는 대상 sha에서 그 캐시로 `green`; 같은 run의 다음 verify는 `cached`로 다시 돌지 않는다. 선언이 없으면 같은 gate는 `fail`(오늘의 동작)."""
    rp, body = _prefetch_run(af_bin, tmp_path / "on", True)
    vh.work(rp, body, {"VERSION": "agent\n", "WORK-ONLY.txt": "x\n"})
    vh.cont(rp, body)
    rec = vh.receipt(rp, body)
    prefetch = rec["provisioning"]["gradle"]["prefetch"]
    base = next(r["payload"]["integration_base_oid"] for r in vh.records(rp, body) if r["type"] == "run.created")
    assert prefetch["result"] == "ran" and prefetch["base"] == base, prefetch
    assert prefetch["gates"] == [{"id": "build", "exit_code": 3, "timed_out": False}], prefetch
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green", rec
    assert "dep from base" in json.dumps(vh.gate_of(rec, "build")), vh.gate_of(rec, "build")
    vh.work(rp, body, {"WORK-ONLY.txt": "y\n"})
    vh.cont(rp, body)
    again = vh.receipt(rp, body)["provisioning"]["gradle"]["prefetch"]
    assert again == {"result": "cached", "base": base}, again
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"

    rp2, body2 = _prefetch_run(af_bin, tmp_path / "off", False)
    vh.work(rp2, body2, {"VERSION": "agent\n", "WORK-ONLY.txt": "x\n"})
    vh.cont(rp2, body2)
    assert "prefetch" not in vh.receipt(rp2, body2)["provisioning"]["gradle"]
    assert vh.results(rp2, body2)[-1]["payload"]["result"] == "fail"


def test_a_closure_gated_graph_refuses_a_jvm_stack_without_a_declared_test_closure(af_bin, tmp_path: Path):
    """결정 2026-11-10(#12 W) / 설계 §9 `evidence.test_first`, 제안 refactor-contract-graph §3.2: `test_first`·`contract`
    노드가 있는 그래프(`bugfix@1`·`refactor@1`)는 증거를 test closure로 판정한다. kit 기본 closure는 Python 배치라
    JVM 스택(`provision.gradle`)의 테스트 파일과 맞지 않으므로, 그 profile이 `test_paths`·`test_config_paths`를
    선언하지 않으면 `start`가 거부한다(`test_closure_undeclared`, 아무것도 쓰지 않음). `core-stage1`은 closure를 쓰지
    않으므로 같은 profile로 시작한다. 선언하면 두 그래프도 시작한다."""
    jdk = fake_jdk(tmp_path / "jdk")
    rp = sh.setup(af_bin, tmp_path / "run", files={"gate.py": JVM_GATE, "mode.txt": "pass\n"},
                  install_args=("--toolchain", f"java={jdk}"))
    profile = rp.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml"
    undeclared = vh.profile_yaml([vh.gate("test", ["python3", "gate.py"])], gradle={}, judge_inputs=["gate.py"])
    sh.write(profile, undeclared)
    spec = str(sh.spec_file(rp))
    for comp in ("bugfix@1", "refactor@1"):
        body = sh.refused(sh.start(rp, "--profile", vh.PROFILE, "--spec", spec, composition=comp))
        assert body["refused"] == "test_closure_undeclared", body
        assert "test_paths and test_config_paths" in body["message"], body
    sh.ok_start(rp, "--profile", vh.PROFILE, "--spec", spec, composition="core-stage1@1")
    # Declaring both closure parts lets the closure-gated graphs start (fresh leader: one live run per repo).
    rp2 = sh.setup(af_bin, tmp_path / "run2", files={"gate.py": JVM_GATE, "mode.txt": "pass\n"},
                   install_args=("--toolchain", f"java={jdk}"))
    sh.write(rp2.leader / ".agent-flow" / "profiles" / f"{vh.PROFILE}.yaml",
             undeclared + 'test_paths: ["**/src/test/**"]\ntest_config_paths: ["**/build.gradle.kts"]\n')
    sh.ok_start(rp2, "--profile", vh.PROFILE, "--spec", str(sh.spec_file(rp2)), composition="bugfix@1")
