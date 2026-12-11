import tempfile
import json
import subprocess
import sys
import unittest
from pathlib import Path
from types import SimpleNamespace

from scripts.check_pr_qa import run_steps


class CheckPrQaTests(unittest.TestCase):
    def test_real_process_failure_preserves_log_and_skips_later_check(self):
        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "report"
            report = run_steps([
                ("broken", [sys.executable, "-c", "print('deliberate failure'); raise SystemExit(7)"]),
                ("later", [sys.executable, "-c", "raise SystemExit(0)"]),
            ], output)
            self.assertEqual(report["status"], "failed")
            self.assertEqual(report["steps"][0]["returncode"], 7)
            self.assertEqual(report["steps"][1]["status"], "skipped")
            self.assertIn("deliberate failure", (output / "step-1.log").read_text())
            self.assertEqual(json.loads((output / "report.json").read_text())["status"], "failed")

    def test_launch_error_and_timeout_write_failed_reports(self):
        for exception, code in [(FileNotFoundError("missing tool"), 127),
                                (subprocess.TimeoutExpired(["tool"], 1800), 124)]:
            with self.subTest(code=code), tempfile.TemporaryDirectory() as temporary:
                def runner(command, **kwargs):
                    raise exception
                output = Path(temporary) / "report"
                report = run_steps([("check", ["tool"])], output, runner)
                self.assertEqual(report["status"], "failed")
                self.assertEqual(report["steps"][0]["returncode"], code)
                self.assertTrue((output / "summary.md").is_file())

    def test_missing_advisory_reviewer_does_not_change_required_success(self):
        def runner(command, **kwargs):
            if command[0] == "codex":
                raise FileNotFoundError("codex unavailable")
            return SimpleNamespace(returncode=0)
        with tempfile.TemporaryDirectory() as temporary:
            report = run_steps([("check", ["tool"])], Path(temporary) / "report", runner,
                               advisory_review_base="main")
            self.assertEqual(report["status"], "passed")
            self.assertEqual(report["advisory_review"]["status"], "unavailable")

    def test_stops_at_failure_and_records_failed_report(self):
        calls = []

        def runner(command, **kwargs):
            calls.append(command)
            return SimpleNamespace(returncode=1, stdout="", stderr="broken")

        with tempfile.TemporaryDirectory() as temporary:
            output = Path(temporary) / "report"
            report = run_steps([("first", ["one"]), ("second", ["two"])], output, runner)
            self.assertEqual(report["status"], "failed")
            self.assertEqual(len(calls), 1)
            self.assertIn("FAIL", (output / "summary.md").read_text())

    def test_all_checks_must_pass_for_success(self):
        def runner(command, **kwargs):
            return SimpleNamespace(returncode=0, stdout="ok", stderr="")

        with tempfile.TemporaryDirectory() as temporary:
            report = run_steps([("first", ["one"])], Path(temporary) / "report", runner)
            self.assertEqual(report["status"], "passed")


if __name__ == "__main__":
    unittest.main()
