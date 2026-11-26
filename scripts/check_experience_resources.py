#!/usr/bin/env python3
"""Measure paired DeskBound RSS during a bounded, disposable service workload."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import sqlite3
import subprocess
import sys
import tempfile
import threading
import time
import traceback

import check_live_provider
import measure_combined


ROOT = Path(__file__).resolve().parents[1]
DEFAULT_BIN_DIR = Path("/Users/moose/Desktop/Productivity/DeskBound/target/release")
OUTPUT_BYTES = 64 * 1024
VERIFICATION_OUTPUT_BYTES = 1024 * 1024
VERIFICATION_PERIOD_SECONDS = 60
VERIFICATION_PROCESS_SECONDS = 2
WARMUP_SECONDS = 3
ROLE_NAMES = ("planner", "builder", "reviewer", "tester")


def stop(process):
    if process is None or process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=10)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def rpc(url, token, command):
    started = time.monotonic()
    result = check_live_provider.post(url, token, command)
    return result, time.monotonic() - started


def wait_for_tasks(url, token, task_ids, timeout, predicate):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        snapshot = check_live_provider.post(url, token, {"type": "snapshot"})["snapshot"]
        tasks = {task["id"]: task for task in snapshot["tasks"] if task["id"] in task_ids}
        if len(tasks) == len(task_ids) and predicate(tasks):
            return tasks
        time.sleep(0.2)
    raise TimeoutError("Service tasks did not reach the requested scheduler state")


def configure_agent(url, token, agents, agent_id, role):
    template_id = "tester" if role == "tester" else "builder"
    configuration = json.loads(json.dumps(next(item for item in agents if item["id"] == template_id)))
    configuration.update(
        id=agent_id,
        name=f"Resource fixture {agent_id}",
        role=role,
        runtime="simulated",
        model="scripted-resource-fixture",
        allow_edits=False,
        allow_shell=False,
        require_approval=False,
    )
    check_live_provider.post(url, token, {"type": "configure_agent", "configuration": configuration})
    return configuration


def create_task(url, token, configuration, project, title):
    return check_live_provider.post(url, token, {"type": "delegate_task", "spec": {
        "agent_id": configuration["id"], "title": title,
        "project_path": str(project.resolve()), "base_revision": None,
        "parent_task_id": None, "dependencies": [],
    }})["task"]


def create_scheduler_workload(url, token, project):
    snapshot = check_live_provider.post(url, token, {"type": "snapshot"})["snapshot"]
    agents = snapshot["agents"]
    initial_configuration = json.loads(json.dumps(next(item for item in snapshot["agents"] if item["id"] == "tester")))
    initial_configuration.update(
        id="resource-verifier", name="Resource verifier", role="tester", runtime="simulated",
        model="scripted-resource-fixture", allow_edits=False, allow_shell=False, require_approval=False,
    )
    check_live_provider.post(url, token, {"type": "configure_agent", "configuration": initial_configuration})
    initial = create_task(url, token, initial_configuration, project, "Initial tester resource fixture")
    active_tasks = [initial]
    for role in ROLE_NAMES:
        existing = 1 if role == "tester" else 0
        for number in range(existing, 3):
            agent_id = f"resource-{role}-{number + 1}"
            configuration = configure_agent(url, token, agents, agent_id, role)
            active_tasks.append(create_task(url, token, configuration, project, f"{role.title()} slot {number + 1}"))
    queued_tasks = []
    for number in range(5):
        agent_id = f"resource-builder-queued-{number + 1}"
        configuration = configure_agent(url, token, agents, agent_id, "builder")
        queued_tasks.append(create_task(url, token, configuration, project, f"Queued builder {number + 1}"))
    all_ids = [task["id"] for task in active_tasks + queued_tasks]

    def scheduler_ready(tasks):
        running = [task for task in tasks.values() if task["state"]["status"] == "running" and task.get("worktree_path")]
        queued = [task for task in tasks.values() if task["state"]["status"] == "queued"]
        return len(running) == 12 and len(queued) == 5

    tasks = wait_for_tasks(url, token, all_ids, 60, scheduler_ready)
    counts = {role: 0 for role in ROLE_NAMES}
    for task in tasks.values():
        if task["state"]["status"] == "running":
            counts[task["configuration"]["role"]] += 1
    queued_builder_count = sum(
        task["state"]["status"] == "queued" and task["configuration"]["role"] == "builder"
        for task in tasks.values()
    )
    if counts != {role: 3 for role in ROLE_NAMES} or queued_builder_count != 5:
        raise RuntimeError(f"Unexpected scheduler occupancy: running={counts}, queued_builders={queued_builder_count}")
    return tasks[initial["id"]], {
        "running_execution_slots_by_role": counts,
        "running_execution_slots_total": sum(counts.values()),
        "queued_builder_tasks": queued_builder_count,
        "simulated_runtime_only": True,
        "provider_model_turns": 0,
        "task_ids": {"running": [task["id"] for task in active_tasks], "queued_builders": [task["id"] for task in queued_tasks]},
    }


def seed_history(url, token, thread_id, count, latency_samples):
    latencies = []
    for index in range(count):
        _, elapsed = rpc(url, token, {
            "type": "send_message", "thread_id": thread_id,
            "text": f"[SCRIPTED RESOURCE FIXTURE {index + 1}/{count}] bounded history load.",
        })
        if len(latencies) < latency_samples:
            latencies.append(elapsed)
    return latencies


def verification_command():
    source = (
        "from pathlib import Path; import time; "
        "p=Path('resource-verification.txt'); payload='deskbound-resource-verification\\n'; "
        "p.write_text(payload); assert p.read_text()==payload; "
        f"time.sleep({VERIFICATION_PROCESS_SECONDS}); print('x' * ({VERIFICATION_OUTPUT_BYTES}))"
    )
    return sys.executable, ["-c", source]


def run_verification(url, token, task_id, stop_event, verification_ids):
    program, arguments = verification_command()
    response = check_live_provider.post(url, token, {
        "type": "run_verification", "task_id": task_id, "program": program, "arguments": arguments,
    })
    verification = response["verification"]
    verification_ids.add(verification["id"])
    deadline = time.monotonic() + 30
    while time.monotonic() < deadline and not stop_event.is_set():
        runs = check_live_provider.post(url, token, {"type": "list_verifications", "task_id": task_id})["verifications"]
        current = next((item for item in runs if item["id"] == verification["id"]), None)
        if current is None:
            raise RuntimeError(f"Verification {verification['id']} disappeared")
        state = current["state"]
        if state.get("state") in {"completed", "failed", "cancelled"}:
            output = check_live_provider.post(url, token, {
                "type": "read_verification_output", "verification_id": verification["id"],
                "offset": 0, "limit": OUTPUT_BYTES,
            })
            if state.get("state") != "completed" or state.get("exit_code") != 0:
                raise RuntimeError(f"Fixture verification failed: {current}; output={output}")
            workspace_file = Path(current["working_directory"]) / "resource-verification.txt"
            expected = b"deskbound-resource-verification\n"
            if workspace_file.read_bytes() != expected:
                raise RuntimeError("Verification output file was not present with expected contents")
            output_text = output.get("text", "")
            page_bytes = len(output_text.encode())
            if page_bytes != OUTPUT_BYTES or current.get("total_bytes", 0) < VERIFICATION_OUTPUT_BYTES:
                raise RuntimeError(
                    f"Expected >=1 MiB total output and a {OUTPUT_BYTES}-byte page; "
                    f"recorded={current.get('total_bytes')}, page={page_bytes}"
                )
            return {
                "id": verification["id"], "candidate_revision": current["candidate_revision"],
                "working_directory": current["working_directory"], "exit_code": 0,
                "output_page_bytes": page_bytes, "total_output_bytes": current["total_bytes"],
                "created_file_sha256": hashlib.sha256(workspace_file.read_bytes()).hexdigest(),
            }
        stop_event.wait(0.1)
    raise TimeoutError(f"Verification {verification['id']} did not finish before its bounded deadline")


def cancel_verifications(url, token, verification_ids):
    failures = []
    for verification_id in tuple(verification_ids):
        try:
            check_live_provider.post(url, token, {"type": "cancel_verification", "verification_id": verification_id})
        except Exception as error:
            failures.append(f"{verification_id}: {type(error).__name__}: {error}")
    return failures


def retained_message_count(data_dir, task_id):
    with sqlite3.connect(data_dir / "deskbound.sqlite") as database:
        return database.execute("SELECT count(*) FROM messages WHERE task_id=?", (task_id,)).fetchone()[0]


def sampled_peak_growth(measurement):
    samples = [sample for sample in measurement["samples"] if sample["combined_resident_bytes"] is not None]
    warmup = [sample["combined_resident_bytes"] for sample in samples if sample["elapsed_seconds"] <= WARMUP_SECONDS]
    steady = [sample["combined_resident_bytes"] for sample in samples if sample["elapsed_seconds"] > WARMUP_SECONDS]
    if not warmup or not steady:
        return {"warmup_seconds": WARMUP_SECONDS, "warmup_median_resident_bytes": None,
                "post_warmup_peak_resident_bytes": None, "post_warmup_growth_bytes": None,
                "interpretation": "insufficient post-warmup samples"}
    warmup.sort()
    median = warmup[len(warmup) // 2]
    peak = max(steady)
    return {"warmup_seconds": WARMUP_SECONDS, "warmup_median_resident_bytes": median,
            "post_warmup_peak_resident_bytes": peak, "post_warmup_growth_bytes": peak - median,
            "interpretation": "post-warmup sampled peak minus warmup median; not a leak diagnosis"}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--bin-dir", type=Path, default=DEFAULT_BIN_DIR)
    parser.add_argument("--seconds", type=float, default=1800)
    parser.add_argument("--interval", type=float, default=0.5)
    parser.add_argument("--messages", type=int, default=10000)
    parser.add_argument("--latency-samples", type=int, default=128)
    parser.add_argument("--output", type=Path, default=ROOT / "artifacts" / "experience-resources.json")
    parser.add_argument("--smoke", action="store_true", help="short harness smoke; never release acceptance")
    args = parser.parse_args()
    if args.smoke:
        args.seconds, args.messages = min(args.seconds, 10), min(args.messages, 100)
    if args.seconds < 10 or not 1 <= args.messages <= 10000 or args.interval < 0.2:
        parser.error("seconds must be >=10, messages between 1 and 10000, and interval >=0.2")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    desktop_binary = (args.bin_dir / "deskbound-desktop").resolve()
    service_binary = (args.bin_dir / "deskbound-service").resolve()
    for binary in (desktop_binary, service_binary):
        if not binary.is_file():
            parser.error(f"required release binary does not exist: {binary}")

    token = secrets.token_hex(32)
    environment = {**os.environ, "DESKBOUND_TOKEN": token}
    release_gate_requested = not args.smoke
    report = {
        "scope": "Paired desktop/service RSS measurement; scripted fixtures are not provider turns.",
        "release_gate_requested": release_gate_requested,
        "release_acceptance": False,
        "requested_seconds": args.seconds,
        "messages_requested": args.messages,
        "fixture_labels": "All seeded and mixed workload history is marked SCRIPTED RESOURCE FIXTURE.",
        "binaries": {"desktop": measure_combined.binary_identity(desktop_binary),
                     "service": measure_combined.binary_identity(service_binary)},
        "rpc_latency": {"label": "RPC latency only; not native input or UI latency"},
    }
    service = desktop = None
    sampler_thread = workload_thread = None
    sampler_result = {}
    sampler_error = []
    stop_sampler = threading.Event()
    stop_workload = threading.Event()
    workload_failures = []
    workload_counts = {"history_queries": 0, "fixture_messages": 0}
    verification_ids = set()
    verification_lock = threading.Lock()
    with tempfile.TemporaryDirectory(prefix="deskbound-resource-") as temporary:
        root = Path(temporary)
        data_dir = root / "data"
        project = root / "project"
        check_live_provider.create_fixture(project)
        data_dir.mkdir(mode=0o700)
        (data_dir / "token").write_text(token)
        (data_dir / "token").chmod(0o600)
        with (root / "service.log").open("wb") as service_log, (root / "desktop.log").open("wb") as desktop_log:
            try:
                service = subprocess.Popen([str(service_binary), "--data-dir", str(data_dir), "--port", "0"],
                                           stdout=service_log, stderr=subprocess.STDOUT, env=environment)
                launch = measure_combined.wait_for_launch_record(data_dir / "launch.json", service.pid,
                    time.monotonic() + measure_combined.STARTUP_TIMEOUT_SECONDS, process=service)
                if launch is None:
                    raise RuntimeError("Service did not publish a launch record")
                url = launch["endpoint"]
                initial, scheduler_report = create_scheduler_workload(url, token, project)
                report["scheduler_workload"] = scheduler_report
                report["worktree"] = initial["worktree_path"]
                desktop = subprocess.Popen([str(desktop_binary), "--service-url", url, "--work",
                    "--select-task", initial["id"]], stdout=desktop_log, stderr=subprocess.STDOUT, env=environment)
                if measure_combined.wait_for_processes(measure_combined.process_table, (desktop.pid, service.pid),
                        time.monotonic() + measure_combined.STARTUP_TIMEOUT_SECONDS) is None:
                    raise RuntimeError("Desktop and service were not both observable")

                measurement_started = time.monotonic()
                seed_sampling_reserve = 120 if args.messages >= 10000 else 0
                sampled_duration_target = args.seconds + seed_sampling_reserve
                report["sampling_includes_seed_reserve_seconds"] = seed_sampling_reserve

                def sampling_sleep(seconds):
                    if stop_sampler.wait(seconds):
                        raise RuntimeError("Sampling cancelled after workload failure")

                def sample_resources():
                    try:
                        sampler_result["measurement"] = measure_combined.measure_pids(
                            desktop.pid, service.pid, sampled_duration_target, args.interval,
                            mode="attached", data_directory=data_dir, desktop_bin=desktop_binary, sleep=sampling_sleep,
                            service_bin=service_binary, extra_limitations=(
                                "Paired sampling begins after service and desktop launch; process initialization before the first paired sample is excluded.",
                                "Scripted fixtures do not establish real-provider compatibility.",
                                "RPC latency is not native input or UI latency.",))
                    except Exception as error:
                        sampler_error.append(f"{type(error).__name__}: {error}")
                    finally:
                        stop_sampler.set()

                sampler_thread = threading.Thread(target=sample_resources, name="paired-rss-sampler", daemon=True)
                sampler_thread.start()

                def mixed_workload():
                    index = 0
                    while not stop_workload.is_set():
                        try:
                            if index % 2:
                                check_live_provider.post(url, token, {"type": "read_thread", "thread_id": initial["thread_id"],
                                    "before": None, "limit": 80, "search": "SCRIPTED RESOURCE FIXTURE"})
                                workload_counts["history_queries"] += 1
                            else:
                                check_live_provider.post(url, token, {"type": "send_message", "thread_id": initial["thread_id"],
                                    "text": f"[SCRIPTED RESOURCE FIXTURE mixed {index}] bounded mixed workload"})
                                workload_counts["fixture_messages"] += 1
                            index += 1
                            stop_workload.wait(0.5)
                        except Exception as error:
                            workload_failures.append(f"{type(error).__name__}: {error}")
                            return

                workload_thread = threading.Thread(target=mixed_workload, name="resource-rpc-workload", daemon=True)
                workload_thread.start()

                def verify():
                    with verification_lock:
                        result = run_verification(url, token, initial["id"], stop_workload, verification_ids)
                        report.setdefault("actual_verifications", []).append(result)

                verify()
                report["rpc_latency"]["seed_sample_seconds"] = seed_history(
                    url, token, initial["thread_id"], args.messages, args.latency_samples)
                history, _ = rpc(url, token, {"type": "read_thread", "thread_id": initial["thread_id"],
                                               "before": None, "limit": 80, "search": ""})
                report["retained_message_count_before_sampling_end"] = len(history["messages"])
                report["disk_retained_message_count_after_seed"] = retained_message_count(data_dir, initial["id"])
                if report["disk_retained_message_count_after_seed"] < args.messages:
                    raise RuntimeError("Service database retained fewer scripted messages than requested")
                report["history_seed_completed_at_sample_seconds"] = time.monotonic() - measurement_started
                report["history_page_size"] = 80
                report["tool_output_page_bytes"] = OUTPUT_BYTES
                next_verification_at = time.monotonic() + min(VERIFICATION_PERIOD_SECONDS, max(1, args.seconds / 2))
                while not stop_sampler.wait(0.2):
                    if time.monotonic() >= next_verification_at:
                        verify()
                        next_verification_at = time.monotonic() + VERIFICATION_PERIOD_SECONDS
                sampler_thread.join(timeout=5)
                if sampler_thread.is_alive():
                    raise RuntimeError("Paired sampler did not stop cleanly")
                if sampler_error:
                    raise RuntimeError("; ".join(sampler_error))
                stop_workload.set()
                workload_thread.join(timeout=12)
                if workload_thread.is_alive():
                    raise RuntimeError("Mixed RPC workload did not stop cleanly")
                measurement = sampler_result["measurement"]
                report["measurement"] = measurement
                report["actual_duration_seconds"] = time.monotonic() - measurement_started
                report["sampled_peak_growth"] = sampled_peak_growth(measurement)
                report["mixed_workload"] = workload_counts
                report["mixed_workload_failures"] = workload_failures
                report["disk_retained_message_count_after_sampling"] = retained_message_count(data_dir, initial["id"])
                report["desktop_exit_code_before_cleanup"] = desktop.poll()
                report["service_exit_code_before_cleanup"] = service.poll()
                report["limitations"] = [
                    "Service and desktop startup before the first paired sample are excluded.",
                    "External provider/tool/workload descendants are reported separately and excluded from the combined app RSS gate.",
                    "GPU residency cannot be separately measured; no GPU bytes were subtracted.",
                    "Native UI latency and a five-user study were not measured.",
                    "Scripted fixtures do not prove real-provider compatibility.",
                ]
            except Exception as error:
                report["failure"] = f"{type(error).__name__}: {error}"
                report["failure_traceback"] = traceback.format_exc()
                report["mixed_workload"] = workload_counts
                report["mixed_workload_failures"] = workload_failures
                if "url" in locals():
                    with verification_lock:
                        report["verification_cancellation_failures"] = cancel_verifications(url, token, verification_ids)
                stop_workload.set()
                stop_sampler.set()
                if sampler_thread is not None:
                    sampler_thread.join(timeout=5)
                if workload_thread is not None:
                    workload_thread.join(timeout=12)
                report["service_log_tail"] = (root / "service.log").read_text(errors="replace")[-4000:]
                report["desktop_log_tail"] = (root / "desktop.log").read_text(errors="replace")[-4000:]
            finally:
                stop_workload.set()
                if sampler_thread is not None and sampler_thread.is_alive():
                    sampler_thread.join(timeout=5)
                if workload_thread is not None and workload_thread.is_alive():
                    workload_thread.join(timeout=12)
                stop(desktop)
                stop(service)
        report["cleanup"] = {"owned_desktop_stopped": desktop is None or desktop.poll() is not None,
                             "owned_service_stopped": service is None or service.poll() is not None,
                             "sampler_stopped": sampler_thread is None or not sampler_thread.is_alive(),
                             "workload_stopped": workload_thread is None or not workload_thread.is_alive()}

    measurement = report.get("measurement", {})
    retained = report.get("disk_retained_message_count_after_sampling", 0)
    duration_ok = measurement.get("sampled_seconds", 0) >= args.seconds - args.interval
    retained_ok = retained >= args.messages
    resource_ok = measurement.get("status") == "passed" and measurement.get("combined_peak_bytes", measure_combined.MEMORY_LIMIT_BYTES + 1) <= measure_combined.MEMORY_LIMIT_BYTES
    workload_ok = not report.get("failure") and not workload_failures and not sampler_error
    gate_reasons = []
    if not release_gate_requested:
        gate_reasons.append("release gate was not requested")
    if release_gate_requested and args.seconds < 1800:
        gate_reasons.append("requested duration was shorter than the 30-minute release window")
    if release_gate_requested and args.messages < 10000:
        gate_reasons.append("requested seed was smaller than 10,000 messages")
    if not resource_ok:
        gate_reasons.append("paired sampled RSS did not pass the 200,000,000-byte limit")
    if not duration_ok:
        gate_reasons.append("sampled duration did not meet the requested duration")
    if not retained_ok:
        gate_reasons.append("retained scripted message count did not meet the requested count")
    if not workload_ok:
        gate_reasons.append("workload or harness reported an error")
    if report.get("scheduler_workload", {}).get("running_execution_slots_total") != 12 or report.get("scheduler_workload", {}).get("queued_builder_tasks") != 5:
        gate_reasons.append("scheduler did not retain 12 active simulated slots and 5 queued builders")
    post_seed_seconds = max(0, measurement.get("sampled_seconds", 0) - report.get("history_seed_completed_at_sample_seconds", 0))
    report["post_seed_sampled_seconds"] = post_seed_seconds
    if release_gate_requested and post_seed_seconds < args.seconds - args.interval:
        gate_reasons.append("full retained-history workload did not span the requested duration")
    if not all(report.get("cleanup", {}).values()):
        gate_reasons.append("owned processes or verification threads did not stop")
    report["release_acceptance"] = release_gate_requested and not gate_reasons
    report["release_gate_reasons"] = gate_reasons
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(args.output)
    if report.get("failure") or report.get("measurement", {}).get("status") == "failed" or workload_failures or sampler_error or not all(report.get("cleanup", {}).values()):
        return 1
    if release_gate_requested and not report["release_acceptance"]:
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
