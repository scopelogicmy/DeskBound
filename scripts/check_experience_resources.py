#!/usr/bin/env python3
"""Reproduce combined resource measurements against a disposable DeskBound service."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import sqlite3
import secrets
import subprocess
import sys
import tempfile
import threading
import time

import check_live_provider
import measure_combined


ROOT = Path(__file__).resolve().parents[1]
DEFAULT_BIN_DIR = Path("/Users/moose/Desktop/Productivity/DeskBound/target/release")
OUTPUT_BYTES = 64 * 1024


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


def wait_for_task(url, token, task_id, timeout, predicate):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        snapshot = check_live_provider.post(url, token, {"type": "snapshot"})["snapshot"]
        task = next((item for item in snapshot["tasks"] if item["id"] == task_id), None)
        if task is not None and predicate(task):
            return task
        time.sleep(0.2)
    raise TimeoutError(f"Task {task_id} did not reach the requested state")


def configure_tester(url, token, project):
    snapshot = check_live_provider.post(url, token, {"type": "snapshot"})["snapshot"]
    configuration = next(item for item in snapshot["agents"] if item["id"] == "tester")
    configuration.update(id="resource-verifier", name="Resource verifier", role="tester", runtime="simulated", allow_shell=True)
    check_live_provider.post(url, token, {"type": "configure_agent", "configuration": configuration})
    task = check_live_provider.post(url, token, {"type": "delegate_task", "spec": {
        "agent_id": configuration["id"], "title": "Scripted resource fixture verification",
        "project_path": str(project.resolve()), "base_revision": None,
        "parent_task_id": None, "dependencies": [],
    }})["task"]
    return task


def seed_history(url, token, thread_id, count, latency_samples):
    latencies = []
    for index in range(count):
        _, elapsed = rpc(url, token, {"type": "send_message", "thread_id": thread_id,
                                      "text": f"[SCRIPTED RESOURCE FIXTURE {index + 1}/{count}] bounded history load."})
        if len(latencies) < latency_samples:
            latencies.append(elapsed)
    return latencies


def run_verification(url, token, task_id, data_dir):
    source = (
        "from pathlib import Path; p=Path('resource-verification.txt'); "
        "payload='deskbound-resource-verification\\n'; p.write_text(payload); "
        "assert p.read_text()==payload; print('created and read', p, p.stat().st_size, 'bytes'); "
        "print('x' * (64 * 1024))"
    )
    response = check_live_provider.post(url, token, {"type": "run_verification", "task_id": task_id,
                                                       "program": sys.executable, "arguments": ["-c", source]})
    verification = response["verification"]
    deadline = time.monotonic() + 20
    while time.monotonic() < deadline:
        runs = check_live_provider.post(url, token, {"type": "list_verifications", "task_id": task_id})["verifications"]
        current = next(item for item in runs if item["id"] == verification["id"])
        state = current["state"]
        if state.get("state") in {"completed", "failed"}:
            output = check_live_provider.post(url, token, {"type": "read_verification_output",
                "verification_id": verification["id"], "offset": 0, "limit": OUTPUT_BYTES})
            if state.get("state") != "completed" or state.get("exit_code") != 0:
                raise RuntimeError(f"Fixture verification failed: {current}; output={output}")
            workspace_file = Path(current["working_directory"]) / "resource-verification.txt"
            if workspace_file.read_text() != "deskbound-resource-verification\n":
                raise RuntimeError("Verification output file was not present with expected contents")
            output_text = output.get("text", "")
            if len(output_text.encode()) < OUTPUT_BYTES:
                raise RuntimeError(f"Expected a full {OUTPUT_BYTES}-byte output page, got {len(output_text.encode())}")
            return {"id": verification["id"], "candidate_revision": current["candidate_revision"],
                    "working_directory": current["working_directory"], "exit_code": 0,
                    "output_page_bytes": len(output_text.encode()), "created_file_sha256": hashlib.sha256(workspace_file.read_bytes()).hexdigest()}
        time.sleep(0.1)
    raise TimeoutError("Service verification did not finish within 20 seconds")


def retained_message_count(data_dir, task_id):
    with sqlite3.connect(data_dir / "deskbound.sqlite") as database:
        return database.execute("SELECT count(*) FROM messages WHERE task_id=?", (task_id,)).fetchone()[0]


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
    if args.seconds < 10 or args.messages < 1 or args.interval < 0.2:
        parser.error("seconds must be >=10, messages >=1, and interval >=0.2")
    args.output.parent.mkdir(parents=True, exist_ok=True)
    desktop_binary = (args.bin_dir / "deskbound-desktop").resolve()
    service_binary = (args.bin_dir / "deskbound-service").resolve()
    for binary in (desktop_binary, service_binary):
        if not binary.is_file():
            parser.error(f"required release binary does not exist: {binary}")

    token = secrets.token_hex(32)
    environment = {**os.environ, "DESKBOUND_TOKEN": token}
    report = {"scope": "Wave3C combined app resource verification; scripted fixtures are not provider turns",
              "requested_seconds": args.seconds, "messages_requested": args.messages,
              "fixture_labels": "Every seeded history message is marked SCRIPTED RESOURCE FIXTURE.",
              "release_acceptance": not args.smoke and args.seconds >= 1800 and args.messages >= 10000,
              "binaries": {"desktop": measure_combined.binary_identity(desktop_binary),
                           "service": measure_combined.binary_identity(service_binary)},
              "rpc_latency": {"label": "RPC latency only; not native input or UI latency"}}
    service = desktop = None
    with tempfile.TemporaryDirectory(prefix="deskbound-resource-") as temporary:
        root = Path(temporary)
        data_dir = root / "data"
        project = root / "project"
        check_live_provider.create_fixture(project)
        token_path = data_dir / "token"
        data_dir.mkdir(mode=0o700)
        token_path.write_text(token)
        token_path.chmod(0o600)
        with (root / "service.log").open("wb") as service_log, (root / "desktop.log").open("wb") as desktop_log:
            try:
                service = subprocess.Popen([str(service_binary), "--data-dir", str(data_dir), "--port", "0"],
                                           stdout=service_log, stderr=subprocess.STDOUT, env=environment)
                launch = measure_combined.wait_for_launch_record(data_dir / "launch.json", service.pid,
                    time.monotonic() + measure_combined.STARTUP_TIMEOUT_SECONDS, process=service)
                if launch is None:
                    raise RuntimeError(f"Service did not publish launch record; log at {root / 'service.log'}")
                url = launch["endpoint"]
                task = configure_tester(url, token, project)
                task = wait_for_task(url, token, task["id"], 30,
                                     lambda value: bool(value.get("worktree_path")))
                report["worktree"] = task["worktree_path"]
                report["actual_verification"] = run_verification(url, token, task["id"], data_dir)
                report["retained_message_count_before_sampling"] = 0
                report["rpc_latency"]["seed_sample_seconds"] = seed_history(
                    url, token, task["thread_id"], args.messages, args.latency_samples)
                history, _ = rpc(url, token, {"type": "read_thread", "thread_id": task["thread_id"],
                                               "before": None, "limit": 100, "search": ""})
                report["retained_message_count_before_sampling"] = len(history["messages"])
                report["disk_retained_message_count_before_sampling"] = retained_message_count(data_dir, task["id"])
                if report["disk_retained_message_count_before_sampling"] < args.messages:
                    raise RuntimeError("Service database retained fewer scripted messages than requested")
                report["history_page_size"] = 80
                report["tool_output_page_bytes"] = OUTPUT_BYTES
                desktop = subprocess.Popen([str(desktop_binary), "--service-url", url, "--work",
                    "--select-task", task["id"]], stdout=desktop_log, stderr=subprocess.STDOUT, env=environment)
                if measure_combined.wait_for_processes(measure_combined.process_table, (desktop.pid, service.pid),
                        time.monotonic() + measure_combined.STARTUP_TIMEOUT_SECONDS) is None:
                    raise RuntimeError("Desktop and service were not both observable")
                stop_workload = threading.Event()
                workload_failures = []
                workload_counts = {"history_queries": 0, "fixture_messages": 0}

                def mixed_workload():
                    index = 0
                    while not stop_workload.is_set():
                        try:
                            if index % 2:
                                check_live_provider.post(url, token, {"type": "read_thread", "thread_id": task["thread_id"],
                                    "before": None, "limit": 80, "search": "SCRIPTED RESOURCE FIXTURE"})
                                workload_counts["history_queries"] += 1
                            else:
                                check_live_provider.post(url, token, {"type": "send_message", "thread_id": task["thread_id"],
                                    "text": f"[SCRIPTED RESOURCE FIXTURE streaming {index}] mixed workload"})
                                workload_counts["fixture_messages"] += 1
                            index += 1
                            stop_workload.wait(0.5)
                        except Exception as error:
                            workload_failures.append(str(error))
                            return

                worker = threading.Thread(target=mixed_workload, name="resource-rpc-workload", daemon=True)
                worker.start()
                started = time.monotonic()
                measure = measure_combined.measure_pids(desktop.pid, service.pid, args.seconds, args.interval,
                    mode="attached", data_directory=data_dir, desktop_bin=desktop_binary,
                    service_bin=service_binary, extra_limitations=(
                        "Scripted service messages do not establish real-provider compatibility.",
                        "Native UI latency and five-user study were not measured.",))
                stop_workload.set()
                worker.join(timeout=5)
                if worker.is_alive():
                    raise RuntimeError("Mixed RPC workload did not stop cleanly")
                report["measurement"] = measure
                report["actual_duration_seconds"] = time.monotonic() - started
                report["mixed_workload"] = workload_counts
                report["mixed_workload_failures"] = workload_failures
                report["disk_retained_message_count_after_sampling"] = retained_message_count(data_dir, task["id"])
                report["desktop_exit_code_before_cleanup"] = desktop.poll()
                report["service_exit_code_before_cleanup"] = service.poll()
                report["sampled_peak_growth_bytes"] = measure["samples"][-1]["combined_resident_bytes"] - measure["samples"][0]["combined_resident_bytes"]
                report["limitations"] = ["Native UI latency remains unverified.", "Five-user study remains unverified.",
                    "GPU residency is unavailable to this sampler and no GPU bytes were subtracted.",
                    "Scripted fixtures do not prove real-provider compatibility."]
            except Exception as error:
                report["failure"] = f"{type(error).__name__}: {error}"
                report["service_log_tail"] = (root / "service.log").read_text(errors="replace")[-4000:]
                report["desktop_log_tail"] = (root / "desktop.log").read_text(errors="replace")[-4000:]
            finally:
                stop(desktop)
                stop(service)
        report["cleanup"] = {"owned_desktop_stopped": desktop is None or desktop.poll() is not None,
                             "owned_service_stopped": service is None or service.poll() is not None}
    args.output.write_text(json.dumps(report, indent=2) + "\n")
    print(args.output)
    if report.get("failure") or report.get("measurement", {}).get("status") == "failed":
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
