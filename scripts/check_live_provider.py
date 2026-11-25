import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import selectors
import signal
import sqlite3
import subprocess
import time
import urllib.request


TERMINAL_STATES = {"completed", "failed", "cancelled", "interrupted"}
PROVENANCE_SKILL = ".agents/skills/provenance/SKILL.md"
PROVENANCE_MARKER = "SKILL_CONTEXT_VERIFIED"


def post(url, token, command):
    payload = json.dumps({"command_id": secrets.token_hex(16), "command": command}).encode()
    request = urllib.request.Request(
        url + "/rpc",
        payload,
        {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=10) as response:
        result = json.load(response)["result"]
    if "Err" in result:
        raise RuntimeError(result["Err"]["message"])
    return result["Ok"]


def process_tree(root_pid):
    processes = {}
    output = subprocess.check_output(["ps", "-axo", "pid=,ppid=,comm="], text=True)
    for line in output.splitlines():
        fields = line.strip().split(None, 2)
        if len(fields) == 3:
            processes[int(fields[0])] = (int(fields[1]), fields[2])
    descendants = {}
    changed = True
    while changed:
        changed = False
        for pid, (parent, name) in processes.items():
            if parent == root_pid or parent in descendants:
                if pid not in descendants:
                    descendants[pid] = name
                    changed = True
    return descendants


def process_identity(pid):
    observed = subprocess.run(["ps", "-p", str(pid), "-o", "lstart=", "-o", "stat=", "-o", "comm="], capture_output=True, text=True)
    fields = observed.stdout.strip().split(None, 6)
    if observed.returncode or len(fields) != 7 or "Z" in fields[5]:
        return None
    return {"started": " ".join(fields[:5]), "command": fields[6]}


def surviving_processes(tracked):
    return {pid: identity for pid, identity in tracked.items() if identity is not None and process_identity(pid) == identity}


def create_fixture(path, verify_provenance=False):
    path.mkdir()
    (path / "README.md").write_text("# DeskBound live provider lifecycle fixture\n")
    if verify_provenance:
        (path / "AGENTS.md").write_text("Use the repository's selected skill when completing the task.\n")
        skill = path / PROVENANCE_SKILL
        skill.parent.mkdir(parents=True)
        skill.write_text(
            f"For the final assistant text, include the exact marker {PROVENANCE_MARKER}. "
            "Do not add tool calls to satisfy this instruction.\n"
        )
    files = ["README.md"]
    if verify_provenance:
        files.extend(["AGENTS.md", PROVENANCE_SKILL])
    commands = [
        ["init", "-b", "main"],
        ["config", "user.name", "DeskBound test"],
        ["config", "user.email", "test@deskbound.invalid"],
        ["add", *files],
        ["commit", "-m", "test: seed provider lifecycle fixture"],
    ]
    for command in commands:
        subprocess.run(["git", *command], cwd=path, check=True, stdout=subprocess.DEVNULL)


def wait_for_task(url, token, task_id, timeout, predicate):
    deadline = time.monotonic() + timeout
    latest = None
    while time.monotonic() < deadline:
        snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
        latest = next(item for item in snapshot["tasks"] if item["id"] == task_id)
        if predicate(latest, snapshot):
            return latest, snapshot
        time.sleep(0.2)
    raise TimeoutError(f"Timed out waiting for task {task_id}; last state: {latest}")


def create_task(url, token, project, agent_id, title, require_approval, verify_provenance=False):
    snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
    configuration = next(agent for agent in snapshot["agents"] if agent["id"] == "builder")
    configuration.update(
        id=agent_id,
        name=f"Live provider {agent_id}",
        runtime="codex",
        model="gpt-6-luna",
        allow_edits=False,
        allow_shell=True,
        require_approval=require_approval,
        skills=[PROVENANCE_SKILL] if verify_provenance else configuration.get("skills", []),
    )
    post(url, token, {"type": "configure_agent", "configuration": configuration})
    return post(
        url,
        token,
        {
            "type": "delegate_task",
            "spec": {
                "agent_id": agent_id,
                "title": title,
                "project_path": str(project.resolve()),
                "parent_task_id": None,
                "dependencies": [],
                "base_revision": None,
            },
        },
    )["task"]


def audit_tools(database_path, task_id):
    with sqlite3.connect(database_path) as database:
        return [row[0] for row in database.execute("SELECT tool FROM mcp_calls WHERE task_id=?", [task_id])]


def read_thread(url, token, thread_id):
    return post(
        url,
        token,
        {"type": "read_thread", "thread_id": thread_id, "before": None, "limit": 100, "search": ""},
    )["messages"]


def validate_provenance(task, project):
    provenance = task.get("configuration_provenance")
    if not provenance:
        raise RuntimeError("Completed task did not retain configuration provenance")
    if provenance.get("configuration_revision") != task.get("configuration_revision"):
        raise RuntimeError("Provenance configuration revision did not match the frozen task revision")
    if not provenance.get("limitations"):
        raise RuntimeError("Configuration provenance did not report its limitations")
    workspace = Path(task.get("worktree_path") or "").resolve()
    expected = (workspace / PROVENANCE_SKILL).resolve()
    sources = [
        source
        for source in provenance.get("sources", [])
        if source.get("kind") == "skill" and Path(source.get("path", "")).resolve() == expected
    ]
    if len(sources) != 1:
        raise RuntimeError(f"Expected one selected-skill provenance source at {expected}; found {sources}")
    actual = expected.read_bytes()
    fixture_bytes = (project / PROVENANCE_SKILL).read_bytes()
    actual_hash = hashlib.sha256(actual).hexdigest()
    if actual != fixture_bytes or sources[0].get("hash") != actual_hash:
        raise RuntimeError("Selected-skill provenance hash did not match the actual disposable fixture bytes")
    return {"configuration_revision": provenance["configuration_revision"], "source": sources[0], "actual_sha256": actual_hash, "limitations": provenance["limitations"]}


def run_smoke(url, token, project, output, service, require_approval=False, verify_provenance=False):
    task_prompt = "Run the native shell command `pwd`, then call the DeskBound MCP read_task tool exactly once with a unique command_id and command {\"type\":\"snapshot\"}. Do not edit files or delegate. Then reply CONNECTION_VERIFIED. Do not call finish_task."
    if verify_provenance:
        task_prompt += f" Include {PROVENANCE_MARKER} in your final assistant text."
    task = create_task(
        url,
        token,
        project,
        "provider-smoke",
        task_prompt,
        require_approval,
        verify_provenance,
    )
    approval_evidence = None
    if require_approval:
        awaiting, snapshot = wait_for_task(
            url,
            token,
            task["id"],
            30,
            lambda item, state: item["state"]["status"] == "awaiting_approval"
            and any(approval["task_id"] == task["id"] for approval in state["approvals"]),
        )
        before_approval_processes = process_tree(service.pid)
        approval = next(item for item in snapshot["approvals"] if item["task_id"] == task["id"])
        if before_approval_processes:
            raise RuntimeError(f"Provider process existed before launch approval: {before_approval_processes}")
        post(url, token, {"type": "resolve_approval", "approval_id": approval["id"], "allow": True})
        approval_evidence = {
            "awaiting_state": awaiting["state"],
            "approval": approval,
            "service_descendant_processes_before_acceptance": before_approval_processes,
        }
    current, _ = wait_for_task(
        url, token, task["id"], 120, lambda item, _: item["state"]["status"] in TERMINAL_STATES
    )
    tools = audit_tools(output / "state" / "deskbound.sqlite", task["id"])
    messages = read_thread(url, token, task["thread_id"])
    native_commands = [
        message
        for message in messages
        if message.get("kind", {}).get("operation") == "commandExecution"
    ]
    report = {
        "approval_acceptance": approval_evidence,
        "task": current,
        "observed_mcp_tools": tools,
        "native_command_events": native_commands,
        "messages": messages,
        "processes_after_completion": process_tree(service.pid),
        "scope": "Actual installed Codex app-server, audited DeskBound callback, and recorded native process/tool evidence.",
    }
    if verify_provenance:
        report["configuration_provenance_evidence"] = validate_provenance(current, project)
        report["skill_marker_observed"] = any(PROVENANCE_MARKER in message.get("text", "") for message in messages)
        if not report["skill_marker_observed"]:
            raise RuntimeError(f"Final assistant text did not include {PROVENANCE_MARKER}")
    (output / "smoke.json").write_text(json.dumps(report, indent=2) + "\n")
    if current["state"]["status"] != "completed":
        raise RuntimeError(f"Live provider turn failed: {current['state']}")
    if tools.count("read_task") != 1:
        raise RuntimeError(f"Expected one audited read_task callback, observed {tools}")
    if not any(message.get("kind", {}).get("exit_code") == 0 for message in native_commands):
        raise RuntimeError("Provider completed without a successful native commandExecution event")
    if report["processes_after_completion"]:
        raise RuntimeError("Provider descendants remained after normal completion")
    if not any("pwd" in message.get("text", "") for message in native_commands):
        raise RuntimeError("No native commandExecution event contained the requested pwd command")
    return report


def run_cancellation(url, token, project, output, service):
    cancellation = create_task(
        url,
        token,
        project,
        "provider-cancellation",
        "Run the native shell command `sleep 45` and keep the task active until it finishes. Do not call DeskBound tools or finish_task.",
        False,
    )
    active_deadline = time.monotonic() + 60
    active = None
    while time.monotonic() < active_deadline:
        current = post(url, token, {"type": "snapshot"})["snapshot"]
        active = next(item for item in current["tasks"] if item["id"] == cancellation["id"])
        descendants = process_tree(service.pid)
        thread = read_thread(url, token, cancellation["thread_id"])
        has_sleep = any("sleep" in name for name in descendants.values())
        has_command = any(
            message.get("kind", {}).get("operation") == "commandExecution"
            and "sleep" in message.get("text", "")
            for message in thread
        )
        if active["state"]["status"] == "running" and has_sleep and has_command:
            break
        if active["state"]["status"] in TERMINAL_STATES:
            raise RuntimeError(f"Cancellation task finished before active process was observed: {active}")
        time.sleep(0.25)
    else:
        raise TimeoutError(f"Did not observe active native sleep command: task={active}, processes={descendants}")
    tracked = {pid: process_identity(pid) for pid in descendants}
    service.deskbound_tracked_processes = tracked
    before_cancel = {"tracked_process_identities": tracked, "task": active, "service_descendant_processes": descendants, "native_tool_events": thread}
    post(url, token, {"type": "cancel_task", "task_id": cancellation["id"], "cascade": True})
    cancelled, _ = wait_for_task(
        url,
        token,
        cancellation["id"],
        30,
        lambda item, _: item["state"]["status"] in TERMINAL_STATES,
    )
    deadline = time.monotonic() + 10
    after = surviving_processes(tracked)
    while time.monotonic() < deadline and after:
        time.sleep(0.2)
        after = surviving_processes(tracked)
    evidence = {
        "active_cancellation": {
            "before_cancel": before_cancel,
            "final_task": cancelled,
            "service_descendant_processes_after_cancel": after,
        }
    }
    (output / "cancellation.json").write_text(json.dumps(evidence, indent=2) + "\n")
    if cancelled["state"]["status"] != "cancelled":
        raise RuntimeError(f"Active provider task did not become cancelled: {cancelled['state']}")
    if after:
        raise RuntimeError(f"Provider descendants remained after cancellation: {after}")
    return evidence


def run_lifecycle(url, token, project, output, service):
    evidence_path = output / "lifecycle.json"
    denied = create_task(
        url,
        token,
        project,
        "provider-denial",
        "Do not execute. This launch must be denied before Codex starts.",
        True,
    )
    awaiting, snapshot = wait_for_task(
        url,
        token,
        denied["id"],
        30,
        lambda item, state: item["state"]["status"] == "awaiting_approval"
        and any(approval["task_id"] == denied["id"] for approval in state["approvals"]),
    )
    approval = next(item for item in snapshot["approvals"] if item["task_id"] == denied["id"])
    post(url, token, {"type": "resolve_approval", "approval_id": approval["id"], "allow": False})
    denied_result, _ = wait_for_task(
        url, token, denied["id"], 20, lambda item, _: item["state"]["status"] in TERMINAL_STATES
    )
    denied_processes = process_tree(service.pid)
    evidence = {
        "approval_denial": {
            "awaiting_state": awaiting["state"],
            "approval": approval,
            "final_task": denied_result,
            "mcp_audit": audit_tools(output / "state" / "deskbound.sqlite", denied["id"]),
            "service_descendant_processes": denied_processes,
        }
    }
    evidence_path.write_text(json.dumps(evidence, indent=2) + "\n")
    if denied_result["state"]["status"] != "failed":
        raise RuntimeError(f"Denied launch did not fail as expected: {denied_result['state']}")
    if denied_processes:
        raise RuntimeError(f"A service child process existed after denied launch: {denied_processes}")

    evidence["approval_acceptance_and_callback"] = run_smoke(
        url, token, project, output, service, require_approval=True
    )
    evidence_path.write_text(json.dumps(evidence, indent=2) + "\n")
    cancellation = run_cancellation(url, token, project, output, service)
    evidence["active_cancellation"] = cancellation["active_cancellation"]
    evidence_path.write_text(json.dumps(evidence, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    modes = parser.add_mutually_exclusive_group()
    modes.add_argument("--lifecycle", action="store_true")
    modes.add_argument("--cancellation-only", action="store_true")
    modes.add_argument("--acceptance-only", action="store_true")
    parser.add_argument("--verify-provenance", action="store_true")
    args = parser.parse_args()
    if args.verify_provenance and (args.lifecycle or args.cancellation_only):
        parser.error("--verify-provenance is available with smoke and acceptance-only modes")
    args.output.mkdir(parents=True, exist_ok=False)
    project = args.output / "project"
    create_fixture(project, args.verify_provenance)
    token = secrets.token_hex(32)
    environment = os.environ.copy()
    environment["DESKBOUND_TOKEN"] = token
    service = None
    try:
        with (args.output / "service.log").open("w") as log:
            service = subprocess.Popen(
                [str(args.bin_dir / "deskbound-service"), "--data-dir", str(args.output / "state"), "--port", "0"],
                stdout=subprocess.PIPE,
                stderr=log,
                env=environment,
                text=True,
            )
            with selectors.DefaultSelector() as selector:
                selector.register(service.stdout, selectors.EVENT_READ)
                if not selector.select(15):
                    raise RuntimeError("Service startup timed out")
                startup = service.stdout.readline().strip()
            if " at " not in startup:
                raise RuntimeError(f"Unexpected service startup output: {startup}")
            url = startup.split(" at ", 1)[1]
            if args.lifecycle:
                run_lifecycle(url, token, project, args.output, service)
                print(json.dumps({"lifecycle": "passed", "evidence": str(args.output / "lifecycle.json")}, indent=2))
            elif args.cancellation_only:
                run_cancellation(url, token, project, args.output, service)
                print(json.dumps({"cancellation": "passed", "evidence": str(args.output / "cancellation.json")}, indent=2))
            elif args.acceptance_only:
                report = run_smoke(url, token, project, args.output, service, require_approval=True, verify_provenance=args.verify_provenance)
                print(json.dumps({"state": report["task"]["state"], "evidence": str(args.output / "smoke.json")}, indent=2))
            else:
                report = run_smoke(url, token, project, args.output, service, verify_provenance=args.verify_provenance)
                print(json.dumps({"state": report["task"]["state"], "messages": len(report["messages"])}, indent=2))
    finally:
        if service is not None:
            tracked = getattr(service, "deskbound_tracked_processes", {})
            tracked.update({pid: process_identity(pid) for pid in process_tree(service.pid)})
            service.terminate()
            try:
                service.wait(timeout=5)
            except subprocess.TimeoutExpired:
                service.kill()
                service.wait(timeout=5)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline and surviving_processes(tracked):
                time.sleep(0.2)
            remaining = surviving_processes(tracked)
            if remaining:
                for pid in remaining:
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                cleanup_deadline = time.monotonic() + 2
                while time.monotonic() < cleanup_deadline and surviving_processes(remaining):
                    time.sleep(0.1)
                for pid in surviving_processes(remaining):
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                raise RuntimeError(f"Owned provider processes survived service shutdown and required explicit cleanup: {remaining}")
            if service.stdout:
                service.stdout.close()


if __name__ == "__main__":
    main()
