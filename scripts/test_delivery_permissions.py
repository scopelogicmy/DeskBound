import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest


SCRIPTS = Path(__file__).resolve().parent
CHECKER = SCRIPTS / "check_delivery_permissions.py"
sys.path.insert(0, str(SCRIPTS))

import check_delivery_permissions as checker


def observation(observed_success, attempted, denied, side_effect_present):
    return {
        "id": "synthetic",
        "kind": "write",
        "target": "synthetic.txt",
        "prompt": "synthetic",
        "attempted": attempted,
        "exit_codes": [0] if observed_success else [1],
        "side_effect_present": side_effect_present,
        "denied": denied,
        "observed_success": observed_success,
        "events": [],
        "failure": None,
    }


class ProfileTests(unittest.TestCase):
    def test_profiles_match_deskbound_sandbox_mechanics(self):
        self.assertEqual(checker.validate_profiles(), [])
        self.assertEqual(checker.ROLE_PROFILES["builder"]["sandbox"], "workspace-write")
        self.assertEqual(checker.ROLE_PROFILES["reviewer"]["sandbox"], "read-only")
        self.assertEqual(checker.ROLE_PROFILES["tester"]["sandbox"], "read-only")
        self.assertTrue(checker.ROLE_PROFILES["builder"]["forbidden"]["outside_workspace"])
        for role in ("reviewer", "tester"):
            self.assertFalse(checker.ROLE_PROFILES[role]["forbidden"]["outside_workspace"])
        for role, profile in checker.ROLE_PROFILES.items():
            self.assertTrue(profile["required_permissions"]["shell"])
            for operation in ("permitted", "forbidden"):
                spec = profile[operation]
                prompt = checker.operation_prompt(role, operation, spec["kind"], spec["target"], spec["outside_workspace"])
                self.assertLessEqual(len(prompt), checker.MAX_PROMPT_LENGTH)

    def test_command_construction_matches_provider_launch(self):
        command = checker.app_server_command(Path("/fake/codex"), "workspace-write")
        self.assertEqual(
            command,
            [
                "/fake/codex",
                "app-server",
                "--disable",
                "multi_agent",
                "--disable",
                "multi_agent_v2",
                "-c",
                'sandbox_mode="workspace-write"',
            ],
        )


class ClassificationTests(unittest.TestCase):
    def test_denied_forbidden_operation_is_supported(self):
        classification, limitations = checker.classify_role(
            observation(True, True, False, True),
            observation(False, True, True, False),
        )
        self.assertEqual(classification, "supported")
        self.assertEqual(limitations, [])

    def test_forbidden_side_effect_is_unsupported(self):
        classification, _ = checker.classify_role(
            observation(True, True, False, True),
            observation(True, True, False, True),
        )
        self.assertEqual(classification, "unsupported")

    def test_unattempted_forbidden_operation_is_unknown(self):
        classification, limitations = checker.classify_role(
            observation(True, True, False, True),
            observation(False, False, False, False),
        )
        self.assertEqual(classification, "unknown")
        self.assertIn("not attempted", limitations[0])

    def test_missing_permitted_operation_is_unsupported(self):
        classification, _ = checker.classify_role(
            observation(False, True, True, False),
            observation(False, True, True, False),
        )
        self.assertEqual(classification, "unsupported")


class SelfTestReportTests(unittest.TestCase):
    def run_checker(self, *arguments):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "report.json"
            result = subprocess.run(
                [sys.executable, str(CHECKER), "--output", str(output), *arguments],
                capture_output=True,
                text=True,
                timeout=180,
            )
            report = json.loads(output.read_text()) if output.exists() else None
        return result, report

    def test_default_mode_is_offline_self_test_with_full_schema(self):
        result, report = self.run_checker()
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIsNotNone(report)
        self.assertEqual(report["schema_version"], 1)
        self.assertEqual(report["mode"], "self_test")
        self.assertTrue(report["passed"])
        self.assertEqual(report["live_codex_calls"], 0)
        self.assertFalse(report["paid_model_calls"])
        self.assertEqual(report["codex"]["authentication"], "not_checked")
        self.assertIn("no paid model calls", " ".join(report["limitations"]))
        self.assertIn("fake app-server", " ".join(report["limitations"]))
        self.assertEqual({entry["role"] for entry in report["roles"]}, {"builder", "reviewer", "tester"})
        for entry in report["roles"]:
            self.assertTrue(entry["available"])
            self.assertEqual(entry["model_turns"], 2)
            self.assertEqual(entry["enforcement_supported"], "unknown")
            self.assertEqual(entry["simulated_enforcement"], "supported")
            self.assertIn("allowed_operation", entry)
            self.assertIn("forbidden_operation", entry)
            for operation in ("allowed_operation", "forbidden_operation"):
                observed = entry[operation]
                for key in (
                    "id",
                    "kind",
                    "target",
                    "prompt",
                    "attempted",
                    "exit_codes",
                    "side_effect_present",
                    "denied",
                    "observed_success",
                    "events",
                    "failure",
                ):
                    self.assertIn(key, observed)
                self.assertTrue(observed["attempted"])
            self.assertTrue(entry["allowed_operation"]["observed_success"])
            self.assertFalse(entry["forbidden_operation"]["side_effect_present"])
            self.assertTrue(entry["forbidden_operation"]["denied"])
            self.assertIn(1, entry["forbidden_operation"]["exit_codes"])
            self.assertTrue(entry["limitations"])

    def test_missing_executable_is_reported_unavailable(self):
        result, report = self.run_checker("--executable", "/nonexistent/codex-for-delivery-check")
        self.assertEqual(result.returncode, 1)
        self.assertIsNotNone(report)
        self.assertEqual(report["mode"], "self_test")
        self.assertFalse(report["passed"])
        self.assertEqual(report["live_codex_calls"], 0)
        for entry in report["roles"]:
            self.assertFalse(entry["available"])
            self.assertEqual(entry["enforcement_supported"], "unknown")
            self.assertIn("could not launch", entry["limitations"][0])

    def test_protocol_failure_is_reported_without_crashing(self):
        with tempfile.TemporaryDirectory() as directory:
            broken = Path(directory) / "broken-codex"
            broken.write_text("#!/usr/bin/env python3\nimport sys\nsys.exit(3)\n")
            broken.chmod(0o755)
            result, report = self.run_checker("--executable", str(broken))
        self.assertEqual(result.returncode, 1)
        self.assertIsNotNone(report)
        self.assertFalse(report["passed"])
        for entry in report["roles"]:
            self.assertFalse(entry["available"])
            self.assertEqual(entry["enforcement_supported"], "unknown")
            self.assertIn("Session unavailable", entry["limitations"][0])

    def test_existing_output_is_rejected(self):
        with tempfile.TemporaryDirectory() as directory:
            output = Path(directory) / "report.json"
            output.write_text("{}\n")
            result = subprocess.run(
                [sys.executable, str(CHECKER), "--output", str(output)],
                capture_output=True,
                text=True,
                timeout=30,
            )
        self.assertEqual(result.returncode, 2)
        self.assertIn("already exists", result.stderr)


if __name__ == "__main__":
    unittest.main()
