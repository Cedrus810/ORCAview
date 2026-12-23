"""Candidate geometry clean-up with RDKit force fields or GFN2-xTB.

Coordinates travel as little-endian f64 `[n, 3]` in Å. The host decides whether a candidate
is applied; nothing here changes the edited structure.
"""

from __future__ import annotations

import struct
from pathlib import Path
from typing import Any

from .runtime import run_program, scratch_dir

Coords = list[tuple[float, float, float]]


def decode_coords(binary: bytes, n_atoms: int) -> Coords:
    expected = n_atoms * 24
    if len(binary) != expected:
        raise ValueError(f"坐标数据长度 {len(binary)} 与 {n_atoms} 个原子不符（应为 {expected}）")
    return list(struct.iter_unpack("<3d", binary))


def encode_coords(coords: Coords) -> bytes:
    return b"".join(struct.pack("<3d", *xyz) for xyz in coords)


def _formal_charge(symbol: str, valence: float) -> int:
    """Formal charge implied by the bond orders of main-group atoms that are not aromatic."""
    return {
        ("N", 4): 1, ("P", 4): 1, ("O", 3): 1, ("S", 3): 1,
        ("N", 2): -1, ("O", 1): -1, ("S", 1): -1, ("B", 4): -1,
    }.get((symbol, valence), 0)  # fmt: skip


def _build_rdkit_mol(req: dict[str, Any], coords: Coords) -> Any:
    from rdkit import Chem
    from rdkit.Chem import rdDetermineBonds

    types = {
        "Single": Chem.BondType.SINGLE,
        "Double": Chem.BondType.DOUBLE,
        "Triple": Chem.BondType.TRIPLE,
        "Aromatic": Chem.BondType.AROMATIC,
        "Coordination": Chem.BondType.DATIVE,
    }
    mol = Chem.RWMol()
    for symbol in req["symbols"]:
        atom = Chem.Atom(symbol)
        atom.SetNoImplicit(True)
        mol.AddAtom(atom)
    for bond in req["bonds"]:
        a, b = bond["a"], bond["b"]
        if bond["order"] == "Coordination" and bond.get("a_is_metal"):
            a, b = b, a  # dative bonds point from the donor to the metal
        mol.AddBond(a, b, types[bond["order"]])
        if bond["order"] == "Aromatic":
            mol.GetAtomWithIdx(a).SetIsAromatic(True)
            mol.GetAtomWithIdx(b).SetIsAromatic(True)

    conformer = Chem.Conformer(len(coords))
    for idx, xyz in enumerate(coords):
        conformer.SetAtomPosition(idx, xyz)
    mol.AddConformer(conformer, assignId=True)

    if any(bond.get("inferred") for bond in req["bonds"]):
        # Bonds guessed from distances are all stored as single, so the orders are still open.
        try:
            rdDetermineBonds.DetermineBondOrders(mol, charge=req["charge"])
        except Exception as exc:
            raise ValueError(
                f"RDKit 无法由连接关系确定键级（总电荷 {req['charge']:+d}）："
                f"{exc}。请检查缺氢、总电荷或手动指定键级，也可以改用 xTB"
            ) from exc
    else:
        for atom in mol.GetAtoms():
            if not atom.GetIsAromatic():
                valence = sum(
                    b.GetBondTypeAsDouble()
                    for b in atom.GetBonds()
                    if b.GetBondType() != Chem.BondType.DATIVE
                )
                atom.SetFormalCharge(_formal_charge(atom.GetSymbol(), valence))
    Chem.SanitizeMol(mol)
    return mol


def _clean_rdkit(req: dict[str, Any], coords: Coords, allow_mmff: bool) -> dict[str, Any]:
    from rdkit.Chem import rdForceFieldHelpers as helpers

    mol = _build_rdkit_mol(req, coords)
    if allow_mmff and helpers.MMFFHasAllMoleculeParams(mol):
        method = "MMFF94"
        field = helpers.MMFFGetMoleculeForceField(mol, helpers.MMFFGetMoleculeProperties(mol))
    elif helpers.UFFHasAllMoleculeParams(mol):
        method = "UFF"
        field = helpers.UFFGetMoleculeForceField(mol)
    else:
        raise ValueError("RDKit 力场缺少该分子的参数，请改用 xTB")
    field.Initialize()
    for idx in req.get("fixed", []):
        field.AddFixedPoint(idx)

    before = energy = field.CalcEnergy()
    # `Minimize` stops after 200 steps by default; go on for as long as it still gains energy.
    while (more := field.Minimize()) != 0:
        previous, energy = energy, field.CalcEnergy()
        if energy >= previous:
            break
    conformer = mol.GetConformer()
    return {
        "method": method,
        "coords": [tuple(conformer.GetAtomPosition(i)) for i in range(mol.GetNumAtoms())],
        "energy_before": before,
        "energy_after": field.CalcEnergy(),
        "energy_unit": "kcal/mol",
        "converged": more == 0,
    }


def _read_xyz(path: Path) -> tuple[str, Coords]:
    lines = path.read_text().splitlines()
    count = int(lines[0])
    rows = [line.split() for line in lines[2 : 2 + count]]
    return lines[1], [(float(r[1]), float(r[2]), float(r[3])) for r in rows]


def _clean_xtb(req: dict[str, Any], coords: Coords) -> dict[str, Any]:
    xtb = req.get("xtb_path")
    if not xtb:
        raise ValueError("没有找到 xTB，请在 Diagnostics 中检测环境或指定路径")
    if req.get("fixed"):
        # Measured with xTB 6.7.1: atoms listed in `$fix` still move by 0.003-0.03 Å.
        raise ValueError("xTB 的 $fix 不能严格固定原子，只移动选中原子时请用 RDKit 力场")
    with scratch_dir("orcaview_xtb_") as work:
        body = "".join(
            f"{s} {x:.10f} {y:.10f} {z:.10f}\n" for s, (x, y, z) in zip(req["symbols"], coords)
        )
        (work / "input.xyz").write_text(f"{len(coords)}\n\n{body}")
        args = [xtb, "input.xyz", "--gfn", "2", "--opt"]
        args += ["--chrg", str(req["charge"]), "--uhf", str(req["multiplicity"] - 1)]
        code, output = run_program(args, cwd=work)
        result = work / "xtbopt.xyz"
        if not result.is_file():
            tail = "\n".join(line for line in output.splitlines()[-12:] if line.strip())
            raise ValueError(f"xTB 没有给出优化结构（退出码 {code}）：\n{tail}")
        comment, optimized = _read_xyz(result)
        words = comment.split()
        energy = float(words[words.index("energy:") + 1]) if "energy:" in words else None
        return {
            "method": "GFN2-xTB",
            "coords": optimized,
            "energy_before": None,
            "energy_after": energy,
            "energy_unit": "Eh",
            "converged": (work / ".xtboptok").is_file(),
        }


def clean_geometry(req: dict[str, Any], binary: bytes) -> tuple[dict[str, Any], bytes]:
    coords = decode_coords(binary, len(req["symbols"]))
    backend = req["backend"]
    if backend == "xtb":
        result = _clean_xtb(req, coords)
    elif backend in ("rdkit", "rdkit_uff"):
        result = _clean_rdkit(req, coords, allow_mmff=backend == "rdkit")
    else:
        raise ValueError(f"未知的 Clean 后端: {backend!r}")
    payload = encode_coords(result.pop("coords"))
    result["binary_coords"] = {
        "dtype": "f64",
        "shape": [len(coords), 3],
        "unit": "angstrom",
    }
    return result, payload
