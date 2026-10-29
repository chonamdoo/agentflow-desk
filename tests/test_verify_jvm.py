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

The black-box guards use fake toolchains (a shell-script ``java``); the last
guard runs a real JDK + Gradle gate only when this host carries them.
"""

from __future__ import annotations

import json
import os
import shutil
import subprocess
from pathlib import Path

import pytest

import decl_helpers as dh
import install_helpers as ih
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
                        gradle={}, install_args=("--toolchain", f"java={jdk}"))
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
                        install_args=("--toolchain", f"java={jdk}", "--toolchain", f"android-sdk={sdk}"))
    ro = rp.home / ".gradle" / "caches"
    (ro / "modules-2").mkdir(parents=True)
    (ro / "modules-2" / "marker.txt").write_text("cached\n")
    vh.work(rp, body, {"a.txt": "a\n"})
    vh.cont(rp, body)
    assert _final(rp, body)["result"] == "green", vh.receipt(rp, body)
    rec = vh.receipt(rp, body)
    seen = _jvm(rec)
    gradle_home = rp.common / "agent-flow" / "cache" / body["run"] / "gradle-home"
    env = seen["env"]
    tmpdir = env.pop("JAVA_TOOL_OPTIONS")
    build = env.pop("AF_VERIFY_GRADLE_BUILD_DIR")
    assert env == {
        "JAVA_HOME": str(jdk.resolve()), "ANDROID_HOME": str(sdk.resolve()),
        "GRADLE_USER_HOME": str(gradle_home.resolve()), "GRADLE_RO_DEP_CACHE": str(ro.resolve()),
    }
    # Both point into the per-verify scratch (removed after the verify).
    assert tmpdir.startswith("-Djava.io.tmpdir=") and tmpdir.endswith("/scratch/tmp"), tmpdir
    assert build.endswith("/scratch/gradle-build") and Path(tmpdir.split("=", 1)[1]).parent == Path(build).parent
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
                        install_args=("--toolchain", f"java={jdk}", "--toolchain", f"android-sdk={sdk}"))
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
                        gradle={} if ro is None else {"ro_dep_cache": ro}, install_args=install)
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
])
def test_provision_gradle_is_a_closed_mapping_with_an_absolute_or_home_path(af_bin, tmp_path: Path, gradle, accepted):
    """원장 #300 — 유지(profile YAML은 모든 층이 닫혀 있다) / 설계 §32.x `feat/1a-jvm-android-verify`: `provision.gradle`은 키 `ro_dep_cache`(절대 경로 또는 `~/…`, `..` 없음)만 갖는 mapping이다."""
    path = dh.write(tmp_path / "probe.yaml", f"id: probe\ngates: []\nprovision:\n  gradle: {gradle}\n")
    result = dh.check(af_bin, "profile", path)
    if accepted:
        assert result.returncode == 0, result.stdout + result.stderr
    else:
        assert result.returncode != 0 and "provision.gradle" in (result.stdout + result.stderr), result


# --- opt-in: the real JDK, Android SDK and Gradle caches of this host ------------------------------

REAL_JDK = Path("/usr/lib/jvm/java-21-openjdk-amd64")
REAL_SDK = Path("/opt/android-sdk")
REAL_CACHES = Path("/root/.gradle/caches")
REAL_DISTS = Path("/root/.gradle/wrapper/dists/gradle-9.0.0-bin")
HOST_GRADLE = Path("/opt/gradle/bin/gradle")
MIRROR = "https://maven-central.storage-download.googleapis.com/maven2/"


def _real_jvm_host() -> str | None:
    if os.environ.get("AF_REAL_JVM") == "0":
        return "AF_REAL_JVM=0"
    for need in (REAL_JDK / "bin" / "java", REAL_SDK, REAL_CACHES / "modules-2", REAL_DISTS, HOST_GRADLE):
        if not need.exists():
            return f"{need} is not on this host"
    jars = list((REAL_CACHES / "modules-2" / "files-2.1" / "junit" / "junit" / "4.13.2").rglob("*.jar"))
    if not jars:
        return "junit 4.13.2 is not in the Gradle cache"
    return None


def test_opt_in_real_jdk_and_gradle_gate_is_green_under_the_verify_profile(af_bin, tmp_path: Path):
    """원장 해당 없음 — 설계 §21 L8 실측, §32.x `feat/1a-jvm-android-verify` opt-in 검사: 이 호스트에 실제 JDK(`/etc/java-21-openjdk` symlink)·Android SDK·`~/.gradle/caches`·wrapper 배포본이 있으면 실제 `./gradlew --offline test`(JUnit 4, 의존성은 RO 캐시) gate가 verify profile 안에서 `green`이고 checkout bracket이 깨지지 않는다(없으면 skip). wrapper 배포본은 provisioning 후속이라 테스트가 run Gradle 홈에 미리 넣는다."""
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
                        f"repositories {{ maven {{ url = uri('{MIRROR}') }} }}\n"
                        "dependencies { testImplementation 'junit:junit:4.13.2' }\n",
        "src/main/java/a/A.java": "package a; public class A { public static int one() { return 1; } }\n",
        "src/test/java/a/ATest.java": "package a; public class ATest { @org.junit.Test public void one() "
                                      "{ org.junit.Assert.assertEquals(1, A.one()); } }\n",
    }
    for rel in ("gradlew", "gradle/wrapper/gradle-wrapper.properties"):
        files[rel] = (gen / rel).read_text()
    gates = [vh.gate("test", ["./gradlew", "--offline", "-q", "test"], timeout_s=600)]
    rp, body = vh.setup(af_bin, tmp_path / "run", gates, files=files, gradle={"ro_dep_cache": str(REAL_CACHES)},
                        install_args=("--toolchain", f"java={REAL_JDK}", "--toolchain", f"android-sdk={REAL_SDK}"))
    java = ih.kit_json(rp.leader)["toolchain"]["java"]
    assert "/etc/java-21-openjdk" in java["read_dirs"], java
    # Binary files the text helper cannot carry, committed by the worker.
    root = vh.ws(body)
    (root / "gradle" / "wrapper").mkdir(parents=True, exist_ok=True)
    shutil.copy2(gen / "gradle" / "wrapper" / "gradle-wrapper.jar", root / "gradle" / "wrapper" / "gradle-wrapper.jar")
    (root / "gradlew").chmod(0o755)
    rp.git("add", "-A", "-f", "--", "gradle", "gradlew", cwd=root)
    # The wrapper distribution in the run's Gradle home (provisioning is a follow-up).
    dists = rp.common / "agent-flow" / "cache" / body["run"] / "gradle-home" / "wrapper" / "dists" / REAL_DISTS.name
    dists.mkdir(parents=True)
    for hashed in REAL_DISTS.iterdir():
        (dists / hashed.name).mkdir()
        # Hard links for the unpacked distribution (read only); own copies of the marker files.
        subprocess.run(["cp", "-al", str(hashed / "gradle-9.0.0"), str(dists / hashed.name / "gradle-9.0.0")],
                       check=True)
        shutil.copy2(hashed / "gradle-9.0.0-bin.zip.ok", dists / hashed.name / "gradle-9.0.0-bin.zip.ok")
    head = vh.work(rp, body, {"README.md": "tiny\n"})
    vh.cont(rp, body, timeout=900)
    final = _final(rp, body)
    rec = vh.receipt(rp, body)
    assert (final["sha"], final["result"]) == (head, "green"), json.dumps(rec, indent=1)[-4000:]
    assert rec["toolchain_probe"]["result"] == "ok"
    assert vh.gate_of(rec, "test")["exit_code"] == 0
