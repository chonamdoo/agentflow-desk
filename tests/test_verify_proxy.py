"""T13: explicit proxy env, fail-closed validation and bounded JVM translation."""
from __future__ import annotations

import json
import os
from pathlib import Path

import pytest
import start_helpers as sh
import verify_helpers as vh
from test_verify_jvm import fake_jdk
from test_verify_network import PROBE, _needs_isolation, _net

GOOD = {"HTTPS_PROXY": "http://proxy.example:3128", "NO_PROXY": "localhost,.example.org"}
PASS = vh.gate_script("junit([('test_proxy', 'passed')])")


def test_valid_proxy_reaches_the_child_but_plain_values_are_not_receipted(af_bin: Path, tmp_path: Path):
    script = vh.gate_script("""
import os
ok = os.environ.get('HTTPS_PROXY') == 'http://proxy.example:3128' and os.environ.get('https_proxy') == os.environ.get('HTTPS_PROXY')
ok = ok and os.environ.get('NO_PROXY') == 'localhost,.example.org'
print('proxy=' + os.environ.get('HTTPS_PROXY', '<missing>'))
print('bypass=' + os.environ.get('NO_PROXY', '<missing>'))
junit([('test_proxy', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": script},
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"work.txt": "work\n"})
    vh.cont(rp, body, extra_env=GOOD)
    assert vh.results(rp, body)[-1]["payload"]["result"] == "green"
    raw = json.dumps(vh.receipt(rp, body))
    assert all(value not in raw for value in GOOD.values())
    assert '<proxy>' in raw


@pytest.mark.parametrize("settings", [
    {"HTTPS_PROXY": "http://user:password@proxy.example:3128"},
    {"HTTPS_PROXY": "http://proxy.example:3128?token=credential"},
    {"HTTPS_PROXY": "http://proxy.example:3128#route"},
    {"HTTPS_PROXY": "http://proxy.example:99999"},
    {"HTTP_PROXY": "http://one:80", "http_proxy": "http://two:80"},
    {"ALL_PROXY": "socks5://proxy.example:1080"},
    {"NO_PROXY": "host/path"},
    {"NO_PROXY": "*,internal"},
], ids=["credentials", "query", "fragment", "port", "case-conflict", "unsupported", "invalid-bypass", "mixed-wildcard"])
def test_invalid_proxy_is_nonconsuming_and_never_uses_direct_network(af_bin: Path, tmp_path: Path, settings: dict):
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": PASS},
                        judge_inputs=["gate.py"])
    vh.work(rp, body, {"work.txt": "work\n"})
    before = len(sh.of_type(rp, body['run'], 'attempt.reserved'))
    stopped = vh.cont(rp, body, extra_env=settings)
    assert vh.decision(stopped) == {"decision": "blocked", "reason": "gate_unavailable"}
    assert len(sh.of_type(rp, body['run'], 'attempt.reserved')) == before
    receipt = vh.receipt(rp, body)
    assert receipt['result'] == 'unavailable'
    assert receipt['provisioning']['result'] == 'failed'
    assert receipt['provisioning']['detail'].startswith('proxy_')
    assert not receipt['gates']
    captured = stopped.stdout + stopped.stderr + json.dumps(receipt) + sh.ledger_path(rp, body['run']).read_text()
    assert all(value not in captured for value in settings.values())
    vh.cont(rp, body)
    assert vh.results(rp, body)[-1]['payload']['result'] == 'green'
    assert len(sh.of_type(rp, body['run'], 'attempt.reserved')) == before


def test_jvm_uses_only_generated_http_connect_options(af_bin: Path, tmp_path: Path):
    jdk = fake_jdk(tmp_path / 'jdk')
    script = vh.gate_script("""
import os
options = os.environ.get('JAVA_TOOL_OPTIONS', '')
ok = '-Dhttps.proxyHost=proxy.example' in options and '-Dhttps.proxyPort=3128' in options
ok = ok and '-Dhttp.nonProxyHosts=localhost|*.localhost|example.org|*.example.org' in options
ok = ok and '-Djava.io.tmpdir=' in options and '-javaagent:' not in options and 'GRADLE_OPTS' not in os.environ
print('generated=' + options)
junit([('test_proxy', 'passed' if ok else 'failed')])
raise SystemExit(0 if ok else 1)
""")
    rp, body = vh.setup(af_bin, tmp_path / 'run', [vh.gate('test', ['python3', 'gate.py'])], files={'gate.py': script}, gradle={}, install_args=('--toolchain', f'java={jdk}'), judge_inputs=['gate.py'])
    vh.work(rp, body, {'work.txt': 'work\n'})
    vh.cont(rp, body, extra_env={**GOOD, 'JAVA_TOOL_OPTIONS': '-javaagent:/unsafe', 'GRADLE_OPTS': '-javaagent:/unsafe'})
    assert vh.results(rp, body)[-1]['payload']['result'] == 'green'
    receipt = json.dumps(vh.receipt(rp, body))
    assert '-javaagent:' not in receipt and '-Dhttps.proxyHost=proxy.example' not in receipt


@pytest.mark.parametrize('settings,detail', [
    ({'HTTPS_PROXY': 'https://proxy.example:443'}, 'proxy_jvm_tls_transport_unsupported'),
    ({**GOOD, 'NO_PROXY': '10.0.0.0/8'}, 'proxy_jvm_bypass_unsupported'),
    # curl ignores a bracketed IPv6 token; the JVM would bypass it (D3 P2, crates/af-evidence/tests/proxy_props.rs).
    ({**GOOD, 'NO_PROXY': 'localhost,[::1]'}, 'proxy_jvm_bypass_unsupported'),
])
def test_unsupported_jvm_proxy_is_environment_unavailable(af_bin: Path, tmp_path: Path, settings: dict, detail: str):
    jdk = fake_jdk(tmp_path / 'jdk')
    rp, body = vh.setup(af_bin, tmp_path / 'run', [vh.gate('test', ['python3', 'gate.py'])], files={'gate.py': PASS}, gradle={}, install_args=('--toolchain', f'java={jdk}'), judge_inputs=['gate.py'])
    vh.work(rp, body, {'work.txt': 'work\n'})
    stopped = vh.cont(rp, body, extra_env=settings)
    assert vh.decision(stopped) == {'decision': 'blocked', 'reason': 'gate_unavailable'}
    receipt = vh.receipt(rp, body)
    assert receipt['result'] == 'unavailable' and receipt['provisioning']['detail'] == detail
    assert not receipt['gates']
    assert all(value not in json.dumps(receipt) for value in settings.values())


def test_proxy_forwarding_preserves_the_pinned_network_boundary(af_bin: Path, tmp_path: Path):
    _needs_isolation()
    script = PROBE.replace("import json, os, socket", "import json, os, socket\nassert os.environ.get('HTTPS_PROXY') == 'http://proxy.example:3128'")
    gates = [vh.gate('isolated', ['python3', 'probe.py'], network='none'),
             vh.gate('online', ['python3', 'probe.py'], network='required')]
    rp, body = vh.setup(af_bin, tmp_path, gates, files={'probe.py': script}, judge_inputs=['probe.py'])
    pinned = sh.one(rp, body['run'], 'run.created')
    assert pinned['verify_network'] == 'none_enforced'
    vh.work(rp, body, {'work.txt': 'work\n'})
    vh.cont(rp, body, extra_env=GOOD)
    assert vh.results(rp, body)[-1]['payload']['result'] == 'green'
    receipt = vh.receipt(rp, body)
    isolated = vh.gate_of(receipt, 'isolated')
    online = vh.gate_of(receipt, 'online')
    assert isolated['network'] == 'none' and isolated['network_effective'] == 'none_enforced'
    assert _net(isolated)['ns'] != os.readlink('/proc/self/ns/net')
    assert _net(isolated)['ifaces'] == ['lo'] and _net(isolated)['loopback'] is True
    assert online['network'] == 'required' and online['network_effective'] == 'inherit'
    assert _net(online)['ns'] == os.readlink('/proc/self/ns/net')
    assert sh.one(rp, body['run'], 'run.created') == pinned


@pytest.mark.parametrize('key,value', [
    ('HTTPS_PROXY', 'http://user:pw\udcff@proxy.example'),
    ('AF_UNRELATED', 'unrelated\udcff'),
], ids=['non-utf8-proxy', 'non-utf8-unrelated'])
def test_non_utf8_environment_never_aborts_or_leaks_values(af_bin: Path, tmp_path: Path, key: str, value: str):
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate('test', ['python3', 'gate.py'])], files={'gate.py': PASS}, judge_inputs=['gate.py'])
    vh.work(rp, body, {'work.txt': 'work\n'})
    before = len(sh.of_type(rp, body['run'], 'attempt.reserved'))
    stopped = vh.cont(rp, body, extra_env={key: value})
    assert stopped.returncode in (0, 2), 'verify aborted instead of reporting its environment'
    if key == 'HTTPS_PROXY':
        assert vh.decision(stopped) == {'decision': 'blocked', 'reason': 'gate_unavailable'}
        receipt = vh.receipt(rp, body)
        assert receipt['provisioning']['detail'].startswith('proxy_') and not receipt['gates']
        raw = stopped.stdout + stopped.stderr + json.dumps(receipt) + sh.ledger_path(rp, body['run']).read_text()
        assert 'pw' not in raw and 'proxy.example' not in raw
        assert len(sh.of_type(rp, body['run'], 'attempt.reserved')) == before
        vh.cont(rp, body)
    assert vh.results(rp, body)[-1]['payload']['result'] == 'green'


def test_proxy_diagnostic_scrub_does_not_corrupt_package_self_import(af_bin: Path, tmp_path: Path):
    script = vh.gate_script("""
import os
print(os.getcwd() + '/fixturepkg/__init__.py')
print('proxy=' + os.environ.get('HTTPS_PROXY', ''))
print('bypass=' + os.environ.get('NO_PROXY', ''))
junit([('test_proxy', 'passed')])
""")
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate('test', ['python3', 'gate.py'])],
                        files={'gate.py': script, 'fixturepkg/__init__.py': ''}, provision=['fixturepkg'],
                        judge_inputs=['gate.py'])
    vh.work(rp, body, {'work.txt': 'work\n'})
    settings = {'HTTPS_PROXY': 'http://proxy.example:3128', 'NO_PROXY': '.local',
                'XDG_STATE_HOME': str(tmp_path / '.local' / 'state')}
    vh.cont(rp, body, extra_env=settings)
    receipt = vh.receipt(rp, body)
    assert receipt['result'] == 'green', receipt
    raw = json.dumps(receipt)
    assert 'http://proxy.example:3128' not in raw and str(tmp_path) not in raw
    stdout = vh.gate_of(receipt, 'test')['stdout']
    assert stdout.splitlines()[0] == 'fixturepkg/__init__.py' and 'bypass=<proxy>' in stdout


PROXY_PREFETCH_GRADLEW = r"""#!/bin/sh
home="$GRADLE_USER_HOME"
if [ -f WORK-ONLY.txt ]; then
  test "$(cat "$home/base-version")" = base || exit 4
  test "$(cat "$home/proxy-options")" = ok || exit 5
  echo "prefetch-count=$(cat "$home/prefetch-count")"
  echo "prefetch-base=$(cat "$home/base-version")"
  exit 0
fi
n=$(cat "$home/prefetch-count" 2>/dev/null || echo 0)
echo $((n + 1)) > "$home/prefetch-count"
cat VERSION > "$home/base-version"
case "$JAVA_TOOL_OPTIONS" in *-javaagent:*) echo bad > "$home/proxy-options"; exit 6 ;; esac
case "$HTTPS_PROXY" in
  '') echo ok > "$home/proxy-options" ;;
  http://proxy.example:3128) case "$JAVA_TOOL_OPTIONS" in *-Dhttps.proxyHost=proxy.example*-Dhttps.proxyPort=3128*) echo ok > "$home/proxy-options" ;; *) echo bad > "$home/proxy-options" ;; esac ;;
  http://proxy.example:3129) case "$JAVA_TOOL_OPTIONS" in *-Dhttps.proxyHost=proxy.example*-Dhttps.proxyPort=3129*) echo ok > "$home/proxy-options" ;; *) echo bad > "$home/proxy-options" ;; esac ;;
  *) echo bad > "$home/proxy-options" ;;
