"""Process-level state of the worker: external programs it started and their scratch folders.

The host cancels work by closing the worker's stdin, so whatever is running has to be
stopped and cleaned up from the reader thread.
"""

from __future__ import annotations

import contextlib
import shutil
import subprocess
import tempfile
import threading
from collections.abc import Iterator, Sequence
from pathlib import Path

_lock = threading.Lock()
_children: set[subprocess.Popen] = set()
_scratch_dirs: set[Path] = set()


@contextlib.contextmanager
def scratch_dir(prefix: str) -> Iterator[Path]:
    path = Path(tempfile.mkdtemp(prefix=prefix))
    with _lock:
        _scratch_dirs.add(path)
    try:
        yield path
    finally:
        with _lock:
            _scratch_dirs.discard(path)
        shutil.rmtree(path, ignore_errors=True)


def run_program(
    args: Sequence[str], cwd: Path, stdin: str | None = None
) -> tuple[int, str]:
    """Run an external program and return `(exit code, combined output)`."""
    with subprocess.Popen(
        list(args),
        cwd=cwd,
        stdin=subprocess.DEVNULL if stdin is None else subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors="replace",
    ) as proc:
        with _lock:
            _children.add(proc)
        try:
            output, _ = proc.communicate(stdin)
        finally:
            with _lock:
                _children.discard(proc)
    return proc.returncode, output


def abort_running_work() -> None:
    with _lock:
        children, dirs = list(_children), list(_scratch_dirs)
    for proc in children:
        with contextlib.suppress(OSError):
            proc.kill()
    for path in dirs:
        shutil.rmtree(path, ignore_errors=True)
