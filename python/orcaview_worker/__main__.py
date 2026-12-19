"""Stdio event loop for the ORCAview Python worker.

All diagnostics MUST go to stderr so stdout stays strictly framed.
"""

from __future__ import annotations

import platform
import sys
from typing import Any

from .protocol import read_frame, write_frame


def _detect_opi_version() -> str | None:
    try:
        import opi  # type: ignore

        return getattr(opi, "__version__", "unknown")
    except Exception:
        return None


def handle_request(req: dict[str, Any], _binary: bytes) -> tuple[dict[str, Any], bytes]:
    op = req.get("op")
    job_id = req.get("job_id", 0)

    if op == "ping":
        return {
            "status": "pong",
            "job_id": job_id,
            "python_version": platform.python_version(),
            "opi_version": _detect_opi_version(),
        }, b""

    if op == "build_orca_input":
        # TODO(M3): build via OPI `Input` and `BlockQmmm` when OPI is installed.
        method = req.get("method", "r2SCAN-3c")
        basis = req.get("basis", "")
        charge = req.get("charge", 0)
        mult = req.get("multiplicity", 1)
        qm_indices = req.get("qm_indices", [])
        active_indices = req.get("active_indices", [])
        orcaff = req.get("orcaff_filename")

        lines = [f"! {method} {basis}".strip()]
        if qm_indices:
            qm_str = " ".join(str(i) for i in qm_indices)
            act_str = " ".join(str(i) for i in active_indices)
            lines.append("%qmmm")
            if orcaff:
                lines.append(f'  ORCAFFFilename "{orcaff}"')
            lines.append(f"  QMAtoms {{{qm_str}}} end")
            if active_indices:
                lines.append(f"  ActiveAtoms {{{act_str}}} end")
            lines.append("end")
        lines.append(f"* xyz {charge} {mult}")
        lines.append("  # coordinates inserted by host/OPI")
        lines.append("*")

        return {
            "status": "orca_input_ready",
            "job_id": job_id,
            "structure_version": req.get("structure_version", 0),
            "input_text": "\n".join(lines) + "\n",
        }, b""

    return {
        "status": "error",
        "job_id": job_id,
        "message": f"Unsupported or unimplemented op: {op!r}",
    }, b""


def main() -> int:
    print("[orcaview_worker] started", file=sys.stderr, flush=True)
    while True:
        frame = read_frame()
        if frame is None:
            break
        req, binary = frame
        try:
            resp, resp_bin = handle_request(req, binary)
        except Exception as exc:  # pragma: no cover
            resp = {
                "status": "error",
                "job_id": req.get("job_id", 0),
                "message": str(exc),
            }
            resp_bin = b""
        write_frame(resp, resp_bin)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
