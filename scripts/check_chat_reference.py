#!/usr/bin/env python3
"""Capture a disposable, explicitly synthetic conversation for visual verification."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import tempfile

from check_experience import capture, start_service, stop
from check_live_provider import create_fixture, post


MESSAGES = [
    ({"kind": "user"}, "Please fix the login regression and explain what changed."),
    ({"kind": "assistant"}, "I’ll inspect the login flow and reproduce the failing case before making a change."),
    ({"kind": "tool", "call_id": "visual-fixture-check", "operation": "run_tests", "exit_code": 0}, "VISUAL FIXTURE ONLY\nLogin regression suite: 12 passed.\nNo provider or test execution is established by this text."),
    ({"kind": "assistant"}, "The login flow now preserves your destination after authentication.\n\n**What changed**\n- The redirect stays attached to the sign-in request.\n- Expired sessions return to the page you were using.\n- The regression case is covered by the login check.\n\nThe implementation is ready for review. You can inspect the changes or ask me to refine the behavior."),
    ({"kind": "user"}, "Can you also make the error message clearer? Keep the existing behavior when a session expires."),
    ({"kind": "assistant"}, "Yes. I’ll keep the session behavior and update the message so it explains what happened and how to continue.\n\nFor example: **Your session expired. Sign in again to return to your previous page.**\n\nWould you like the same wording on mobile?"),
]


def seed_visual_messages(state, task):
    with sqlite3.connect(state / "deskbound.sqlite") as database:
        snapshot = json.loads(database.execute("SELECT json FROM state WHERE id=1").fetchone()[0])
        database.execute("DELETE FROM messages WHERE thread_id=?", (task["thread_id"],))
        for index, (kind, text) in enumerate(MESSAGES):
            snapshot["sequence"] += 1
            database.execute(
                "INSERT INTO messages(id,thread_id,task_id,sequence,kind,text,run_id) VALUES(?,?,?,?,?,?,?)",
                (f"visual-fixture-{index}", task["thread_id"], task["id"], snapshot["sequence"], json.dumps(kind), text, task["run_id"]),
            )
        database.execute("UPDATE state SET json=? WHERE id=1", (json.dumps(snapshot),))


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/release"))
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    binaries = args.bin_dir.resolve()
    environment = os.environ.copy()
    token = secrets.token_hex(32)
    environment["DESKBOUND_TOKEN"] = token
    report = {
        "scope": "Synthetic visual fixture in a disposable database; no provider turns, UI input, or claimed tool execution",
        "source_revision": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
        "binary_sha256": {name: hashlib.sha256((binaries / name).read_bytes()).hexdigest() for name in ["deskbound-desktop", "deskbound-service"]},
        "fixture_messages": len(MESSAGES), "captures": [],
    }
    with tempfile.TemporaryDirectory(prefix="deskbound-chat-visual-") as temporary:
        root = Path(temporary)
        project, state = root / "project", root / "state"
        create_fixture(project)
        with (args.output / "service.log").open("w") as log:
            service, url = start_service(binaries / "deskbound-service", state, environment, log)
            try:
                snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
                agent = next(agent for agent in snapshot["agents"] if agent["id"] == "builder")
                agent.update(runtime="codex", require_approval=True, name="Coding agent")
                post(url, token, {"type": "configure_agent", "configuration": agent})
                task = post(url, token, {"type": "delegate_task", "spec": {
                    "agent_id": "builder", "title": MESSAGES[0][1], "project_path": str(project),
                    "base_revision": None, "parent_task_id": None, "dependencies": [],
                }})["task"]
                post(url, token, {"type": "cancel_task", "task_id": task["id"], "cascade": False})
                stop(service)
                service.stdout.close()
                seed_visual_messages(state, task)
                service, url = start_service(binaries / "deskbound-service", state, environment, log)
                for width, height, scale in [(1280, 800, 1.), (1024, 768, 1.), (1280, 800, 1.25), (1500, 905, 1.)]:
                    report["captures"].append(capture(
                        binaries / "deskbound-desktop", url, environment, args.output, width, height,
                        ["--work", "--select-task", task["id"], "--ui-scale", str(scale)],
                        label=f"reference-chat-{scale}",
                    ))
                report["passed"] = True
            finally:
                stop(service)
                service.stdout.close()
    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(args.output / "report.json")


if __name__ == "__main__":
    main()
