"""Length-prefixed JSON + binary stdio framing matching `orcaview-worker`."""

from __future__ import annotations

import json
import struct
import sys
from typing import Any, BinaryIO, Tuple

_HEADER_STRUCT = struct.Struct("<II")


def read_frame(stream: BinaryIO | None = None) -> Tuple[dict[str, Any], bytes] | None:
    inp = stream or sys.stdin.buffer
    raw_lens = inp.read(_HEADER_STRUCT.size)
    if not raw_lens:
        return None
    if len(raw_lens) < _HEADER_STRUCT.size:
        raise EOFError("Truncated frame length header")

    header_len, binary_len = _HEADER_STRUCT.unpack(raw_lens)
    header_bytes = inp.read(header_len)
    binary_bytes = inp.read(binary_len) if binary_len > 0 else b""
    return json.loads(header_bytes.decode("utf-8")), binary_bytes


def write_frame(
    header: dict[str, Any],
    binary: bytes = b"",
    stream: BinaryIO | None = None,
) -> None:
    out = stream or sys.stdout.buffer
    header_bytes = json.dumps(header, ensure_ascii=False).encode("utf-8")
    out.write(_HEADER_STRUCT.pack(len(header_bytes), len(binary)))
    out.write(header_bytes)
    if binary:
        out.write(binary)
    out.flush()
