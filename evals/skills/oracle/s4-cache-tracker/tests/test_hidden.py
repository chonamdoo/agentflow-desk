"""Hidden behavioural tests of s4-cache-tracker."""

import subprocess
import sys
from pathlib import Path

from buildcache.buildfile import parse_buildfile, to_graph
from buildcache.invalidate import stale_targets
from buildcache.scan import add_includes, resolve

ROOT = Path(__file__).resolve().parents[1]


def test_the_example():
    out = subprocess.run([sys.executable, "-m", "buildcache.cli", "examples/Buildfile", "examples/manifest.json", "examples"],
                         cwd=ROOT, capture_output=True, text=True, check=True).stdout
    assert out == "core.o\nlibcore.a\napp\n"


def test_resolve_is_relative_to_the_including_file():
    assert resolve("src/core/core.c", "util.h") == "src/core/util.h"
    assert resolve("src/main.c", "core/core.h") == "src/core/core.h"
    assert resolve("src/core/strings.c", "../core/core.h") == "src/core/core.h"
    assert resolve("main.c", "a.h") == "a.h"
    assert resolve("main.c", "../../outside.h") is None


def _project(files, buildfile):
    bf = parse_buildfile(buildfile)
    graph = to_graph(bf)
    headers = add_includes(graph, bf, files.get)
    return bf, graph, headers


BUILD = "bin: lib.a m.o\nm.o: m/main.c\nlib.a: a.o b.o\na.o: x/a.c\nb.o: x/y/b.c\nother: notes.txt\n"
FILES = {
    "m/main.c": '#include "../x/api.h"\n#include <stdio.h>\n',
    "x/a.c": '#include "api.h"\n#include "gen/missing.h"\n',
    "x/y/b.c": '  #  include "../deep/one.h"\n',
    "x/api.h": "int f(void);\n",
    "x/deep/one.h": '#include "two.h"\n',
    "x/deep/two.h": '#include "../api.h"\n',
    "notes.txt": "hi\n",
}


def test_headers_are_found_through_chains():
    _, _, headers = _project(FILES, BUILD)
    assert headers == ["x/api.h", "x/deep/one.h", "x/deep/two.h"]


def _stale(changed):
    bf, graph, _ = _project(FILES, BUILD)
    recorded = {p: "old" for p in FILES}
    current = dict(recorded, **{p: "new" for p in changed})
    return stale_targets(graph, bf.targets, recorded, current)


def test_deep_header_change_reaches_everything_above():
    assert _stale(["x/api.h"]) == ["m.o", "a.o", "b.o", "lib.a", "bin"]
    assert _stale(["x/deep/two.h"]) == ["b.o", "lib.a", "bin"]
    assert _stale(["x/deep/one.h", "m/main.c"]) == ["m.o", "b.o", "lib.a", "bin"]


def test_source_change_propagates_through_targets():
    assert _stale(["x/a.c"]) == ["a.o", "lib.a", "bin"]
    assert _stale(["notes.txt"]) == ["other"]
    assert _stale([]) == []


def test_removed_and_new_files_count_as_changed():
    bf, graph, _ = _project(FILES, BUILD)
    recorded = {p: "same" for p in FILES}
    current = {p: "same" for p in FILES if p != "x/api.h"}
    assert stale_targets(graph, bf.targets, recorded, current) == ["m.o", "a.o", "b.o", "lib.a", "bin"]
    assert stale_targets(graph, bf.targets, recorded, dict(current, **{"x/api.h": "same", "x/new.h": "n"})) == []


def test_long_chain():
    n = 300
    build = "".join(f"t{i}: t{i + 1}\n" for i in range(n)) + f"t{n}: src.c\n"
    bf = parse_buildfile(build)
    graph = to_graph(bf)
    out = stale_targets(graph, bf.targets, {"src.c": "a"}, {"src.c": "b"})
    assert len(out) == n + 1 and out[0] == f"t{n}" and out[-1] == "t0"
