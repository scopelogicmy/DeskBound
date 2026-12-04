import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import selectors
import shutil
import signal
import sqlite3
import subprocess
import sys
import time
from collections import Counter

import check_live_provider as live


MODEL = "gpt-6-luna"
WITNESS_PREFIX = "FIXTURE_EXPIRY_WITNESS_"
FINAL_MARKER = "CHIEF_RETRIEVAL_VERIFIED"
TURN_TIMEOUT_SECONDS = 120
MODE_TOOLS = {
    "composed": {"read_board", "get_job", "compose_evidence"},
    "sequential": {"read_board", "get_job", "search_evidence", "read_artifact"},
}


def workflow(url, token, command_type, **arguments):
    arguments["command_id"] = secrets.token_hex(16)
    result = live.post(url, token, {"type": "workflow", "command": {"type": command_type, **arguments}})
    if result.get("type") != "workflow":
        raise RuntimeError(f"Expected workflow response, received {result.get('type')}")
    return result["response"]


def codex_descendants(service):
    return {
        pid: name
        for pid, name in live.process_tree(service.pid).items()
        if "codex" in name.lower()
    }


def configure_profile(url, token, snapshot, agent_id, model, runtime, allow_shell):
    profile = next(agent for agent in snapshot["agents"] if agent["id"] == agent_id)
    profile.update(
        runtime=runtime,
        model=model,
        allow_edits=False,
        allow_shell=allow_shell,
        require_approval=(agent_id == "chief"),
    )
    live.post(url, token, {"type": "configure_agent", "configuration": profile})


def seed_scout(url, token, project, objective, report_path, report_text, report_marker):
    snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
    configure_profile(url, token, snapshot, "scout", "", "simulated", False)
    job_response = workflow(
        url,
        token,
        "create_job",
        draft={
            "objective_id": objective["id"],
            "title": "Capture fixture expiry evidence",
            "role": "scout",
            "dependencies": [],
            "spec_revision": None,
            "instructions": "Record the actual fixture report as evidence.",
            "review_of": None,
        },
    )
    job = job_response["job"]
    workflow(url, token, "ready_job", job_id=job["id"])
    started = workflow(url, token, "start_job", job_id=job["id"], agent_id="scout")["job"]
    task_id = started["owner_task_id"]
    credential = live.post(url, token, {"type": "session_credential", "task_id": task_id})["token"]
    stored = workflow(
        url,
        credential,
        "store_artifact",
        upload={
            "objective_id": objective["id"],
            "job_id": job["id"],
            "title": "Fixture session expiry report",
            "revision": "fixture-report-v1",
            "source": str(report_path),
            "text": report_text,
        },
    )
    artifact = stored["artifact"]
    live.post(
        url,
        token,
        {
            "type": "finish_task",
            "task_id": task_id,
            "success": True,
            "summary": "Fixture report captured as evidence",
            "revision": None,
        },
    )
    result = workflow(url, token, "get_job", job_id=job["id"])["job"]
    if result["state"]["state"] != "review":
        raise RuntimeError(f"Completed Scout work did not remain in review: {result['state']}")
    if artifact["id"] == "" or report_marker not in report_text:
        raise RuntimeError("Scout fixture evidence was not stored")
    return {"job_id": job["id"], "task_id": task_id, "artifact_id": artifact["id"]}


def wait_for_chief_approval(url, token, task_id):
    task, snapshot = live.wait_for_task(
        url,
        token,
        task_id,
        40,
        lambda item, state: item["state"]["status"] == "awaiting_approval"
        and any(approval["task_id"] == task_id for approval in state["approvals"]),
    )
    approval = next(item for item in snapshot["approvals"] if item["task_id"] == task_id)
    return task, approval


