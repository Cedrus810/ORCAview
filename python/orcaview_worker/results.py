"""Read what ORCA leaves next to its `.out`: the property file and the orbitals.

The result folder is only read. ORCA's tools write into their working directory, so they run
in a scratch folder that links to the files they need.
"""

from __future__ import annotations

import os
import shutil
from pathlib import Path
from typing import Any

from .environment import _EXE
from .runtime import run_program, scratch_dir


def _link(source: Path, target: Path) -> None:
    try:
        target.symlink_to(source.resolve())
    except OSError:  # Windows without the right to create links
        shutil.copy(source, target)


def _flat(rows: Any) -> list[float]:
    """ORCA stores vectors as n x 1 matrices."""
    return [float(row[0]) if isinstance(row, (list, tuple)) else float(row) for row in rows]


def read_properties(output_path: str, orca_path: str) -> dict[str, Any]:
    """Atomic charges that the host does not read from the `.out` itself."""
    out = Path(output_path).resolve()
    base = out.stem
    text_file = out.with_name(f"{base}.property.txt")
    json_file = out.with_name(f"{base}.property.json")
    if not text_file.is_file() and not json_file.is_file():
        raise ValueError(f"{out.parent} 里没有 {text_file.name}，只能使用 .out 中的数据")
    try:
        from opi.output.core import Output  # type: ignore
    except ImportError as exc:
        raise ValueError("当前 Python 环境没有安装 OPI（orca-pi）") from exc

    os.environ["OPI_ORCA"] = orca_path
    with scratch_dir("orcaview_prop_") as work:
        for source in (text_file, json_file):
            if source.is_file():
                _link(source, work / source.name)
        result = Output(base, working_dir=work, version_check=False)
        result.parse(read_gbw_json=False)

        charge_sets = []
        for name, getter in (
            ("Hirshfeld", result.get_hirshfeld),
            ("CHELPG", result.get_chelpg),
            ("MBIS", result.get_mbis),
        ):
            analyses = getter() or []
            for item in analyses:
                if item.atomiccharges is None:
                    continue
                label = f"{name} ({item.method})" if len(analyses) > 1 else name
                spins = getattr(item, "spin", None)
                charge_sets.append(
                    {
                        "name": label,
                        "charges": _flat(item.atomiccharges),
                        "spins": _flat(spins) if spins else [],
                    }
                )

        return {"charge_sets": charge_sets}


def plot_orbital(req: dict[str, Any]) -> bytes:
    """Return the cube file of one orbital, made by `orca_plot`."""
    gbw = Path(req["output_path"]).resolve().with_suffix(".gbw")
    if not gbw.is_file():
        raise ValueError(f"没有找到 {gbw.name}，画轨道需要它和 .out 在同一目录")
    program = Path(req["orca_path"]).parent / f"orca_plot{_EXE}"
    # Menu of `orca_plot -i`: plot type, orbital, spin, grid, cube format, plot, exit.
    answers = ["1", "1", "2", str(req["index"]), "3", "1" if req["beta"] else "0"]
    answers += ["4", str(req["resolution"]), "5", "7", "11", "12"]
    with scratch_dir("orcaview_plot_") as work:
        # The gbw refers to its companions by their original names.
        for suffix in (".gbw", ".densities", ".densitiesinfo"):
            if gbw.with_suffix(suffix).is_file():
                _link(gbw.with_suffix(suffix), work / f"{gbw.stem}{suffix}")
        code, output = run_program(
            [str(program), gbw.name, "-i"], cwd=work, stdin="\n".join(answers) + "\n"
        )
        cube = work / f"{gbw.stem}.mo{req['index']}{'b' if req['beta'] else 'a'}.cube"
        if not cube.is_file():
            tail = "\n".join(line for line in output.splitlines()[-8:] if line.strip())
            raise ValueError(f"orca_plot 没有生成轨道文件（退出码 {code}）：\n{tail}")
        return cube.read_bytes()
