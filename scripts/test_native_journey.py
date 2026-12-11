import subprocess
import unittest
from pathlib import Path
from unittest.mock import patch

from scripts import check_native_journey as journey


class NativeJourneyFailureTests(unittest.TestCase):
    def test_native_input_surfaces_accessibility_denial(self):
        denied = subprocess.CompletedProcess(
            args=[],
            returncode=2,
            stdout="",
            stderr="native_journey: macOS Accessibility permission is required for CGEvent input",
        )
        with patch.object(journey.subprocess, "run", return_value=denied):
            with self.assertRaisesRegex(RuntimeError, "Accessibility permission"):
                journey.native(321, "click", "Create objective")

    def test_objective_wait_rejects_missing_or_ambiguous_service_state(self):
        snapshot = {"objectives": [
            {"id": "one", "request": {"goal": "same"}},
            {"id": "two", "request": {"goal": "same"}},
        ]}
        with patch.object(journey, "post", return_value={"snapshot": snapshot}):
            with self.assertRaisesRegex(TimeoutError, "exactly one UI-created objective"):
                journey.wait_for_objective("http://127.0.0.1", "private-token", "same", timeout=0)

    def test_native_failure_is_not_a_success_report(self):
        with patch.object(journey.sys, "platform", "linux"):
            with self.assertRaisesRegex(RuntimeError, "supports macOS only"):
                journey.run(type("Args", (), {"output": Path("unused"), "bin_dir": Path("unused")})())


if __name__ == "__main__":
    unittest.main()
