"""Offline checks for language audit scoring and trust boundaries."""
import copy
import os
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import audit_languages as audit


class LanguageAuditTest(unittest.TestCase):
    def test_syntax_run_does_not_inherit_trust(self):
        with tempfile.TemporaryDirectory() as directory, patch.dict(os.environ, {audit.TRUST: directory}):
            root = Path(directory).resolve()
            (root / "test.py").write_bytes(b"run()\n")
            cases = [["run", ["test.py", 1, 0], None, None]]
            with patch.object(audit.subprocess, "check_output", return_value="AUDIT {}") as execute:
                audit.run("binary", root, cases, False)
                self.assertNotIn(audit.TRUST, execute.call_args.kwargs["env"])
                audit.run("binary", root, cases, True)
                self.assertEqual(execute.call_args.kwargs["env"][audit.TRUST], str(root))
                with self.assertRaises(ValueError):
                    audit.run("binary", root, cases * 2, False)
                self.assertEqual(execute.call_count, 2)

    def test_byte_coordinates_and_drift(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory).resolve()
            (root / "file").write_bytes("x\r\n🐝name".encode())
            self.assertEqual(audit.coordinate(root, "name", ["file", 2, 4]), ["file", 7])
            for position in [["file", 2, 1], ["file", 0, 4], ["../file", 2, 4]]:
                with self.assertRaises(ValueError):
                    audit.coordinate(root, "name", position)

    def test_scoring_does_not_reward_wrong_unique_jump_or_missing_callback(self):
        expected = ["test.js", 5]
        row = dict(ambiguous=False, target=None, access=None, edge=None)
        self.assertEqual(audit.score(row, None, None), "pass")
        self.assertEqual(audit.score(row, expected, "value"), "missing")
        row.update(ambiguous=True)
        self.assertEqual(audit.score(row, None, None), "ambiguous")
        row.update(ambiguous=False, target=["test.js", 8])
        self.assertEqual(audit.score(row, expected, "value"), "wrong")
        row.update(target=expected, access="read")
        self.assertEqual(audit.score(row, expected, "value"), "reference")
        row.update(access="value", edge=None)
        self.assertEqual(audit.score(row, expected, "value"), "edge")
        row.update(edge="Value")
        self.assertEqual(audit.score(row, expected, "value"), "pass")


    def test_lost_server_evidence_despite_unchanged_navigation(self):
        row = dict(case=["f", 1], byte=5, expected=["file", 2], outcome="pass",
                   server_location=["file", 1], hover="available")
        before = {"local": {"syntax": {"rows": []}, "lsp": {"rows": [row]}}}
        with patch("builtins.print"):
            self.assertEqual(audit.regressions(before, before), 0)
            for field, value in [("server_location", None), ("server_location", ["file", 2]),
                                 ("hover", "empty"), ("hover", "unsupported")]:
                after = copy.deepcopy(before)
                after["local"]["lsp"]["rows"][0][field] = value
                self.assertEqual(audit.regressions(before, after), 1)

    def test_lost_pass_even_when_total_unchanged(self):
        before = {"Go": {"syntax": {"rows": [
            dict(case=["first", 1], byte=9, expected=None, outcome="pass"),
            dict(case=["next", 2], byte=20, expected=None, outcome="wrong"),
        ]}}}
        after = copy.deepcopy(before)
        rows = after["Go"]["syntax"]["rows"]
        rows[0]["outcome"], rows[1]["outcome"] = "missing", "pass"
        with patch("builtins.print"):
            self.assertEqual(audit.regressions(before, after), 1)
        rows[0]["byte"] += 1
        with self.assertRaises(ValueError):
            audit.regressions(before, after)


if __name__ == "__main__":
    unittest.main()
