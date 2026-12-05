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
import sys
import time

import check_live_provider as live


MODEL = "gpt-6-luna"
TIMEOUT_SECONDS = 180
WITNESS_PREFIX = "FIXTURE_JOURNEY_WITNESS_"
FINAL_MARKER = "CHIEF_SCOUT_CHIEF_VERIFIED"
MAX_PROVIDER_STARTS = 4


def workflow(url, token, command_type, **arguments):
    result = live.post(
        url,
        token,
        {"type": "workflow", "command": {"type": command_type, **arguments}},
    )
    if result.get("type") != "workflow":
        raise RuntimeError(f"Expected workflow response, received {result.get('type')}")
    return result["response"]


def configure(url, token, snapshot, agent_id):
    profile = next(agent for agent in snapshot["agents"] if agent["id"] == agent_id)
    profile.update(
        runtime="codex",
        model=MODEL,
        allow_edits=False,
        allow_shell=True,
        require_approval=False,
    )
    live.post(url, token, {"type": "configure_agent", "configuration": profile})


def process_names(service):
    return {
        pid: name
        for pid, name in live.process_tree(service.pid).items()
        if "codex" in name.lower()
    }


def wait_until(url, token, output, service, timeout, predicate):
    deadline = time.monotonic() + timeout
    latest = None
    while time.monotonic() < deadline:
        latest = live.post(url, token, {"type": "snapshot"})["snapshot"]
        if predicate(latest):
            return latest
        if service.poll() is not None:
            raise RuntimeError(f"Service exited while waiting; see {output / 'service.log'}")
        time.sleep(0.25)
    (output / "timeout-snapshot.json").write_text(json.dumps(latest, indent=2))
    raise TimeoutError(f"Journey exceeded {timeout} seconds; see timeout-snapshot.json")


def chief_tasks(snapshot, thread_id):
    return [
        task
        for task in snapshot["tasks"]
        if task["thread_id"] == thread_id
        and task.get("configuration", {}).get("role") == "chief"
    ]