esac
exit 3
"""


def test_same_run_prefetch_retries_only_the_base_when_proxy_configuration_changes(af_bin: Path, tmp_path: Path):
    jdk = fake_jdk(tmp_path / 'jdk')
    rp = sh.setup(af_bin, tmp_path, files={'VERSION': 'base\n', 'gradlew': PROXY_PREFETCH_GRADLEW},
                  install_args=('--toolchain', f'java={jdk}'))
    (rp.leader / 'gradlew').chmod(0o755)
    sh.commit_all(rp, 'trusted base prefetch fixture')
    sh.write(rp.leader / '.agent-flow' / 'profiles' / f'{vh.PROFILE}.yaml',
             vh.profile_yaml([vh.gate('build', ['./gradlew', 'assembleDebug'])], gradle={'prefetch': True}))
    body, _ = sh.ok_start(rp, '--profile', vh.PROFILE, '--spec', str(sh.spec_file(rp)))
    sh.to_work(rp, body['run'], ws=sh.ws_of(body))
    base = sh.one(rp, body['run'], 'run.created')['integration_base_oid']
    for n, (settings, state, count) in enumerate([
        ({}, 'ran', 1), (GOOD, 'ran', 2), (GOOD, 'cached', 2),
        ({**GOOD, 'HTTPS_PROXY': 'http://proxy.example:3129'}, 'ran', 3),
    ]):
        vh.work(rp, body, {'VERSION': 'target\n', 'WORK-ONLY.txt': str(n) + '\n'})
        vh.cont(rp, body, extra_env={**settings, 'JAVA_TOOL_OPTIONS': '-javaagent:/unsafe'})
        receipt = vh.receipt(rp, body)
        prefetch = receipt['provisioning']['gradle']['prefetch']
        assert prefetch['result'] == state and prefetch['base'] == base
        assert receipt['result'] == 'green', receipt
        stdout = vh.gate_of(receipt, 'build')['stdout']
        assert f'prefetch-count={count}' in stdout and 'prefetch-base=base' in stdout
        raw = json.dumps(receipt) + sh.ledger_path(rp, body['run']).read_text()
        assert all(value not in raw for value in GOOD.values()) and 'http://proxy.example:3129' not in raw


@pytest.mark.parametrize('domains,expected', [(12, 'green'), (90, 'unavailable')], ids=['bounded-options','oversized-options'])
def test_jvm_proxy_option_support_is_bounded_including_the_owned_tmpdir(af_bin: Path, tmp_path: Path, domains: int, expected: str):
    jdk = fake_jdk(tmp_path / 'jdk')
    rp, body = vh.setup(af_bin, tmp_path / 'run', [vh.gate('test', ['python3','gate.py'])], files={'gate.py': PASS},
                        gradle={}, install_args=('--toolchain',f'java={jdk}'), judge_inputs=['gate.py'])
    vh.work(rp, body, {'work.txt':'work\n'})
    settings = {**GOOD, 'NO_PROXY': ','.join(f'host-{i:03d}.example' for i in range(domains))}
    before = len(sh.of_type(rp, body['run'], 'attempt.reserved'))
    vh.cont(rp, body, extra_env=settings)
    receipt = vh.receipt(rp, body)
    assert receipt['result'] == expected, receipt
    if expected == 'unavailable':
        assert receipt['provisioning']['detail'] == 'proxy_jvm_options_unsupported' and not receipt['gates']
        assert len(sh.of_type(rp, body['run'], 'attempt.reserved')) == before


def test_lock_provisioner_observes_proxy_env_and_only_scrubbed_failure_is_receipted(af_bin: Path, tmp_path: Path):
    tool = tmp_path / 'toolchain' / 'uv'
    tool.parent.mkdir()
    tool.write_text("""#!/bin/sh
