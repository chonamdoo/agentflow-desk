#!/usr/bin/env python3
"""Verify and unpack the retained evidence into a fresh review directory."""
import argparse
import hashlib
import json
from pathlib import Path, PurePosixPath
import zipfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--out", type=Path, required=True)
    args = parser.parse_args()
    root = Path(__file__).resolve().parent
    publication = json.loads((root / "publication.json").read_text())
    blob = root / "evidence.zip"
    assert hashlib.sha256(blob.read_bytes()).hexdigest() == publication["archive_sha256"], "archive hash mismatch"
    with zipfile.ZipFile(blob) as archive:
        assert archive.testzip() is None, "archive CRC mismatch"
        manifest = json.loads(archive.read("evidence-manifest.json"))
        expected = {r["path"] for r in manifest["files"]} | {"evidence-manifest.json"}
        assert set(archive.namelist()) == expected, "unexpected archive entries"
        for row in manifest["files"]:
            path = PurePosixPath(row["path"])
            assert not path.is_absolute() and ".." not in path.parts, "unsafe archive path"
            data = archive.read(row["path"])
            assert len(data) == row["bytes"] and hashlib.sha256(data).hexdigest() == row["sha256"], row["path"]
        args.out.mkdir(parents=True, exist_ok=False)
        for name in sorted(expected):
            target = args.out / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(archive.read(name))
    print(json.dumps({"output": str(args.out.resolve()), "verified_files": len(expected), "source_sha": manifest["source_sha"]}))


if __name__ == "__main__":
    main()