def run_provider(url, token, project, output, service, service_binary, codex_binary, report_path, witness, timeout, mode):
    snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
    configure_profile(url, token, snapshot, "chief", MODEL, "codex", True)
    objective_response = workflow(
        url,
        token,
        "create_objective",
        request={
            "goal": (
                "Find and report the session expiry fact from the fixture's stored evidence. "
                "Use only read_board, get_job, and compose_evidence. First read this objective's board "
                "and get the Scout job, then call compose_evidence with two steps: search_evidence for "
                "the scoped query expiry with limit 1, then read_search_hit for hit 0 of step 0 with "
                "limit 4096. Return only the read step. Do not create or start jobs, call any other "
                "tools, run commands, or edit files. In the final answer, state the expiry fact and "
                "reproduce the retrieval witness exactly, followed by CHIEF_RETRIEVAL_VERIFIED."
                if mode == "composed"
                else "Find and report the session expiry fact from the fixture's stored evidence. Use only read_board, get_job, search_evidence, and read_artifact. First read this objective's board and get the Scout job, then call search_evidence for expiry with limit 1. Use read_artifact on the first hit's artifact reference at offset 0 with limit 4096. Do not create or start jobs, call any other tools, run commands, or edit files. In the final answer, state the expiry fact and reproduce the retrieval witness exactly, followed by CHIEF_RETRIEVAL_VERIFIED."
            ),
            "project_path": str(project.resolve()),
            "boundary": {
                "budget_units": 2,
                "deadline": None,
                "approval_rules": ["Ask before publishing, sending, purchasing, or changing production"],
                "correction_limit": 1,
            },
        },
    )
    objective = objective_response["objective"]
    chief_task_id = objective["chief_task_id"]
    awaiting, launch_approval = wait_for_chief_approval(url, token, chief_task_id)
    descendants_before_approval = codex_descendants(service)
    if descendants_before_approval:
        raise RuntimeError(f"Chief Codex process existed before launch approval: {descendants_before_approval}")

    report_text = report_path.read_text()
    scout = seed_scout(url, token, project, objective, report_path, report_text, witness)
    descendants_after_scout = codex_descendants(service)
    if descendants_after_scout:
        raise RuntimeError(f"Simulated Scout unexpectedly launched a native provider: {descendants_after_scout}")
    before_provider = live.post(url, token, {"type": "snapshot"})["snapshot"]
    task_ids_before = {task["id"] for task in before_provider["tasks"]}
    if task_ids_before != {chief_task_id, scout["task_id"]}:
        raise RuntimeError(f"Unexpected tasks existed before the Chief launch: {task_ids_before}")

    live.post(url, token, {"type": "resolve_approval", "approval_id": launch_approval["id"], "allow": True})
    current, _ = live.wait_for_task(
        url,
        token,
        chief_task_id,
        timeout,
        lambda item, _: item["state"]["status"] in live.TERMINAL_STATES,
    )
    if current["state"]["status"] != "completed":
        raise RuntimeError(f"Native Chief turn did not complete: {current['state']}")
    if current.get("configuration", {}).get("runtime") != "codex" or current.get("configuration", {}).get("model") != MODEL:
        raise RuntimeError("Chief task did not use the configured native Codex model")

    database_path = output / "state" / "deskbound.sqlite"
    audited_tools = live.audit_tools(database_path, chief_task_id)
    required_tools = MODE_TOOLS[mode]
    if not required_tools.issubset(set(audited_tools)):
        raise RuntimeError(f"Expected audited {mode} retrieval calls, observed {audited_tools}")
    unexpected_tools = set(audited_tools) - required_tools
    if unexpected_tools:
        raise RuntimeError(f"Chief called tools outside the read-only retrieval flow: {sorted(unexpected_tools)}")
    messages = live.read_thread(url, token, current["thread_id"])
    assistant_text = "\n".join(
        message.get("text", "")
        for message in messages
        if message.get("kind", {}).get("kind") == "assistant"
    )
    if witness not in assistant_text or FINAL_MARKER not in assistant_text:
        raise RuntimeError("Chief final answer did not include the retrieved fixture witness and verification marker")
    command_events = [message for message in messages if message.get("kind", {}).get("operation") == "commandExecution"]
    if command_events:
        raise RuntimeError(f"Chief used a native command tool despite the read-only prompt: {command_events}")
    final_snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
    task_ids_after = {task["id"] for task in final_snapshot["tasks"]}
    if task_ids_after != task_ids_before:
        raise RuntimeError(f"Chief unexpectedly launched another task: {task_ids_after - task_ids_before}")
    board = workflow(url, token, "read_board", objective_id=objective["id"], offset=0, limit=20)
    if [job["id"] for job in board["jobs"]] != [scout["job_id"]]:
        raise RuntimeError(f"Chief created or launched additional workflow jobs: {board['jobs']}")
    if subprocess.check_output(["git", "status", "--porcelain"], cwd=project, text=True).strip():
        raise RuntimeError("The native Chief changed the disposable project fixture")
    usage = live.post(url, token, {"type": "read_provider_usage", "task_id": chief_task_id})
    provider_usage = usage.get("records", [])
    with sqlite3.connect(database_path) as database:
        columns = {row[1] for row in database.execute("PRAGMA table_info(mcp_calls)")}
        if "response_bytes" in columns:
            response_bytes = database.execute(
                "SELECT SUM(response_bytes) FROM mcp_calls WHERE task_id=?", [chief_task_id]
            ).fetchone()[0] or 0
        else:
            response_bytes = None
    provider_processes_after = codex_descendants(service)
    if provider_processes_after:
        raise RuntimeError(f"Codex descendants survived the completed Chief turn: {provider_processes_after}")

    report = {
        "scope": "One native Codex Chief turn through the installed service MCP route; scripted Scout evidence only; no claim of general provider compatibility.",
        "platform": {"system": sys.platform, "release": os.uname().release if hasattr(os, "uname") else "unknown"},
        "model": MODEL,
        "mode": mode,
        "model_turns": 1,
        "model_calls": "unknown",
        "service_binary_sha256": hashlib.sha256(service_binary.read_bytes()).hexdigest(),
        "codex_executable": str(codex_binary),
        "codex_executable_sha256": hashlib.sha256(codex_binary.read_bytes()).hexdigest(),
        "objective_id": objective["id"],
        "chief_task_id": chief_task_id,
        "chief_state": current["state"],
        "launch_approval_state": awaiting["state"],
        "seeded_scout": scout,
        "audited_mcp_tools": audited_tools,
        "mcp_call_counts_by_tool": dict(Counter(audited_tools)),
        "mcp_call_count": len(audited_tools),
        "mcp_response_bytes_total": response_bytes,
        "fixture_report_sha256": hashlib.sha256(report_text.encode()).hexdigest(),
        "fixture_witness_observed": witness in assistant_text,
        "provider_usage_records": provider_usage,
        "codex_processes_after_completion": provider_processes_after,
        "native_command_events": command_events,
        "remaining_task_ids": sorted(task_ids_after),
    }
    (output / "chief-provider.json").write_text(json.dumps(report, indent=2) + "\n")
    return report


