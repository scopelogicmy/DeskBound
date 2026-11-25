import hashlib
import os
from pathlib import Path
import signal
import subprocess
import sys
import tempfile
import time
import unittest

from check_live_provider import (
    PROVENANCE_MARKER,
    PROVENANCE_SKILL,
    create_fixture,
    process_identity,
    process_tree,
    surviving_processes,
    validate_provenance,
)


class ProvenanceFixtureTests(unittest.TestCase):
    def test_fixture_commits_skill_and_validator_checks_actual_bytes(self):
        with tempfile.TemporaryDirectory() as directory:
            project = Path(directory) / "project"
            create_fixture(project, verify_provenance=True)
            skill_bytes = (project / PROVENANCE_SKILL).read_bytes()
            self.assertIn(PROVENANCE_MARKER.encode(), skill_bytes)
            committed = subprocess.check_output(["git", "ls-tree", "-r", "--name-only", "HEAD"], cwd=project, text=True)
            self.assertIn("AGENTS.md", committed.splitlines())
            self.assertIn(PROVENANCE_SKILL, committed.splitlines())
            task = {
                "configuration_revision": "revision-1",
                "worktree_path": str(project),
                "configuration_provenance": {
                    "configuration_revision": "revision-1",
                    "sources": [{"path": str(project / PROVENANCE_SKILL), "hash": hashlib.sha256(skill_bytes).hexdigest(), "kind": "skill"}],
                    "limitations": ["Prompt visibility is unavailable."],
                },
            }
            evidence = validate_provenance(task, project)
            self.assertEqual(evidence["actual_sha256"], task["configuration_provenance"]["sources"][0]["hash"])
            task["configuration_provenance"]["configuration_revision"] = "different-revision"
            with self.assertRaisesRegex(RuntimeError, "revision"):
                validate_provenance(task, project)


class ProcessEvidenceTests(unittest.TestCase):
    def test_reparented_child_remains_detectable(self):
        parent = subprocess.Popen(
            [sys.executable, "-c", "import subprocess,sys,time; child=subprocess.Popen([sys.executable,'-c','import time; time.sleep(30)'],stdout=subprocess.DEVNULL,stderr=subprocess.DEVNULL); print(child.pid,flush=True); time.sleep(0.5)"],
            stdout=subprocess.PIPE,
            text=True,
        )
        tracked = {}
        try:
            pid = int(parent.stdout.readline())
            identity = process_identity(pid)
            self.assertIsNotNone(identity)
            tracked[pid] = identity
            parent.wait(timeout=5)
            self.assertNotIn(pid, process_tree(parent.pid))
            self.assertIn(pid, surviving_processes(tracked))
            self.assertNotIn(pid, surviving_processes({pid: {"started": "different process", "command": "different"}}))
        finally:
            for pid in surviving_processes(tracked):
                try:
                    os.kill(pid, signal.SIGTERM)
                except ProcessLookupError:
                    pass
            if parent.poll() is None:
                parent.kill()
                parent.wait(timeout=5)
            parent.stdout.close()
            deadline = time.monotonic() + 3
            while time.monotonic() < deadline and surviving_processes(tracked):
                time.sleep(0.05)
            for pid in surviving_processes(tracked):
                os.kill(pid, signal.SIGKILL)


if __name__ == "__main__":
    unittest.main()
