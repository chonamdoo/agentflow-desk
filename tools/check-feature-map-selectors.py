#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
import re
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path

TOKEN_PATTERN = re.compile(
    r"`(testid|gpui-id|ios-id|android-tag|api):([^`\s]+)`"
)
ALL_KINDS = ("testid", "gpui-id", "ios-id", "android-tag", "api")
REQUIRED_NON_EMPTY_KINDS = ("testid", "gpui-id", "ios-id", "api")

WEB_TESTID_RE = re.compile(r'data-testid="([A-Za-z0-9_.:-]+)"')
GPUI_ID_RE = re.compile(r'\.id\("([A-Za-z0-9_.:-]+)"\)')
IOS_ID_RE = re.compile(r'accessibilityIdentifier\(\s*"([A-Za-z0-9_.:-]+)"\s*\)')
ANDROID_TAG_RE = re.compile(r'testTag\(\s*"([A-Za-z0-9_.:-]+)"\s*\)')

WAVE0_PATH_EQ_RE = re.compile(r'\bpath\s*==\s*"(/api/[A-Za-z0-9_./:-]+)"')
BATCH_PATH_EQ_RE = re.compile(r'\b(?:path|trimmed)\s*==\s*"(/[A-Za-z0-9_./-]+)"')
BATCH_PATH_CALL_RE = re.compile(
    r'\b(?:path|trimmed)\.(?:strip_prefix|starts_with)\(\s*"(/[A-Za-z0-9_./-]+)"\s*\)'
)
MATCH_METHOD_ROUTE_RE = re.compile(
    r'\(\s*&?Method::(?:GET|POST|PUT|PATCH|DELETE|HEAD)\s*,\s*"(/[A-Za-z0-9_./-]+)"\s*\)'
)
QA_SEGMENT_TUPLE_RE = re.compile(
    r'\(\s*&?Method::(?:GET|POST|PUT|PATCH|DELETE)\s*,\s*\[((?:\s*"[A-Za-z0-9_-]+"\s*,?)+)\]\s*\)'
)
QUOTED_SEGMENT_RE = re.compile(r'"([A-Za-z0-9_-]+)"')
CFG_TEST_MOD_RE = re.compile(r"#\[cfg\(test\)\]\s*(?:pub\s+)?mod\s+[A-Za-z0-9_]+\s*\{")


@dataclass(frozen=True)
class CitedToken:
    kind: str
    value: str
    line: int


def is_rust_test_file(rel_posix: str) -> bool:
    name = rel_posix.rsplit("/", 1)[-1]
    return (
        name == "tests.rs"
        or name.endswith("_tests.rs")
        or name.endswith("_test.rs")
        or "/tests/" in f"/{rel_posix}"
    )


def strip_rust_cfg_test(source: str) -> str:
    result_parts: list[str] = []
    pos = 0
    length = len(source)
    while pos < length:
        match = CFG_TEST_MOD_RE.search(source, pos)
        if match is None:
            result_parts.append(source[pos:])
            break
        result_parts.append(source[pos : match.start()])
        idx = match.end() - 1
        depth = 0
        in_str = False
        escaped = False
        while idx < length:
            ch = source[idx]
            if in_str:
                if escaped:
                    escaped = False
                elif ch == "\\":
                    escaped = True
                elif ch == '"':
                    in_str = False
            else:
                if ch == '"':
                    in_str = True
                elif ch == "{":
                    depth += 1
                elif ch == "}":
                    depth -= 1
                    if depth == 0:
                        idx += 1
                        break
            idx += 1
        pos = idx
    return "".join(result_parts)


def collect_web_testids(repo_root: Path) -> set[str]:
    web_root = repo_root / "app" / "apps" / "web" / "src"
    found: set[str] = set()
    if not web_root.is_dir():
        return found
    for path in sorted(web_root.rglob("*.tsx")):
        text = path.read_text(encoding="utf-8", errors="ignore")
        found.update(WEB_TESTID_RE.findall(text))
    return found


def collect_gpui_ids(repo_root: Path) -> set[str]:
    gpui_root = repo_root / "experiments" / "desk-gpui" / "crates" / "desk-gpui" / "src"
    found: set[str] = set()
    if not gpui_root.is_dir():
        return found
    for path in sorted(gpui_root.rglob("*.rs")):
        rel = path.relative_to(gpui_root).as_posix()
        if is_rust_test_file(rel):
            continue
        text = strip_rust_cfg_test(path.read_text(encoding="utf-8", errors="ignore"))
        found.update(GPUI_ID_RE.findall(text))
    return found


def collect_ios_ids(repo_root: Path) -> set[str]:
    ios_root = repo_root / "mobile" / "ios"
    found: set[str] = set()
    if not ios_root.is_dir():
        return found
    for path in sorted(ios_root.rglob("*.swift")):
        text = path.read_text(encoding="utf-8", errors="ignore")
        found.update(IOS_ID_RE.findall(text))
    return found


