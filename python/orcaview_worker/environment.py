"""Locate ORCA, xTB, OPI and RDKit.

`orca` on PATH is not necessarily the quantum chemistry program: the Orca screen reader and
the ORCA IDE launcher share the name, and starting those would open a desktop program. A
candidate is therefore only executed when ORCA's own companion binaries sit next to it.
"""

from __future__ import annotations

import importlib
import os
import platform
import re
import shutil
import sys
from pathlib import Path
from typing import Any

from .runtime import run_program

_EXE = ".exe" if os.name == "nt" else ""
# Shipped next to `orca` in both 6.1.1 and 7.0.0.
_ORCA_COMPANION = f"orca_startup{_EXE}"
_ORCA_VERSION = re.compile(r"Program Version\s+(\S+)")
_XTB_VERSION = re.compile(r"xtb version\s+(\S+)")


def detect_pkg_version(module_name: str) -> str | None:
    try:
        mod = importlib.import_module(module_name)
        return str(getattr(mod, "__version__", "installed"))
    except Exception:
        return None


def _all_on_path(name: str) -> list[Path]:
    found: list[Path] = []
    for folder in os.environ.get("PATH", "").split(os.pathsep):
        hit = shutil.which(name, path=folder) if folder else None
        if hit and Path(hit) not in found:
            found.append(Path(hit))
    return found


def _opi_configured_orca() -> str | None:
    try:
        from opi.utils.config import get_config  # type: ignore

        return (get_config() or {}).get("ORCA_PATH")
    except Exception:
        return None


def _orca_candidates(configured: str | None) -> list[tuple[str, Path]]:
    out: list[tuple[str, Path]] = []
    for source, value in (
        ("设置", configured),
        ("ORCAVIEW_ORCA", os.environ.get("ORCAVIEW_ORCA")),
        ("OPI_ORCA", os.environ.get("OPI_ORCA")),
        ("OPI 配置文件", _opi_configured_orca()),
    ):
        if value:
            out.append((source, Path(value).expanduser()))
    out.extend(("PATH", path) for path in _all_on_path("orca"))
    return out


def _orca_binary(path: Path) -> Path:
    """Accept the binary itself, the installation folder, or a folder with `bin/`."""
    if path.is_dir():
        for sub in (path / f"orca{_EXE}", path / "bin" / f"orca{_EXE}"):
            if sub.is_file():
                return sub
    return path


def _check_orca(path: Path) -> tuple[str | None, str | None]:
    """Return `(version, None)` for quantum chemistry ORCA, otherwise `(None, reason)`."""
    if not path.is_file():
        return None, "文件不存在"
    if not (path.resolve().parent / _ORCA_COMPANION).is_file():
        return None, f"同目录没有 {_ORCA_COMPANION}，不是量子化学 ORCA"
    try:
        _, output = run_program([str(path.resolve()), "--version"], cwd=Path.home())
    except OSError as exc:
        return None, f"无法执行: {exc}"
    match = _ORCA_VERSION.search(output)
    if match is None:
        # Typically a missing shared library, which the loader reports in one line.
        detail = next((line.strip() for line in output.splitlines() if line.strip()), "没有输出")
        return None, f"无法启动: {detail}"
    return match.group(1), None


def find_orca(configured: str | None = None) -> tuple[dict[str, str] | None, list[dict[str, str]]]:
    """Return the first usable ORCA and the candidates that were passed over."""
    rejected: list[dict[str, str]] = []
    for source, raw in _orca_candidates(configured):
        path = _orca_binary(raw)
        version, reason = _check_orca(path)
        if version is not None:
            return {"path": str(path.resolve()), "version": version, "source": source}, rejected
        rejected.append({"path": str(path), "reason": f"{source}: {reason}"})
    return None, rejected


def find_xtb(configured: str | None, orca_path: str | None) -> dict[str, str] | None:
    """Configured xTB, then `xtb` on PATH, then the `otool_xtb` bundled with ORCA."""
    candidates: list[tuple[str, Path]] = []
    if configured:
        candidates.append(("设置", Path(configured).expanduser()))
    candidates.extend(("PATH", path) for path in _all_on_path("xtb"))
    if orca_path:
        candidates.append(("ORCA 自带", Path(orca_path).parent / f"otool_xtb{_EXE}"))
    for source, path in candidates:
        if not path.is_file():
            continue
        try:
            _, output = run_program([str(path), "--version"], cwd=Path.home())
        except OSError:
            continue
        match = _XTB_VERSION.search(output)
        if match:
            return {"path": str(path), "version": match.group(1), "source": source}
    return None


def detect_environment(orca_path: str | None = None, xtb_path: str | None = None) -> dict[str, Any]:
    orca, rejected = find_orca(orca_path)
    xtb = find_xtb(xtb_path, orca["path"] if orca else None)
    opi_ver = detect_pkg_version("opi")
    rdkit_ver = detect_pkg_version("rdkit")
    opi_minimum = None
    if opi_ver is not None:
        opi_minimum = str(getattr(importlib.import_module("opi"), "ORCA_MINIMAL_VERSION", "")) or None
    return {
        "python_version": platform.python_version(),
        "python_executable": sys.executable,
        "platform": platform.platform(),
        "orca": orca,
        "orca_rejected": rejected,
        "xtb": xtb,
        "opi_version": opi_ver,
        "opi_minimum_orca": opi_minimum,
        "rdkit_version": rdkit_ver,
        "capabilities": {
            "opi_input": opi_ver is not None,
            "local_orca": orca is not None,
            "rdkit_clean": rdkit_ver is not None,
            "xtb_clean": xtb is not None,
        },
    }
