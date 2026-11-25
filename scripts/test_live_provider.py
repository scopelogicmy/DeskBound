import os
import signal
import subprocess
import sys
import time
import unittest

from check_live_provider import process_identity, process_tree, surviving_processes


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