def collect_android_tags(repo_root: Path) -> set[str]:
    android_root = repo_root / "mobile" / "android"
    found: set[str] = set()
    if not android_root.is_dir():
        return found
    for path in sorted(android_root.rglob("*.kt")):
        text = path.read_text(encoding="utf-8", errors="ignore")
        found.update(ANDROID_TAG_RE.findall(text))
    return found


def is_http_dispatch_file(rel: str) -> bool:
    if is_rust_test_file(rel) or rel.startswith("bin/"):
        return False
    if rel in ("routes_wave0.rs", "skills_sync.rs", "qa_browser/routes.rs"):
        return True
    return rel.startswith(
        (
            "routes_batch1/",
            "routes_batch2/",
            "routes_batch3/",
            "routes_batch4/",
            "features/read_api/",
            "features/af_cli/",
            "features/realtime/",
        )
    )


def normalize_api_subpath(sub: str) -> str | None:
    cleaned = sub.rstrip("/")
    if not cleaned or cleaned == "/api" or cleaned.startswith("/api/"):
        return None
    return f"/api{cleaned}"


def collect_api_routes(repo_root: Path) -> set[str]:
    srv_root = repo_root / "server-rs" / "crates" / "af-desk-server" / "src"
    found: set[str] = set()
    if not srv_root.is_dir():
        return found

    for path in sorted(srv_root.rglob("*.rs")):
        rel = path.relative_to(srv_root).as_posix()
        if not is_http_dispatch_file(rel):
            continue
        prod = strip_rust_cfg_test(path.read_text(encoding="utf-8", errors="ignore"))

        if rel == "routes_wave0.rs":
            for match in WAVE0_PATH_EQ_RE.findall(prod):
                found.add(match.rstrip("/"))
            continue

        if rel == "skills_sync.rs" and 'strip_prefix("/skills/sync")' in prod:
            for sub in MATCH_METHOD_ROUTE_RE.findall(prod):
                found.add(f"/api/skills/sync{sub.rstrip('/')}")
            continue

        if rel == "qa_browser/routes.rs" and 'strip_prefix("/api/qa/")' in prod:
            for seg_block in QA_SEGMENT_TUPLE_RE.findall(prod):
                segs = QUOTED_SEGMENT_RE.findall(seg_block)
                if segs:
                    found.add("/api/qa/" + "/".join(segs))
            continue

        if rel.startswith(
            (
                "routes_batch1/",
                "routes_batch2/",
                "routes_batch3/",
                "features/read_api/",
                "features/af_cli/",
            )
        ):
            for sub in BATCH_PATH_EQ_RE.findall(prod):
                route = normalize_api_subpath(sub)
                if route is not None:
                    found.add(route)
            for sub in BATCH_PATH_CALL_RE.findall(prod):
                route = normalize_api_subpath(sub)
                if route is not None:
                    found.add(route)

        if rel == "routes_batch3/bots_platform.rs":
            for sub in MATCH_METHOD_ROUTE_RE.findall(prod):
                if not sub.startswith("/api/"):
                    found.add(f"/api/bots{sub.rstrip('/')}")
            if 'sub == "/rooms"' in prod:
                found.add("/api/rooms")
                found.add("/api/bots/rooms")

    return found


def parse_cited_tokens(feature_map_path: Path) -> list[CitedToken]:
    tokens: list[CitedToken] = []
    text = feature_map_path.read_text(encoding="utf-8")
    for line_no, line in enumerate(text.splitlines(), start=1):
        for kind, value in TOKEN_PATTERN.findall(line):
            tokens.append(CitedToken(kind=kind, value=value, line=line_no))
    return tokens


def verify_feature_map(repo_root: Path, feature_map_path: Path) -> dict[str, object]:
    if not feature_map_path.is_file():
        return {
            "ok": False,
            "error": f"Feature map not found: {feature_map_path}",
            "counts": {},
            "missing": [],
        }

    cited = parse_cited_tokens(feature_map_path)
    live_sets: dict[str, set[str]] = {
        "testid": collect_web_testids(repo_root),
        "gpui-id": collect_gpui_ids(repo_root),
        "ios-id": collect_ios_ids(repo_root),
        "android-tag": collect_android_tags(repo_root),
        "api": collect_api_routes(repo_root),
    }

    unique_by_kind: dict[str, set[str]] = {k: set() for k in ALL_KINDS}
    missing: list[dict[str, object]] = []
    seen_missing: set[tuple[str, str]] = set()

    for token in cited:
        unique_by_kind[token.kind].add(token.value)
        if token.value not in live_sets[token.kind]:
            key = (token.kind, token.value)
            if key not in seen_missing:
                seen_missing.add(key)
                missing.append(
                    {
                        "kind": token.kind,
                        "value": token.value,
                        "line": token.line,
                    }
                )

    empty_kinds = [k for k in REQUIRED_NON_EMPTY_KINDS if len(unique_by_kind[k]) == 0]
    counts = {k: len(unique_by_kind[k]) for k in ALL_KINDS}
    live_counts = {k: len(live_sets[k]) for k in ALL_KINDS}

    ok = len(missing) == 0 and len(empty_kinds) == 0
    return {
        "ok": ok,
        "featureMap": str(feature_map_path),
        "totalCitedOccurrences": len(cited),
        "uniqueCounts": counts,
        "liveCatalogCounts": live_counts,
        "emptyKinds": empty_kinds,
        "missing": missing,
    }


