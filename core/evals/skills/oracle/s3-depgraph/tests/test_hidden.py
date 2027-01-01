"""Hidden behavioural tests of s3-depgraph (never placed in the worker checkout)."""

from pathlib import Path

import pytest

import depgraph
from depgraph import lockfile
from depgraph.cli import main
from depgraph.errors import DepgraphError, ResolutionError
from depgraph.index import PackageIndex
from depgraph.resolver import resolve, resolve_latest
from depgraph.spec import Spec
from depgraph.version import Version

EXAMPLE = Path("examples") / "index.json"


def V(text):
    return Version.parse(text)


def flat(resolution):
    return {name: str(version) for name, version in resolution.versions.items()}


def test_example_backtracks_over_http():
    r = resolve(PackageIndex.load(EXAMPLE), ["web>=2", "cli"])
    assert flat(r) == {"web": "2.1", "cli": "1.0", "http": "2.1", "tls": "2.0", "templates": "1.3", "markup": "1.1"}
    assert r.required_by["http"] == ("cli", "web")
    assert r.required_by["web"] == ("<root>",)
    assert r.required_by["markup"] == ("templates",)


def test_backtracks_into_an_older_root_choice():
    index = PackageIndex({
        "a": {"1.0": ["c"], "2.0": ["c<2"]},
        "b": {"1.0": ["c>=2"]},
        "c": {"1.0": [], "2.0": [], "2.5": []},
    })
    assert flat(resolve(index, ["a", "b"])) == {"a": "1.0", "b": "1.0", "c": "2.5"}


def test_prefers_newer_versions_of_earlier_packages():
    index = PackageIndex({"a": {"1.0": [], "2.0": []}, "b": {"1.0": [], "2.0": ["a==1.0"]}})
    assert flat(resolve(index, ["a", "b"])) == {"a": "2.0", "b": "1.0"}
    assert flat(resolve(index, ["b", "a"])) == {"a": "1.0", "b": "2.0"}


def test_deep_backtracking_and_unreached_packages():
    index = PackageIndex({
        "app": {"1.0": ["lib"], "2.0": ["lib>=3", "extra"]},
        "lib": {"1.0": ["core<2"], "2.0": ["core<2"], "3.0": ["core>=2"]},
        "core": {"1.0": [], "1.5": []},
        "extra": {"1.0": []},
    })
    assert flat(resolve(index, ["app"])) == {"app": "1.0", "lib": "2.0", "core": "1.5"}


def test_long_chain_is_fine():
    packages = {f"p{i}": {"1.0": [f"p{i + 1}"], "2.0": [f"p{i + 1}", "end<1"]} for i in range(150)}
    packages["p150"] = {"1.0": []}
    packages["end"] = {"1.0": []}
    r = resolve(PackageIndex(packages), ["p0"])
    assert len(r.versions) == 151 and r.versions["p0"] == V("1.0")


def test_unsatisfiable():
    index = PackageIndex({"x": {"1.0": [], "2.0": []}, "z": {"1.0": ["x<2"]}})
    with pytest.raises(ResolutionError) as info:
        resolve(index, ["x>=2", "z"])
    assert "x" in str(info.value) or "z" in str(info.value)


def test_resolve_latest_is_a_dict_of_the_backtracking_solution():
    index = PackageIndex.load(EXAMPLE)
    got = resolve_latest(index, ["web", "cli", "http<2.1"])
    assert isinstance(got, dict)
    assert {k: str(v) for k, v in got.items()} == flat(resolve(index, ["web", "cli", "http<2.1"]))
    assert str(got["web"]) == "2.0"


def test_resolution_is_exported():
    assert depgraph.Resolution is type(resolve(PackageIndex.load(EXAMPLE), ["cli"]))


@pytest.mark.parametrize(("spec", "inside", "outside"), [
    ("~=1.4", ["1.4", "1.4.9", "1.9", "1.10.0"], ["1.3.9", "2.0", "0.9"]),
    ("~=1.4.2", ["1.4.2", "1.4.10"], ["1.4.1", "1.5.0", "2.0"]),
    ("~=2.0,!=2.3", ["2.0", "2.9"], ["2.3", "3.0"]),
])
def test_compatible_release(spec, inside, outside):
    parsed = Spec.parse(spec)
    assert all(parsed.contains(V(v)) for v in inside)
    assert not any(parsed.contains(V(v)) for v in outside)


def test_compatible_release_needs_two_parts():
    with pytest.raises(DepgraphError):
        Spec.parse("~=1")


def test_compatible_release_in_requirements():
    index = PackageIndex({"a": {"1.0": ["b~=1.2"]}, "b": {"1.1": [], "1.2": [], "1.7": [], "2.0": []}})
    assert flat(resolve(index, ["a"]))["b"] == "1.7"


def test_lockfile_forms():
    index = PackageIndex.load(EXAMPLE)
    r = resolve(index, ["web>=2", "cli"])
    text = lockfile.dump(r)
    assert "http==2.1  # required by: cli, web" in text.splitlines()
    assert "web==2.1  # required by: <root>" in text.splitlines()
    assert {k: str(v) for k, v in lockfile.parse(text).items()} == flat(r)
    plain = lockfile.dump(dict(r.versions))
    assert "http==2.1" in plain.splitlines() and "required by" not in plain


def test_cli(capsys):
    assert main([str(EXAMPLE), "web>=2", "cli"]) == 0
    out = capsys.readouterr().out.splitlines()
    assert out[-1] == "web 2.1" and "http 2.1" in out
    assert main([str(EXAMPLE), "web>=2", "cli", "--lock"]) == 0
    assert "cli==1.0  # required by: <root>" in capsys.readouterr().out.splitlines()
    assert main([str(EXAMPLE), "web>=3"]) == 1
