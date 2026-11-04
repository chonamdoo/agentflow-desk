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
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": script})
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
], ids=["credentials", "query", "fragment", "port", "case-conflict", "unsupported", "invalid-bypass"])
def test_invalid_proxy_is_nonconsuming_and_never_uses_direct_network(af_bin: Path, tmp_path: Path, settings: dict):
    rp, body = vh.setup(af_bin, tmp_path, [vh.gate("test", ["python3", "gate.py"])], files={"gate.py": PASS})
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
    rp, body = vh.setup(af_bin, tmp_path / 'run', [vh.gate('test', ['python3', 'gate.py'])], files={'gate.py': script}, gradle={}, install_args=('--toolchain', f'java={jdk}'))
    vh.work(rp, body, {'work.txt': 'work\n'})
    vh.cont(rp, body, extra_env={**GOOD, 'JAVA_TOOL_OPTIONS': '-javaagent:/unsafe', 'GRADLE_OPTS': '-javaagent:/unsafe'})
    assert vh.results(rp, body)[-1]['payload']['result'] == 'green'
    receipt = json.dumps(vh.receipt(rp, body))
    assert '-javaagent:' not in receipt and '-Dhttps.proxyHost=proxy.example' not in receipt


@pytest.mark.parametrize('settings,detail', [
    ({'HTTPS_PROXY': 'https://proxy.example:443'}, 'proxy_jvm_tls_transport_unsupported'),
    ({**GOOD, 'NO_PROXY': '10.0.0.0/8'}, 'proxy_jvm_bypass_unsupported'),
])
def test_unsupported_jvm_proxy_is_environment_unavailable(af_bin: Path, tmp_path: Path, settings: dict, detail: str):
    jdk = fake_jdk(tmp_path / 'jdk')
    rp, body = vh.setup(af_bin, tmp_path / 'run', [vh.gate('test', ['python3', 'gate.py'])], files={'gate.py': PASS}, gradle={}, install_args=('--toolchain', f'java={jdk}'))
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
    rp, body = vh.setup(af_bin, tmp_path, gates, files={'probe.py': script})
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
