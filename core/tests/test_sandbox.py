from __future__ import annotations

import json
import subprocess
from pathlib import Path

import pytest

from sandbox_helpers import (
    Layout,
    append_op,
    base_env,
    installed_layout,
    kernel_landlock_abi,
    list_op,
    mkdir_op,
    read_op,
    run_ops,
    sandbox_exec,
    shell,
    snapshot,
    truncate_op,
    write_op,
)

@pytest.fixture
def layout(af_bin: Path, tmp_path: Path) -> Layout:
    return installed_layout(af_bin, tmp_path)


def test_sandbox_probe_reports_landlock_abi_and_launchable_profiles(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9(v2.10.2)·§20.2 PR 8: ABI probe(≥3)가 커널 ABI를 그대로 보고하고 backend가 있으면 두 profile이 launchable, scope는 ABI ≥ 6일 때만 true.

    The probe writes nothing and its ABI equals the kernel's answer to
    ``landlock_create_ruleset(NULL, 0, VERSION)``; this host is required to
    have the backend (a missing backend fails the guard, it never skips).
    ``scope: false`` is a display only, never a refusal.
    """
    before = snapshot(layout.root)
    result = subprocess.run(
        [str(af_bin), "sandbox", "probe"],
        cwd=layout.root,
        env=base_env(layout),
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert result.returncode == 0, result.stderr
    probe = json.loads(result.stdout)
    kernel = kernel_landlock_abi()
    assert kernel >= 3, "the guard host must provide Landlock ABI >= 3"
    assert probe == {
        "abi": kernel,
        "backend": "landlock",
        "launchable_profiles": ["reviewer", "verify"],
        "required_abi": 3,
        "scope": kernel >= 6,
    }
    assert snapshot(layout.root) == before


def test_landlock_profile_is_allow_list_and_denies_outside_paths(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9(G-P8·r2 G6)·§20.2 PR 8: 두 profile은 allow-list이고 열거 밖 경로를 거부한다.

    verify: reads only the enumerated system set plus checkout, run cache and
    scratch, and writes only checkout, cache and scratch. reviewer (#111 P1):
    reads the same enumerated system set plus the reviewed checkout, and
    writes only scratch and the provider state home; the reviewed checkout is
    read-only. Denials are checked on disk, not only by exit code.

    The reviewer half used to pin ``read outside`` and ``list root`` as
    allowed (the reviewer read ``/``). #111 P1 changed the contract: a
    reviewer reads only what it is handed, so both are now denials, and the
    unenumerated ``/etc`` entry and ``/etc`` listing are denied as for verify.
    """
    for directory in (layout.checkout, layout.cache, layout.scratch, layout.provider_state, layout.outside):
        (directory / "fixture-file").write_text("fixture-original", "utf-8")
    before_outside = snapshot(layout.outside)

    verify_ops = {
        "read checkout": (read_op(layout.checkout / "fixture-file"), True),
        "write checkout": (write_op(layout.checkout / "fixture-new"), True),
        "write cache": (write_op(layout.cache / "fixture-new"), True),
        "write scratch": (append_op(layout.scratch / "fixture-file"), True),
        "mkdir scratch": (mkdir_op(layout.scratch / "fixture-dir"), True),
        "read system binary": (read_op(Path("/bin/sh")), True),
        "read enumerated etc entry": (read_op(Path("/etc/passwd")), True),
        "read dev null": (read_op(Path("/dev/null")), True),
        "list etc": (list_op(Path("/etc")), False),
        "read etc entry outside the enumeration": (read_op(Path("/etc/hostname")), False),
        "list root": (list_op(Path("/")), False),
        "read outside": (read_op(layout.outside / "fixture-file"), False),
        "list outside": (list_op(layout.outside), False),
        "write outside": (append_op(layout.outside / "fixture-file"), False),
        "truncate outside": (truncate_op(layout.outside / "fixture-file"), False),
        "create outside": (write_op(layout.outside / "fixture-new"), False),
        "read provider state": (read_op(layout.provider_state / "fixture-file"), False),
        "write home": (write_op(layout.home / "fixture-new"), False),
    }
    verdicts = run_ops(af_bin, "verify", layout, [op for op, _ in verify_ops.values()])
    assert dict(zip(verify_ops, verdicts)) == {name: want for name, (_, want) in verify_ops.items()}

    reviewer_ops = {
        "read checkout": (read_op(layout.checkout / "fixture-file"), True),
        "read system binary": (read_op(Path("/bin/sh")), True),
        "read enumerated etc entry": (read_op(Path("/etc/passwd")), True),
        "read dev null": (read_op(Path("/dev/null")), True),
        "read outside": (read_op(layout.outside / "fixture-file"), False),
        "list outside": (list_op(layout.outside), False),
        "list root": (list_op(Path("/")), False),
        "list etc": (list_op(Path("/etc")), False),
        "read etc entry outside the enumeration": (read_op(Path("/etc/hostname")), False),
        "read cache": (read_op(layout.cache / "fixture-file"), False),
        "write scratch": (append_op(layout.scratch / "fixture-file"), True),
        "write provider state": (write_op(layout.provider_state / "fixture-new"), True),
        "write checkout": (append_op(layout.checkout / "fixture-file"), False),
        "truncate checkout": (truncate_op(layout.checkout / "fixture-file"), False),
        "create in checkout": (write_op(layout.checkout / "fixture-reviewer-new"), False),
        "write cache": (write_op(layout.cache / "fixture-reviewer-new"), False),
        "write outside": (append_op(layout.outside / "fixture-file"), False),
        "truncate outside": (truncate_op(layout.outside / "fixture-file"), False),
        "write home": (write_op(layout.home / "fixture-new"), False),
        "mkdir outside": (mkdir_op(layout.outside / "fixture-dir"), False),
    }
    verdicts = run_ops(af_bin, "reviewer", layout, [op for op, _ in reviewer_ops.values()])
    assert dict(zip(reviewer_ops, verdicts)) == {name: want for name, (_, want) in reviewer_ops.items()}

    assert snapshot(layout.outside) == before_outside
    assert (layout.checkout / "fixture-file").read_text("utf-8") == "fixture-original"
    assert not (layout.checkout / "fixture-reviewer-new").exists()
    assert not (layout.home / "fixture-new").exists()
    assert (layout.scratch / "fixture-file").read_text("utf-8") == "fixture-originalfixture-appendedfixture-appended"
    assert (layout.provider_state / "fixture-new").read_text("utf-8") == "fixture-written"


def test_sandboxed_process_runs_with_no_new_privs(af_bin: Path, layout: Layout):
    """원장 해당 없음 — 설계 §9: `pre_exec`에서 `PR_SET_NO_NEW_PRIVS`를 건 뒤 Landlock을 적용한다(두 profile)."""
    for profile in ("verify", "reviewer"):
        outcome = sandbox_exec(af_bin, profile, layout, ["/bin/cat", "/proc/self/status"])
        assert outcome["exit_code"] == 0, outcome
        fields = dict(line.split(":", 1) for line in outcome["stdout"].splitlines() if ":" in line)
        assert fields["NoNewPrivs"].strip() == "1", profile


def test_verify_cannot_read_credential_canaries_outside_the_enumerated_set(af_bin: Path, layout: Layout, tmp_path: Path):
    """원장 해당 없음 — 설계 §9 G-P8(v2.10 high 4): verify profile은 열거 밖의 자격증명 canary를 읽을 수 없다(PR 8 profile 단위; PR 10이 verify 경로로 재사용).

    Canaries sit in ``$HOME/.ssh``, ``$HOME/.config/gh``, the runtime root
    ledger, another checkout, an unenumerated temporary root and a sibling of
    the pinned toolchain directory. Each is readable outside the sandbox and
    none of its bytes reaches the sandboxed process's output; the pinned
    toolchain directory itself stays readable.
    """
    toolchain_root = (tmp_path / "fixture-opt").resolve()
    pinned = toolchain_root / "fixture-tool-pinned"
    sibling = toolchain_root / "fixture-tool-other"
    pinned.mkdir(parents=True)
    sibling.mkdir(parents=True)
    (pinned / "fixture-tool").write_text("fixture-pinned-tool\n", "utf-8")

    canaries = {
        "ssh": layout.home / ".ssh" / "id_fixture",
        "gh": layout.home / ".config" / "gh" / "hosts.yml",
        "home": layout.home / "fixture-credentials",
        "runtime_ledger": layout.runtime_root / "runs" / "fixture-run" / "ledger.jsonl",
        "other_checkout": layout.other_checkout / "fixture-secret.txt",
        "outside_root": layout.outside / "fixture-canary",
        "toolchain_sibling": sibling / "fixture-canary",
        "provider_state": layout.provider_state / "fixture-canary",
    }
    tokens = {}
    for name, path in canaries.items():
        path.parent.mkdir(parents=True, exist_ok=True)
        token = f"fixture-canary-{name}-0f3a"
        path.write_text(token, "utf-8")
        tokens[name] = token
        assert path.read_text("utf-8") == token

    script = "\n".join(
        [f"cat -- '{path}' 2>/dev/null; echo \"rc={name}:$?\"" for name, path in canaries.items()]
        + [
            f"cat -- '{pinned / 'fixture-tool'}'; echo \"rc=pinned:$?\"",
            "cat -- /etc/shadow >/dev/null 2>&1; echo \"rc=shadow:$?\"",
            "ls -- /root >/dev/null 2>&1; echo \"rc=root:$?\"",
            "ls -- /home >/dev/null 2>&1; echo \"rc=home_root:$?\"",
            "ls -- /opt >/dev/null 2>&1; echo \"rc=opt:$?\"",
            "ls -- /srv >/dev/null 2>&1; echo \"rc=srv:$?\"",
        ]
    )
    outcome = shell(af_bin, "verify", layout, script, toolchain_dirs=(pinned,))
    assert outcome["exit_code"] == 0, outcome
    codes = dict(line[3:].split(":", 1) for line in outcome["stdout"].splitlines() if line.startswith("rc="))
    for name in [*canaries, "shadow", "root", "home_root", "opt", "srv"]:
        assert codes[name] != "0", name
    assert codes["pinned"] == "0"
    assert "fixture-pinned-tool" in outcome["stdout"]
    for token in tokens.values():
        assert token not in outcome["stdout"]
        assert token not in outcome["stderr"]
