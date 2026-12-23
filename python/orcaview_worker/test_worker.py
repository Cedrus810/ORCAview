"""Unit tests for ORCAview Python worker framing and handlers."""

from __future__ import annotations

import importlib.util
import io
import math
import os
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from python.orcaview_worker.__main__ import handle_request
from python.orcaview_worker.clean import decode_coords, encode_coords
from python.orcaview_worker.environment import find_orca
from python.orcaview_worker.protocol import read_frame, write_frame


class WorkerProtocolTests(unittest.TestCase):
    def test_frame_roundtrip(self) -> None:
        buf = io.BytesIO()
        write_frame({"op": "ping", "job_id": 42}, b"\x01\x02\x03\x04", stream=buf)
        buf.seek(0)
        decoded = read_frame(stream=buf)
        assert decoded is not None
        header, payload = decoded
        self.assertEqual(header["op"], "ping")
        self.assertEqual(header["job_id"], 42)
        self.assertEqual(payload, b"\x01\x02\x03\x04")

    def test_ping_and_build_orca_input(self) -> None:
        resp, payload = handle_request({"op": "ping", "job_id": 1}, b"")
        self.assertEqual(resp["status"], "pong")
        self.assertEqual(payload, b"")

        resp, _ = handle_request(
            {
                "op": "build_orca_input",
                "job_id": 2,
                "structure_version": 7,
                "keywords": ["QMMM", "SP", "r2SCAN-3c"],
                "nprocs": 4,
                "maxcore_mb": 2500,
                "charge": -1,
                "multiplicity": 2,
                "coord_file": "pocket.pdb",
                "qm_indices": [0, 1, 2],
                "active_indices": [0, 1, 2, 3],
                "orcaff_filename": "pocket.ORCAFF.prms",
                "embedding": "Electrostatic",
                "charge_alteration": "CS",
                "extra_lines": ["PrintLevel 2"],
            },
            b"",
        )
        self.assertEqual(resp["status"], "orca_input_ready")
        # ORCA keywords are case-insensitive and OPI pads braces, so compare normalized text.
        text = " ".join(resp["input_text"].lower().replace("{", " { ").replace("}", " } ").split())
        keywords = text.replace("!", " ").split()
        self.assertTrue({"qmmm", "sp", "r2scan-3c"} <= set(keywords), text)
        self.assertIn("nprocs 4", text)
        self.assertIn("%maxcore 2500", text)
        self.assertIn("chargealteration cs", text)
        self.assertIn("printlevel 2 end", text)
        self.assertTrue(text.endswith("* pdbfile -1 2 pocket.pdb"), text)
        self.assertIn("%qmmm", text)
        self.assertIn("qmatoms { 0 1 2 } end", text)
        self.assertIn("activeatoms { 0 1 2 3 } end", text)
        self.assertIn('orcafffilename "pocket.orcaff.prms"', text)

    def test_detect_env(self) -> None:
        resp, payload = handle_request({"op": "detect_env", "job_id": 3}, b"")
        self.assertEqual(resp["status"], "env_info")
        self.assertEqual(payload, b"")
        self.assertIn("python_version", resp)
        self.assertIn("capabilities", resp)

    def test_other_programs_called_orca_are_never_executed(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            marker = Path(tmp) / "started"
            fake = Path(tmp) / "orca"
            fake.write_text(f"#!/bin/sh\ntouch '{marker}'\n")
            fake.chmod(0o755)
            with mock.patch.dict(os.environ, {"PATH": tmp, "ORCAVIEW_ORCA": "", "OPI_ORCA": ""}):
                orca, rejected = find_orca()
            self.assertNotEqual((orca or {}).get("path"), str(fake))
            self.assertIn(str(fake), [item["path"] for item in rejected])
            self.assertFalse(marker.exists())


@unittest.skipUnless(importlib.util.find_spec("rdkit"), "RDKit not installed")
class CleanGeometryTests(unittest.TestCase):
    # Ethene with a stretched C=C bond; bonds as inferred from distances (all single).
    SYMBOLS = ["C", "C", "H", "H", "H", "H"]
    COORDS = [
        (0.0, 0.0, 0.0), (1.50, 0.0, 0.0), (-0.55, 0.93, 0.0),
        (-0.55, -0.93, 0.0), (2.05, 0.93, 0.0), (2.05, -0.93, 0.0),
    ]  # fmt: skip
    PAIRS = [(0, 1), (0, 2), (0, 3), (1, 4), (1, 5)]

    def clean(self, **changes: object) -> tuple[dict, list]:
        req = {
            "op": "clean_geometry",
            "job_id": 5,
            "structure_version": 9,
            "backend": "rdkit",
            "symbols": self.SYMBOLS,
            "bonds": [{"a": a, "b": b, "order": "Single", "inferred": True} for a, b in self.PAIRS],
            "charge": 0,
            "multiplicity": 1,
            "fixed": [],
            **changes,
        }
        resp, payload = handle_request(req, encode_coords(self.COORDS))
        return resp, decode_coords(payload, len(self.SYMBOLS))

    def test_double_bond_is_recognised_and_shortened(self) -> None:
        resp, coords = self.clean()
        self.assertEqual(resp["status"], "geometry_cleaned")
        self.assertEqual(resp["structure_version"], 9)
        self.assertEqual(resp["method"], "MMFF94")
        self.assertLess(resp["energy_after"], resp["energy_before"])
        # A single bond would relax to about 1.5 Å.
        self.assertLess(math.dist(coords[0], coords[1]), 1.40)

    def test_fixed_atoms_stay_in_place(self) -> None:
        _, coords = self.clean(fixed=[0, 1])
        for idx in (0, 1):
            self.assertLess(math.dist(coords[idx], self.COORDS[idx]), 1e-3)


if __name__ == "__main__":
    unittest.main()
