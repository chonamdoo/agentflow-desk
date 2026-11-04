#!/usr/bin/env python3
"""Verify and unpack the retained evidence into a fresh review directory."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import zipfile


def verified_files(blob, expected_hash, manifest_name):
    assert hashlib.sha256(blob.read_bytes()).hexdigest() == expected_hash, "archive hash mismatch"
    with zipfile.ZipFile(blob) as archive:
        assert archive.testzip() is None, "archive CRC mismatch"
        manifest = json.loads(archive.read(manifest_name))
        expected = {r["path"] for r in manifest["files"]} | {manifest_name}
        assert len(archive.namelist()) == len(expected), "duplicate archive entries"
        assert set(archive.namelist()) == expected, "unexpected archive entries"
        for name in expected:
            path = PurePosixPath(name)
            assert not path.is_absolute() and ".." not in path.parts, "unsafe archive path"
        for row in manifest["files"]:
            data = archive.read(row["path"])
            assert len(data) == row["bytes"] and hashlib.sha256(data).hexdigest() == row["sha256"], row["path"]
        return manifest["source_sha"], {name: archive.read(name) for name in expected}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    publication = json.loads((root / "publication.json").read_text())
    bundles = [{"archive": "evidence.zip", "archive_sha256": publication["archive_sha256"],
                "manifest": "evidence-manifest.json"}, *publication.get("supplements", [])]
    files = {}
    for bundle in bundles:
        source_sha, contents = verified_files(root / bundle["archive"], bundle["archive_sha256"], bundle["manifest"])
        assert source_sha == publication["source_sha"], "different product source SHA"
        assert not files.keys() & contents.keys(), "supplement overwrites original evidence"
        files.update(contents)
    args.out.mkdir(parents=True, exist_ok=False)
    for name, data in sorted(files.items()):
        target = args.out / name
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
    print(json.dumps({"output": str(args.out.resolve()), "verified_files": len(files),
                      "archives": len(bundles), "source_sha": publication["source_sha"]}))


if __name__ == "__main__":
    main()
