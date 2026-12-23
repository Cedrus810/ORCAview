"""Write a complete multiscale ORCA input from the fields the host sends.

The `%qmmm` block and the keyword / resource section come from OPI (`Input`, `BlockQmmm`).
Without OPI the same fields go through a plain template.
"""

from __future__ import annotations

from typing import Any


def _with_extra_lines(block: str, extra: list[str]) -> str:
    """OPI has no free-form lines inside a block, so put them before the closing `end`."""
    if not extra:
        return block
    lines = block.rstrip().splitlines()
    return "\n".join([*lines[:-1], *(f"    {line}" for line in extra), lines[-1]])


def _build_with_opi(req: dict[str, Any]) -> tuple[str, str]:
    from opi.input.blocks.block_qmmm import BlockQmmm  # type: ignore
    from opi.input.core import Input  # type: ignore
    from opi.input.simple_keywords import SimpleKeyword  # type: ignore

    inp = Input()
    inp.add_simple_keywords(*req["keywords"])
    if req["nprocs"] > 1:
        inp.ncores = req["nprocs"]
    inp.memory = req["maxcore_mb"]

    fields: dict[str, Any] = {}
    if req.get("orcaff_filename"):
        fields["orcafffilename"] = req["orcaff_filename"]
    if req.get("qm2_method"):
        fields["qm2custommethod"] = SimpleKeyword(req["qm2_method"])
    if req.get("use_pdb_columns"):
        fields["use_qm_infofrompdb"] = True
        fields["use_active_infofrompdb"] = True
    else:
        fields["qmatoms"] = list(req["qm_indices"])
        if req.get("active_indices"):
            fields["activeatoms"] = list(req["active_indices"])
    for key, name in (("embedding", "embedding"), ("charge_alteration", "chargealteration")):
        if req.get(key):
            fields[name] = req[key].lower()
    for key in ("charge_total", "mult_total"):
        if req.get(key) is not None:
            fields[key] = req[key]

    block = _with_extra_lines(BlockQmmm(**fields).format_orca(), req.get("extra_lines", []))
    return inp.format_before_coords().rstrip(), block


def _build_with_template(req: dict[str, Any]) -> tuple[str, str]:
    head = ["! " + " ".join(req["keywords"])]
    if req["nprocs"] > 1:
        head.append(f"%pal nprocs {req['nprocs']} end")
    head.append(f"%maxcore {req['maxcore_mb']}")

    block = ["%qmmm"]
    if req.get("orcaff_filename"):
        block.append(f'  ORCAFFFilename "{req["orcaff_filename"]}"')
    if req.get("qm2_method"):
        block.append(f'  QM2CustomMethod "{req["qm2_method"]}"')
    if req.get("use_pdb_columns"):
        block += ["  Use_QM_InfoFromPDB true", "  Use_Active_InfoFromPDB true"]
    else:
        block.append(f"  QMAtoms {{{' '.join(map(str, req['qm_indices']))}}} end")
        if req.get("active_indices"):
            block.append(f"  ActiveAtoms {{{' '.join(map(str, req['active_indices']))}}} end")
    for key, name in (
        ("embedding", "Embedding"),
        ("charge_alteration", "ChargeAlteration"),
        ("charge_total", "Charge_Total"),
        ("mult_total", "Mult_Total"),
    ):
        if req.get(key) is not None:
            block.append(f"  {name} {req[key]}")
    block += [f"  {line}" for line in req.get("extra_lines", [])]
    block.append("end")
    return "\n".join(head), "\n".join(block)


def build_orca_input_text(req: dict[str, Any]) -> tuple[str, str]:
    """Return `(input text, backend)`; backend is `opi` or `builtin_fallback`."""
    try:
        import opi  # type: ignore  # noqa: F401
    except ImportError:
        (head, block), backend = _build_with_template(req), "builtin_fallback"
    else:
        (head, block), backend = _build_with_opi(req), "opi"
    coords = f"* pdbfile {req['charge']} {req['multiplicity']} {req['coord_file']}"
    return "\n\n".join([head, block, coords]) + "\n", backend
