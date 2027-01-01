"""Encode and decode the on-disk format (see docs/FORMAT.md)."""

from __future__ import annotations

import hashlib
import json
from typing import Any

from kvsnap.errors import CorruptFileError, UnsupportedVersionError

FORMAT_VERSION = 3


def _canonical(obj: Any) -> bytes:
    return json.dumps(obj, sort_keys=True, separators=(",", ":")).encode("utf-8")


def _checksum(body: Any) -> str:
    return hashlib.sha256(_canonical(body)).hexdigest()


def encode(state: dict[str, Any]) -> bytes:
    """A store state (`Store.export_state()`) -> file bytes of FORMAT_VERSION."""
    body = {"seq": state["seq"], "data": state["data"], "snapshots": state.get("snapshots", [])}
    document = {"version": FORMAT_VERSION, "checksum": _checksum(body), "body": body}
    return _canonical(document) + b"\n"


def _decode_v1(document: dict[str, Any]) -> dict[str, Any]:
    return {"seq": 0, "data": {k: [v, None] for k, v in document.items()}, "snapshots": []}


def _decode_v2(document: dict[str, Any]) -> dict[str, Any]:
    if not isinstance(document.get("data"), dict) or not isinstance(document.get("seq"), int):
        raise CorruptFileError("file without integer 'seq' and object 'data'")
    data = {}
    for key, pair in document["data"].items():
        if not isinstance(pair, list) or len(pair) != 2:
            raise CorruptFileError(f"bad entry for {key!r}")
        data[key] = [pair[0], pair[1]]
    return {"seq": document["seq"], "data": data, "snapshots": []}


def _decode_snapshot(item: Any) -> dict[str, Any]:
    try:
        snap = {"id": item["id"], "seq": item["seq"], "taken_at": item["taken_at"], "data": item["data"]}
    except (KeyError, TypeError) as err:
        raise CorruptFileError(f"bad snapshot entry: {item!r}") from err
    if not isinstance(snap["id"], int) or not isinstance(snap["data"], dict):
        raise CorruptFileError(f"bad snapshot entry: {item!r}")
    return snap


def _decode_v3(document: dict[str, Any]) -> dict[str, Any]:
    body = document.get("body")
    if not isinstance(body, dict) or document.get("checksum") != _checksum(body):
        raise CorruptFileError("checksum mismatch")
    state = _decode_v2(body)
    if not isinstance(body.get("snapshots"), list):
        raise CorruptFileError("version 3 file without a 'snapshots' list")
    state["snapshots"] = [_decode_snapshot(item) for item in body["snapshots"]]
    return state


DECODERS = {1: _decode_v1, 2: _decode_v2, 3: _decode_v3}


def decode(raw: bytes) -> dict[str, Any]:
    """File bytes of any supported version -> a store state."""
    try:
        document = json.loads(raw.decode("utf-8"))
    except UnicodeDecodeError as err:
        raise CorruptFileError("file is not UTF-8") from None
    except json.JSONDecodeError as err:
        raise CorruptFileError(f"file is not JSON: {err}") from err
    if not isinstance(document, dict):
        raise CorruptFileError("top level is not a JSON object")
    version = document.get("version", 1) if "data" in document or "version" in document else 1
    decoder = DECODERS.get(version)
    if decoder is None:
        raise UnsupportedVersionError(f"format version {version!r} is not supported")
    return decoder(document)