def run_self_test(repo_root: Path, feature_map_path: Path) -> int:
    clean_report = verify_feature_map(repo_root, feature_map_path)
    if not clean_report["ok"]:
        sys.stderr.write(
            f"self-test failed: clean feature map did not pass: {json.dumps(clean_report)}\n"
        )
        return 1

    original = feature_map_path.read_text(encoding="utf-8")
    synthetic_probes = (
        ("testid", "nonexistent-drift-testid-sentinel"),
        ("gpui-id", "nonexistent-drift-gpui-sentinel"),
        ("ios-id", "nonexistent-drift-ios-sentinel"),
        ("android-tag", "nonexistent-drift-android-sentinel"),
        ("api", "/api/nonexistent-drift-route-sentinel"),
        ("api", "/api/dry-run"),
        ("api", "/api/api"),
    )
    with tempfile.TemporaryDirectory(prefix="af-feature-map-selftest-") as tmp:
        for idx, (kind, value) in enumerate(synthetic_probes):
            probe_path = Path(tmp) / f"probe-{idx}-{kind}.md"
            probe_path.write_text(
                f"{original}\n\nProbe: `{kind}:{value}`\n",
                encoding="utf-8",
            )
            probe_report = verify_feature_map(repo_root, probe_path)
            if probe_report["ok"]:
                sys.stderr.write(
                    f"self-test failed: synthetic missing {kind}:{value} was not rejected\n"
                )
                return 1
            missing_items = probe_report["missing"]
            assert isinstance(missing_items, list)
            matched = any(
                item["kind"] == kind and item["value"] == value
                for item in missing_items
                if isinstance(item, dict)
            )
            if not matched:
                sys.stderr.write(
                    f"self-test failed: expected {kind}:{value} in missing list\n"
                )
                return 1

    sys.stdout.write(
        f"PASS: check-feature-map-selectors self-test verified clean map and {len(synthetic_probes)}/{len(synthetic_probes)} disable-to-fail drift probes.\n"
    )
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description="Static selector and route integrity checker for docs/qa/desk-feature-map.md"
    )
    parser.add_argument(
        "--repo-root",
        default=".",
        help="Repository root directory (default: .)",
    )
    parser.add_argument(
        "--feature-map",
        default="docs/qa/desk-feature-map.md",
        help="Relative or absolute path to Desk Feature Map markdown",
    )
    parser.add_argument(
        "--format",
        choices=("text", "json"),
        default="text",
        help="Output format",
    )
    parser.add_argument(
        "--self-test",
        action="store_true",
        help="Run built-in disable-to-fail drift self-tests",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    repo_root = Path(args.repo_root).resolve()
    fm_arg = Path(args.feature_map)
    feature_map_path = fm_arg if fm_arg.is_absolute() else (repo_root / fm_arg)

    if args.self_test:
        return run_self_test(repo_root, feature_map_path)

    report = verify_feature_map(repo_root, feature_map_path)
    if args.format == "json":
        sys.stdout.write(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    else:
        counts = report.get("uniqueCounts", {})
        if report["ok"]:
            sys.stdout.write(
                "PASS: Desk Feature Map selectors verified "
                f"(testid={counts.get('testid', 0)}, "
                f"gpui-id={counts.get('gpui-id', 0)}, "
                f"ios-id={counts.get('ios-id', 0)}, "
                f"android-tag={counts.get('android-tag', 0)}, "
                f"api={counts.get('api', 0)})\n"
            )
        else:
            sys.stderr.write("FAIL: Desk Feature Map selector integrity check failed\n")
            if report.get("error"):
                sys.stderr.write(f"  error: {report['error']}\n")
            for kind in report.get("emptyKinds", []):
                sys.stderr.write(f"  empty category: {kind}\n")
            for item in report.get("missing", []):
                sys.stderr.write(
                    f"  line {item['line']}: missing {item['kind']}:{item['value']}\n"
                )
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