def main():
    parser = argparse.ArgumentParser(
        description="Verify one native Chief-to-Scout-to-Chief evidence journey"
    )
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=Path("target/debug"))
    parser.add_argument("--timeout", type=int, default=TIMEOUT_SECONDS)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    project = args.output / "project"
    project.mkdir()
    report_path = project / "session-expiry-report.md"
    witness = WITNESS_PREFIX + secrets.token_hex(12).upper()
    report_text = (
        "Session report: this session expires after thirty seconds.\n"
        f"Retrieval witness: {witness}\n"
    )
    report_path.write_text(report_text)
    for command in (
        ["init", "-b", "main"],
        ["config", "user.name", "DeskBound journey fixture"],
        ["config", "user.email", "journey@deskbound.invalid"],
        ["add", report_path.name],
        ["commit", "-m", "test: seed expiry report"],
    ):
        subprocess.run(["git", *command], cwd=project, check=True, stdout=subprocess.DEVNULL)

    service_binary = (args.bin_dir / "deskbound-service").resolve()
    codex_path = subprocess.run(
        ["which", "codex"], check=True, capture_output=True, text=True
    ).stdout.strip()
    if not codex_path:
        raise RuntimeError("The installed Codex executable was not found on PATH")
    codex_binary = Path(codex_path).resolve()
    token = secrets.token_hex(32)
    environment = os.environ.copy()
    environment["DESKBOUND_TOKEN"] = token
    service = None
    created_task_ids = set()
    url = None
    report = None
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
                    raise TimeoutError("Service startup timed out")
                startup = service.stdout.readline().strip()
            if " at " not in startup:
                raise RuntimeError(f"Unexpected service startup output: {startup}")
            url = startup.split(" at ", 1)[1]

            snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
            configure(url, token, snapshot, "chief")
            snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
            configure(url, token, snapshot, "scout")
            created = workflow(
                url,
                token,
                "create_objective",
                request={
                    "goal": (
                        "Verify the exact session expiry finding and retrieval witness in the "
                        "committed session-expiry-report.md evidence. Record one acceptance "
                        "criterion requiring the Scout to provide the report as a stored, "
                        "inspectable artifact with a precise locator. Create exactly one Scout "
                        "job whose instructions say to inspect the actual committed "
                        "session-expiry-report.md, store its complete content as an artifact "
                        "with revision expiry-report-v1, and submit a standard handoff with "
                        "verified proof for the spec criterion and a precise artifact locator. "
                        "Make the job ready and start it. End this turn after dispatch; do not "
                        "poll for the Scout. When its completed handoff wakes you, inspect the "
                        "handoff and raw artifact, then accept the job only if its criterion is "
                        "supported. Report the exact expiry and retrieval witness. Do not create "
                        f"other jobs, edit files, or take external actions. End your final answer with {FINAL_MARKER}."
                    ),
                    "project_path": str(project.resolve()),
                    "boundary": {
                        "budget_units": MAX_PROVIDER_STARTS,
                        "deadline": None,
                        "approval_rules": [
                            "Research and evidence gathering only; no external actions"
                        ],
                        "correction_limit": 1,
                    },
                },
            )
            objective = created["objective"]
            if not objective.get("chief_task_id"):
                raise RuntimeError(f"Actionable objective did not launch Chief: {objective}")
            created_task_ids.add(objective["chief_task_id"])
            initial_snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
            initial_chief = next(
                task for task in initial_snapshot["tasks"] if task["id"] == objective["chief_task_id"]
            )
            chief_thread = initial_chief["thread_id"]

            def terminal_journey(current):
                tasks = chief_tasks(current, chief_thread)
                created_task_ids.update(task["id"] for task in tasks)
                owner_jobs = [
                    task for task in current["tasks"]
                    if task.get("configuration", {}).get("role") == "scout"
                    and task.get("spec", {}).get("parent_task_id") in {item["id"] for item in tasks}
                ]
                created_task_ids.update(task["id"] for task in owner_jobs)
                if not tasks or not owner_jobs:
                    return False
                return all(task["state"]["status"] in live.TERMINAL_STATES for task in tasks) and all(
                    task["state"]["status"] in live.TERMINAL_STATES for task in owner_jobs
                )

            final_snapshot = wait_until(
                url, token, args.output, service, args.timeout, terminal_journey
            )
            chiefs = chief_tasks(final_snapshot, chief_thread)
            scouts = [
                task for task in final_snapshot["tasks"]
                if task.get("configuration", {}).get("role") == "scout"
                and task.get("spec", {}).get("parent_task_id") in {item["id"] for item in chiefs}
            ]
            created_task_ids.update(task["id"] for task in chiefs + scouts)
            if len(chiefs) < 2 or len(scouts) != 1:
                raise RuntimeError(f"Expected resumed Chief and one Scout; got chiefs={len(chiefs)}, scouts={len(scouts)}")
            if len(chiefs) + len(scouts) > MAX_PROVIDER_STARTS:
                raise RuntimeError("Journey exceeded its four provider-start budget")
            if any(task["state"]["status"] != "completed" for task in chiefs + scouts):
                raise RuntimeError("Every Chief and Scout provider run must complete successfully")
            if any(
                task.get("configuration", {}).get("runtime") != "codex"
                or task.get("configuration", {}).get("model") != MODEL
                for task in chiefs + scouts
            ):
                raise RuntimeError("A journey task did not use the configured native Codex model")

            board = workflow(url, token, "read_board", objective_id=objective["id"], offset=0, limit=20)
            jobs = board["jobs"]
            if len(jobs) != 1 or jobs[0]["draft"]["role"] != "scout":
                raise RuntimeError(f"Expected exactly one Scout job: {jobs}")
            job = workflow(url, token, "get_job", job_id=jobs[0]["id"])["job"]
            if job["state"].get("state") != "done":
                raise RuntimeError(f"Chief did not accept the Scout evidence: {job['state']}")
            handoff_id = job["state"]["evidence_handoff_id"]
            handoff = workflow(url, token, "read_handoff", handoff_id=handoff_id)["package"]
            artifact = next(
                ref for ref in handoff["artifacts"] if ref["revision"] == "expiry-report-v1"
            )
            artifact_page = workflow(
                url, token, "read_artifact", artifact=artifact, offset=0, limit=4096
            )["page"]
            if witness not in artifact_page["text"] or witness not in report_text:
                raise RuntimeError("Accepted artifact did not contain the fixture-only witness")
            if subprocess.check_output(["git", "status", "--porcelain"], cwd=project, text=True).strip():
                raise RuntimeError("A native provider changed the committed fixture")

            database_path = args.output / "state" / "deskbound.sqlite"
            with sqlite3.connect(database_path) as database:
                wake_rows = database.execute(
                    "SELECT last_event_sequence FROM chief_wakeups WHERE objective_id=?",
                    [objective["id"]],
                ).fetchall()
                artifact_row = database.execute(
                    "SELECT objective_id,job_id,sha256,total_bytes FROM artifact_records WHERE id=?",
                    [artifact["id"]],
                ).fetchone()
                credential_rows = database.execute(
                    "SELECT task_id,token FROM session_credentials WHERE task_id IN (%s)"
                    % ",".join("?" for _ in chiefs + scouts),
                    [task["id"] for task in chiefs + scouts],
                ).fetchall()
                all_events = database.execute(
                    "SELECT sequence,kind,job_id FROM workflow_events WHERE objective_id=? ORDER BY sequence",
                    [objective["id"]],
                ).fetchall()
                handoff_row = database.execute(
                    "SELECT accepted FROM handoffs WHERE id=?", [handoff_id]
                ).fetchone()
            if not wake_rows or not any("worker_execution_ended" == row[1] for row in all_events):
                raise RuntimeError("No durable worker-completion wake was recorded for Chief")
            if (
                artifact_row is None
                or artifact_row[0] != objective["id"]
                or artifact_row[1] != job["id"]
                or artifact_row[2] != artifact["sha256"]
                or artifact_row[3] != len(artifact_page["text"].encode())
                or hashlib.sha256(artifact_page["text"].encode()).hexdigest() != artifact["sha256"]
            ):
                raise RuntimeError(f"Accepted artifact metadata/hash mismatch: {artifact_row}")
            if not handoff_row or handoff_row[0] != 1:
                raise RuntimeError("Accepted handoff was not marked accepted in persistent storage")
            if len({row[1] for row in credential_rows}) < 2:
                raise RuntimeError("Chief and Scout did not use distinct persisted session credentials")
            worktrees = {task.get("worktree_path") for task in chiefs + scouts}
            if None in worktrees or len(worktrees) < 2:
                raise RuntimeError(f"Expected distinct Chief and Scout worktrees: {worktrees}")

            mcp_calls = {}
            for task in chiefs + scouts:
                tools = live.audit_tools(database_path, task["id"])
                mcp_calls[task["id"]] = tools
            scout_tools = mcp_calls[scouts[0]["id"]]
            if not {"store_artifact", "submit_handoff"}.issubset(set(scout_tools)):
                raise RuntimeError(f"Scout did not store and submit actual evidence: {scout_tools}")
            chief_tools = [tool for task in chiefs for tool in mcp_calls[task["id"]]]
            if not {"record_spec", "create_job", "ready_job", "start_job", "read_handoff", "read_artifact", "accept_job"}.issubset(set(chief_tools)):
                raise RuntimeError(f"Chief audit lacks required dispatch/acceptance calls: {chief_tools}")
            messages = live.read_thread(url, token, chief_thread)
            final_text = "\n".join(
                message.get("text", "")
                for message in messages
                if message.get("kind", {}).get("kind") == "assistant"
            )
            if witness not in final_text or FINAL_MARKER not in final_text:
                raise RuntimeError("Final Chief turn omitted the stored witness or journey marker")
            usages = {
                task["id"]: live.post(
                    url, token, {"type": "read_provider_usage", "task_id": task["id"]}
                ).get("records", [])
                for task in chiefs + scouts
            }
            provider_processes = process_names(service)
            if provider_processes:
                raise RuntimeError(f"Codex processes survived completed journey: {provider_processes}")
            report = {
                "scope": "One actual Chief-to-Scout-to-Chief journey using installed Codex through DeskBound; no claim of Builder, Breaker, or all-role compatibility.",
                "platform": {"system": sys.platform, "release": os.uname().release if hasattr(os, "uname") else "unknown"},
                "model": MODEL,
                "maximum_provider_starts": MAX_PROVIDER_STARTS,
                "observed_provider_starts": len(chiefs) + len(scouts),
                "service_binary_sha256": hashlib.sha256(service_binary.read_bytes()).hexdigest(),
                "codex_executable": str(codex_binary),
                "codex_executable_sha256": hashlib.sha256(codex_binary.read_bytes()).hexdigest(),
                "objective_id": objective["id"],
                "chief_task_ids": [task["id"] for task in chiefs],
                "chief_thread_id": chief_thread,
                "scout_task_id": scouts[0]["id"],
                "job_id": job["id"],
                "job_state": job["state"],
                "accepted_handoff_id": handoff_id,
                "artifact": {"id": artifact["id"], "sha256": artifact["sha256"], "revision": artifact["revision"]},
                "fixture_report_sha256": hashlib.sha256(report_text.encode()).hexdigest(),
                "fixture_witness_observed_in_artifact_and_final": True,
                "durable_chief_wakeup_sequences": [row[0] for row in wake_rows],
                "workflow_events": all_events,
                "credential_task_count": len(credential_rows),
                "distinct_credential_count": len({row[1] for row in credential_rows}),
                "distinct_worktree_count": len(worktrees),
                "mcp_calls_by_task": mcp_calls,
                "provider_usage_records_by_task": usages,
                "codex_processes_after_completion": provider_processes,
            }
            (args.output / "chief-journey.json").write_text(json.dumps(report, indent=2) + "\n")
    except BaseException as error:
        (args.output / "failure.json").write_text(json.dumps({"error": type(error).__name__, "message": str(error)}, indent=2) + "\n")
        if service is not None and url is not None:
            try:
                snapshot = live.post(url, token, {"type": "snapshot"})["snapshot"]
                for task in snapshot["tasks"]:
                    if task["id"] in created_task_ids and task["state"]["status"] not in live.TERMINAL_STATES:
                        live.post(url, token, {"type": "cancel_task", "task_id": task["id"], "cascade": True})
            except Exception:
                pass
        raise
    finally:
        if service is not None:
            tracked = {pid: live.process_identity(pid) for pid in live.process_tree(service.pid)}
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
                raise RuntimeError(f"Provider processes survived journey cleanup: {remaining}")
            if service.stdout:
                service.stdout.close()
    if report is None:
        raise RuntimeError("Journey did not produce an audit report")
    print(json.dumps({"state": "completed", "audit": str(args.output / "chief-journey.json")}, indent=2))


if __name__ == "__main__":
    main()