def main():
    parser = argparse.ArgumentParser(description="Verify one real Codex Chief evidence-retrieval turn")
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--timeout", type=int, default=TURN_TIMEOUT_SECONDS)
    parser.add_argument("--mode", choices=sorted(MODE_TOOLS), default="composed")
    args = parser.parse_args()
    if args.timeout < 1 or args.timeout > TURN_TIMEOUT_SECONDS:
        parser.error(f"--timeout must be between 1 and {TURN_TIMEOUT_SECONDS} seconds")
    args.output.mkdir(parents=True, exist_ok=False)
    project = args.output / "project"
    live.create_fixture(project)
    witness = WITNESS_PREFIX + secrets.token_hex(8).upper()
    report_path = project / "session-expiry-report.md"
    report_text = f"Fixture finding: the session expires after thirty seconds.\nRetrieval witness: {witness}\n"
    report_path.write_text(report_text)
    subprocess.run(["git", "add", report_path.name], cwd=project, check=True, stdout=subprocess.DEVNULL)
    subprocess.run(["git", "commit", "-m", "test: add session expiry evidence"], cwd=project, check=True, stdout=subprocess.DEVNULL)
    service_binary = (args.bin_dir / "deskbound-service").resolve()
    codex_path = shutil.which("codex")
    if codex_path is None:
        raise RuntimeError("The installed Codex executable was not found on PATH")
    codex_binary = Path(codex_path).resolve()
    token = secrets.token_hex(32)
    environment = os.environ.copy()
    environment["DESKBOUND_TOKEN"] = token
    service = None
    try:
        with (args.output / "service.log").open("w") as log:
            service = subprocess.Popen(
                [str(service_binary), "--data-dir", str(args.output / "state"), "--port", "0"],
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
            report = run_provider(url, token, project, args.output, service, service_binary, codex_binary, report_path, witness, args.timeout, args.mode)
            print(json.dumps({"state": report["chief_state"], "audit": str(args.output / "chief-provider.json")}, indent=2))
    finally:
        if service is not None:
            tracked = getattr(service, "deskbound_tracked_processes", {})
            tracked.update({pid: live.process_identity(pid) for pid in live.process_tree(service.pid)})
            service.terminate()
            try:
                service.wait(timeout=5)
            except subprocess.TimeoutExpired:
                service.kill()
                service.wait(timeout=5)
            deadline = time.monotonic() + 10
            while time.monotonic() < deadline and live.surviving_processes(tracked):
                time.sleep(0.2)
            remaining = live.surviving_processes(tracked)
            if remaining:
                for pid in remaining:
                    try:
                        os.kill(pid, signal.SIGTERM)
                    except ProcessLookupError:
                        pass
                cleanup_deadline = time.monotonic() + 2
                while time.monotonic() < cleanup_deadline and live.surviving_processes(remaining):
                    time.sleep(0.1)
                for pid in live.surviving_processes(remaining):
                    try:
                        os.kill(pid, signal.SIGKILL)
                    except ProcessLookupError:
                        pass
                raise RuntimeError(f"Owned provider processes survived service shutdown and required cleanup: {remaining}")
            if service.stdout:
                service.stdout.close()


if __name__ == "__main__":
    main()
