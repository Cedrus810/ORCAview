"""Stdio event loop for the ORCAview Python worker.

All diagnostics MUST go to stderr so stdout stays strictly framed.
"""

from __future__ import annotations

import os
import platform
import queue
import sys
import threading
from typing import Any, BinaryIO

from .clean import clean_geometry
from .environment import detect_environment, detect_pkg_version
from .orca_input import build_orca_input_text
from .protocol import read_frame, write_frame
from .results import plot_orbital, read_properties
from .runtime import abort_running_work


def handle_request(req: dict[str, Any], binary: bytes) -> tuple[dict[str, Any], bytes]:
    op = req.get("op")
    job_id = req.get("job_id", 0)

    if op == "ping":
        return {
            "status": "pong",
            "job_id": job_id,
            "python_version": platform.python_version(),
            "opi_version": detect_pkg_version("opi"),
        }, b""

    if op == "detect_env":
        env = detect_environment(req.get("orca_path"), req.get("xtb_path"))
        return {
            "status": "env_info",
            "job_id": job_id,
            **env,
        }, b""

    if op == "build_orca_input":
        input_text, backend = build_orca_input_text(req)
        return {
            "status": "orca_input_ready",
            "job_id": job_id,
            "backend": backend,
            "input_text": input_text,
        }, b""

    if op == "clean_geometry":
        result, payload = clean_geometry(req, binary)
        return {
            "status": "geometry_cleaned",
            "job_id": job_id,
            "structure_version": req.get("structure_version", 0),
            **result,
        }, payload

    if op == "read_properties":
        return {
            "status": "properties_read",
            "job_id": job_id,
            **read_properties(req["output_path"], req["orca_path"]),
        }, b""

    if op == "plot_orbital":
        return {"status": "orbital_plotted", "job_id": job_id}, plot_orbital(req)

    return {
        "status": "error",
        "job_id": job_id,
        "message": f"Unsupported or unimplemented op: {op!r}",
    }, b""


def _claim_stdout() -> BinaryIO:
    """Keep the real stdout for frames; anything libraries print goes to stderr instead."""
    sys.stdout.flush()
    frames = os.fdopen(os.dup(1), "wb")
    os.dup2(2, 1)
    return frames


def _read_requests(inbox: queue.Queue) -> None:
    """Runs on its own thread so a closed stdin (host gone or job cancelled) stops running work."""
    try:
        while (frame := read_frame()) is not None:
            inbox.put(frame)
    except Exception as exc:
        print(f"[orcaview_worker] bad frame: {exc}", file=sys.stderr, flush=True)
    abort_running_work()
    os._exit(0)


def main() -> int:
    frames = _claim_stdout()
    inbox: queue.Queue = queue.Queue()
    threading.Thread(target=_read_requests, args=(inbox,), daemon=True).start()
    print("[orcaview_worker] started", file=sys.stderr, flush=True)
    while True:
        req, binary = inbox.get()
        try:
            resp, resp_bin = handle_request(req, binary)
        except Exception as exc:
            resp = {
                "status": "error",
                "job_id": req.get("job_id", 0),
                "message": str(exc) or type(exc).__name__,
            }
            resp_bin = b""
        write_frame(resp, resp_bin, stream=frames)


if __name__ == "__main__":
    raise SystemExit(main())
