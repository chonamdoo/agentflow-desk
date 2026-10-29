"""Encode and decode the on-disk format (see docs/FORMAT.md)."""

from __future__ import annotations

import json
from typing import Any

from kvsnap.errors import CorruptFileError, UnsupportedVersionError

FORMAT_VERSION = 2


def encode(state: dict[str, Any]) -> bytes:
    """A store state (`Store.export_state()`) -> file bytes of FORMAT_VERSION."""
    document = {"version": FORMAT_VERSION, "seq": state["seq"], "data": state["data"]}
    return (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode("utf-8")


def _decode_v1(document: dict[str, Any]) -> dict[str, Any]:
    return {"seq": 0, "data": {k: [v, None] for k, v in document.items()}}


def _decode_v2(document: dict[str, Any]) -> dict[str, Any]:
    if not isinstance(document.get("data"), dict) or not isinstance(document.get("seq"), int):
        raise CorruptFileError("version 2 file without integer 'seq' and object 'data'")
    data = {}
    for key, pair in document["data"].items():
        if not isinstance(pair, list) or len(pair) != 2:
            raise CorruptFileError(f"bad entry for {key!r}")
        data[key] = [pair[0], pair[1]]
    return {"seq": document["seq"], "data": data}


DECODERS = {1: _decode_v1, 2: _decode_v2}


def decode(raw: bytes) -> dict[str, Any]:
    """File bytes of any supported version -> a store state."""
    document = json.loads(raw.decode("utf-8"))
    if not isinstance(document, dict):
        raise CorruptFileError("top level is not a JSON object")
    version = document.get("version", 1) if "data" in document or "version" in document else 1
    decoder = DECODERS.get(version)
    if decoder is None:
        raise UnsupportedVersionError(f"format version {version!r} is not supported")
    return decoder(document)
