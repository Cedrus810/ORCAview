"""Stdio event loop for the ORCAview Python worker.

All diagnostics MUST go to stderr so stdout stays strictly framed.
"""

from __future__ import annotations

import importlib
import platform
import shutil
import sys
from typing import Any

from .protocol import read_frame, write_frame


def _detect_pkg_version(module_name: str) -> str | None:
    try:
        mod = importlib.import_module(module_name)
        return str(getattr(mod, "__version__", "installed"))
    except Exception:
        return None


def _detect_environment() -> dict[str, Any]:
    orca_path = shutil.which("orca")
    xtb_path = shutil.which("xtb")
    opi_ver = _detect_pkg_version("opi")
    rdkit_ver = _detect_pkg_version("rdkit")
    return {
        "python_version": platform.python_version(),
        "platform": platform.platform(),
        "orca_path": orca_path,
        "xtb_path": xtb_path,
        "opi_version": opi_ver,
        "rdkit_version": rdkit_ver,
        "capabilities": {
            "opi_input": opi_ver is not None,
            "local_orca": orca_path is not None,
            "rdkit_clean": rdkit_ver is not None,
            "xtb_clean": xtb_path is not None,
        },
    }


def _build_orca_input_text(req: dict[str, Any]) -> tuple[str, str]:
    """Build ORCA `.inp` via OPI when installed, otherwise fall back to deterministic template."""
    method = str(req.get("method", "r2SCAN-3c")).strip()
    basis = str(req.get("basis", "")).strip()
    charge = int(req.get("charge", 0))
    mult = int(req.get("multiplicity", 1))
    qm_indices = req.get("qm_indices", [])
    active_indices = req.get("active_indices", [])
    orcaff = req.get("orcaff_filename")

    # Prefer OPI BlockQmmm if OPI is installed in the worker environment.
    try:
        from opi.input.blocks.block_qmmm import BlockQmmm  # type: ignore

        if qm_indices:
            blk = BlockQmmm(
                qmatoms=list(qm_indices),
                activeatoms=list(active_indices) if active_indices else None,
                orcafffilename=orcaff,
            )
            qmmm_text = str(blk).strip()
            lines = [f"! QMMM {method} {basis}".strip(), qmmm_text, f"* xyz {charge} {mult}", "  # coordinates", "*"]
            return "\n".join(lines) + "\n", "opi"
    except Exception:
        pass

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
    return "\n".join(lines) + "\n", "builtin_fallback"


def handle_request(req: dict[str, Any], _binary: bytes) -> tuple[dict[str, Any], bytes]:
    op = req.get("op")
    job_id = req.get("job_id", 0)

    if op == "ping":
        return {
            "status": "pong",
            "job_id": job_id,
            "python_version": platform.python_version(),
            "opi_version": _detect_pkg_version("opi"),
        }, b""

    if op == "detect_env":
        env = _detect_environment()
        return {
            "status": "env_info",
            "job_id": job_id,
            **env,
        }, b""

    if op == "build_orca_input":
        input_text, backend = _build_orca_input_text(req)
        return {
            "status": "orca_input_ready",
            "job_id": job_id,
            "structure_version": req.get("structure_version", 0),
            "backend": backend,
            "input_text": input_text,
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
