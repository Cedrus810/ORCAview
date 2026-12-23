"""Write QM/MM single-point inputs through the worker's OPI path, one job folder per variant.
HF-3c keeps a run within a minute on one core; the %qmmm block does not depend on the method.
usage: python make_inputs.py   (needs a Python with OPI)"""
import json, pathlib, shutil, sys
here = pathlib.Path(__file__).resolve().parent
sys.path.insert(0, str(here.parents[1]))
from python.orcaview_worker.__main__ import handle_request

src = here.parent / "2026-12-21_orca_syntax" / "inputs_round2"
ff = here.parent / "2026-12-21_orca_syntax" / "qmmm_ff" / "ala2_el.ORCAFF.prms"
base = dict(op="build_orca_input", job_id=1, nprocs=1, maxcore_mb=1000, charge=0, multiplicity=1,
            qm_indices=list(range(6, 16)), active_indices=list(range(4, 19)))
mm = dict(orcaff_filename=ff.name, embedding="Electrostatic", charge_alteration="CS")
total = dict(charge_total=0, mult_total=1)
variants = {
    "qmmm": (dict(keywords=["QMMM", "SP", "HF-3c", "TightSCF"], **mm), "qmmm_bundle"),
    "qmmm_pdbcols": (dict(keywords=["QMMM", "SP", "HF-3c", "TightSCF"], use_pdb_columns=True, **mm), "qmmm_bundle_pdbcols"),
    "qmxtb": (dict(keywords=["QM/XTB", "SP", "HF-3c", "TightSCF"], **total), "qmxtb_bundle"),
    "qmqm2": (dict(keywords=["QM/QM2", "SP", "HF-3c", "TightSCF"], qm2_method="HF-3c", extra_lines=["PrintLevel 1"], **total), "qmqm2_bundle"),
}
for version in ("orca611",):
    for name, (fields, pdb_from) in variants.items():
        job = f"{name}"
        folder = here / version / job
        folder.mkdir(parents=True, exist_ok=True)
        resp, _ = handle_request({**base, **fields, "coord_file": f"{job}.pdb"}, b"")
        assert resp["backend"] == "opi", resp
        (folder / f"{job}.inp").write_text(resp["input_text"])
        shutil.copy(next((src / pdb_from).glob("*.pdb")), folder / f"{job}.pdb")
        shutil.copy(ff, folder)