if [ "$1" = --version ]; then echo 'uv 0.99.0-fixture'; exit 0; fi
if [ "$HTTPS_PROXY" = http://proxy.example:3128 ] && [ "$https_proxy" = "$HTTPS_PROXY" ] && [ "$NO_PROXY" = localhost,.example.org ]; then
 echo 'PROVISION_PROXY_ENV_OBSERVED' >&2
fi
printf 'proxy=%s bypass=%s\\n' "$HTTPS_PROXY" "$NO_PROXY" >&2
exit 1
""")
    tool.chmod(0o755)
    files = {'pyproject.toml': '[project]\nname="proxy-fixture"\nversion="0.0.0"\n', 'uv.lock': 'version = 1\nrevision = 3\n', 'gate.py': PASS}
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate('test',['python3','gate.py'])], files=files,
                        install_args=('--toolchain',f'uv={tool}'), judge_inputs=['gate.py'])
    vh.work(rp, body, {'work.txt':'work\n'})
    before = len(sh.of_type(rp, body['run'], 'attempt.reserved'))
    stopped = vh.cont(rp, body, extra_env=GOOD)
    assert vh.decision(stopped) == {'decision':'blocked','reason':'gate_unavailable'}
    receipt = vh.receipt(rp, body)
    assert receipt['provisioning']['kind'] == 'uv_lock' and receipt['provisioning']['result'] == 'failed'
    detail = receipt['provisioning']['detail']
    assert 'PROVISION_PROXY_ENV_OBSERVED' in detail and '<proxy>' in detail
    assert all(value not in json.dumps(receipt) for value in GOOD.values())
    assert len(sh.of_type(rp, body['run'], 'attempt.reserved')) == before
