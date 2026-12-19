"""Unit tests for ORCAview Python worker framing and handlers."""

from __future__ import annotations

import io
import unittest

from python.orcaview_worker.__main__ import handle_request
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
                "method": "r2SCAN-3c",
                "basis": "",
                "charge": 0,
                "multiplicity": 1,
                "qm_indices": [0, 1, 2],
                "active_indices": [0, 1, 2, 3],
                "orcaff_filename": "pocket.ORCAFF.prms",
            },
            b"",
        )
        self.assertEqual(resp["status"], "orca_input_ready")
        self.assertIn("%qmmm", resp["input_text"])
        self.assertIn("QMAtoms {0 1 2} end", resp["input_text"])
        self.assertIn('ORCAFFFilename "pocket.ORCAFF.prms"', resp["input_text"])

    def test_detect_env(self) -> None:
        resp, payload = handle_request({"op": "detect_env", "job_id": 3}, b"")
        self.assertEqual(resp["status"], "env_info")
        self.assertEqual(payload, b"")
        self.assertIn("python_version", resp)
        self.assertIn("capabilities", resp)


if __name__ == "__main__":
    unittest.main()
