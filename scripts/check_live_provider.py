import argparse
import json
import os
from pathlib import Path
import secrets
import sqlite3
import selectors
import subprocess
import time
import urllib.request


def post(url, token, command):
    payload = json.dumps({"command_id": secrets.token_hex(16), "command": command}).encode()
    request = urllib.request.Request(url + "/rpc", payload, {"Authorization": "Bearer " + token, "Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=10) as response:
        result = json.load(response)["result"]
    if "Err" in result:
        raise RuntimeError(result["Err"]["message"])
    return result["Ok"]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    project = args.output / "project"
    project.mkdir()
    (project / "README.md").write_text("# DeskBound live connection smoke test\n")
    for command in [["init", "-b", "main"], ["config", "user.name", "DeskBound test"], ["config", "user.email", "test@deskbound.invalid"], ["add", "README.md"], ["commit", "-m", "test: seed provider connection fixture"]]:
        subprocess.run(["git", *command], cwd=project, check=True, stdout=subprocess.DEVNULL)
    token = secrets.token_hex(32)
    env = os.environ.copy()
    env["DESKBOUND_TOKEN"] = token
    with (args.output / "service.log").open("w") as log:
        service = subprocess.Popen([str(args.bin_dir / "deskbound-service"), "--data-dir", str(args.output / "state"), "--port", "0"], stdout=subprocess.PIPE, stderr=log, env=env, text=True)
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(service.stdout, selectors.EVENT_READ)
                if not selector.select(10):
                    raise RuntimeError("Service startup timed out")
                url = service.stdout.readline().strip().split(" at ", 1)[1]
            snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
            configuration = next(agent for agent in snapshot["agents"] if agent["id"] == "builder")
            configuration.update(id="provider-smoke", name="Provider smoke", runtime="codex", model="gpt-6-luna", allow_edits=False, allow_shell=True, require_approval=False)
            post(url, token, {"type": "configure_agent", "configuration": configuration})
            task = post(url, token, {"type": "delegate_task", "spec": {"agent_id": configuration["id"], "title": "Connection smoke test only. Do not edit files, run shell commands, or delegate. Call the DeskBound MCP read_task tool exactly once with a unique command_id and command {\"type\":\"snapshot\"}, then reply CONNECTION_VERIFIED. Do not call finish_task.", "project_path": str(project.resolve()), "parent_task_id": None, "dependencies": [], "base_revision": None}})["task"]
            started = time.monotonic()
            while time.monotonic() - started < 90:
                snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
                current = next(item for item in snapshot["tasks"] if item["id"] == task["id"])
                if current["state"]["status"] in ["completed", "failed", "cancelled", "interrupted"]:
                    messages = post(url, token, {"type": "read_thread", "thread_id": task["thread_id"], "before": None, "limit": 100, "search": ""})["messages"]
                    with sqlite3.connect(args.output / "state" / "deskbound.sqlite") as database:
                        tool_calls = database.execute("SELECT tool FROM mcp_calls WHERE task_id=?", [task["id"]]).fetchall()
                    report = {"observed_mcp_tools": [row[0] for row in tool_calls], "task": current, "messages": messages, "scope": "One live model turn through the installed Codex app-server. Check tool evidence separately from claimed assistant text."}
                    (args.output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
                    print(json.dumps({"state": current["state"], "messages": len(messages)}, indent=2))
                    if current["state"]["status"] != "completed":
                        raise RuntimeError("Live provider turn did not complete")
                    if report["observed_mcp_tools"].count("read_task") != 1:
                        raise RuntimeError("Model completed but no DeskBound read_task call was observed")
                    return
                time.sleep(0.2)
            post(url, token, {"type": "cancel_task", "task_id": task["id"], "cascade": True})
            raise RuntimeError("Live provider smoke timed out and was cancelled")
        finally:
            service.terminate()
            service.wait(timeout=5)


if __name__ == "__main__":
    main()
