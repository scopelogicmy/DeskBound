#!/usr/bin/env python3
"""Measure paired app RSS during a real connected coding workload."""

import argparse
import json
import os
from pathlib import Path
import secrets
import selectors
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from measure_combined import descendants, measure_pids, process_table


def post(endpoint, token, command):
    payload = json.dumps({"command_id": str(uuid.uuid4()), "command": command}).encode()
    request = urllib.request.Request(
        endpoint + "/rpc",
        payload,
        {"Authorization": "Bearer " + token, "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=15) as response:
        result = json.load(response)["result"]
    if "Err" in result:
        raise RuntimeError(result["Err"]["message"])
    return result["Ok"]


def workflow(endpoint, token, command):
    return post(endpoint, token, {"type": "workflow", "command": command})["response"]


def configure_profile(endpoint, token, identifier, name, role):
    post(
        endpoint,
        token,
        {
            "type": "configure_agent",
            "configuration": {
                "id": identifier,
                "name": name,
                "role": role,
                "runtime": "simulated",
                "model": "simulated",
                "instructions": "Record concise evidence from the assigned workload.",
                "skills": [],
                "allow_edits": False,
                "allow_shell": False,
                "require_approval": False,
            },
        },
    )


def run_chief_workflow(endpoint, token, project, acceptance_report, output, desktop_pid):
    report = json.loads(acceptance_report.joinpath("report.json").read_text())
    diff = acceptance_report.joinpath("final.diff").read_text(errors="replace")
    if report.get("passed") is not True or not diff.strip():
        raise RuntimeError("Connected acceptance did not produce a passed report and diff")

    configure_profile(endpoint, token, "chief-final-memory", "Chief (simulated)", "chief")
    configure_profile(endpoint, token, "scout-final-memory", "Scout (simulated)", "scout")
    objective = workflow(
        endpoint,
        token,
        {
            "type": "create_objective",
            "request": {
                "goal": "Summarize the connected coding workload and retain its verification evidence",
                "project_path": str(project.resolve()),
                "boundary": {
                    "budget_units": 20,
                    "deadline": None,
                    "approval_rules": ["Do not publish or change production"],
                    "correction_limit": 1,
                },
            },
        },
    )["objective"]
    if not objective.get("chief_task_id"):
        raise RuntimeError("Chief objective did not create its Chief task")

    job = workflow(
        endpoint,
        token,
        {
            "type": "create_job",
            "draft": {
                "objective_id": objective["id"],
                "title": "Capture connected workload evidence",
                "role": "scout",
                "dependencies": [],
                "spec_revision": None,
                "instructions": "Inspect the connected workload report and record its result.",
                "review_of": None,
            },
        },
    )["job"]
    job = workflow(endpoint, token, {"type": "ready_job", "job_id": job["id"]})["job"]
    if job["state"]["state"] != "ready":
        raise RuntimeError("Scout job was not Ready before dispatch")
    job = workflow(
        endpoint,
        token,
        {"type": "start_job", "job_id": job["id"], "agent_id": "scout-final-memory"},
    )["job"]
    task_id = job.get("owner_task_id")
    if not task_id:
        raise RuntimeError("Scout job did not create an owner task")

    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        snapshot = post(endpoint, token, {"type": "snapshot"})["snapshot"]
        task = next((item for item in snapshot["tasks"] if item["id"] == task_id), None)
        if task is None:
            raise RuntimeError("Scout task disappeared after dispatch")
        if task["state"]["status"] == "running":
            break
        if task["state"]["status"] in {"failed", "cancelled", "interrupted"}:
            raise RuntimeError("Simulated Scout task failed before work began")
        time.sleep(0.1)
    else:
        raise TimeoutError("Scout task did not receive a running desk")

    marker = "chieffinalevidence"
    evidence_text = (
        f"{marker} connected coding workload evidence\n"
        f"Acceptance report:\n{json.dumps(report, sort_keys=True)}\n"
        f"Actual integrated diff:\n{diff[:12000]}\n"
    )
    post(
        endpoint,
        token,
        {
            "type": "report_message",
            "task_id": task_id,
            "message_id": str(uuid.uuid4()),
            "kind": {"kind": "assistant"},
            "text": "Captured the actual connected acceptance report and integrated diff.",
            "append": False,
        },
    )
    artifact = workflow(
        endpoint,
        token,
        {
            "type": "store_artifact",
            "upload": {
                "objective_id": objective["id"],
                "job_id": job["id"],
                "title": "Connected acceptance output",
                "revision": report["integrated_revision"],
                "source": "Actual connected acceptance report and final.diff",
                "text": evidence_text,
            },
        },
    )["artifact"]
    post(
        endpoint,
        token,
        {
            "type": "finish_task",
            "task_id": task_id,
            "success": True,
            "summary": "Recorded connected workload evidence for the Chief objective.",
            "revision": None,
        },
    )
    hits = workflow(
        endpoint,
        token,
        {
            "type": "search_evidence",
            "objective_id": objective["id"],
            "query": marker,
            "offset": 0,
            "limit": 10,
        },
    )["hits"]
    hit = next((item for item in hits if item["artifact"] == artifact), None)
    if hit is None:
        raise RuntimeError("Objective-scoped evidence search did not find the new artifact")
    page = workflow(
        endpoint,
        token,
        {
            "type": "read_artifact",
            "artifact": artifact,
            "offset": 0,
            "limit": 32768,
        },
    )["page"]
    if page["text"] != evidence_text:
        raise RuntimeError("RPC artifact read differed from the stored workload evidence")
    time.sleep(1)
    capture = subprocess.run(
        [
            sys.executable,
            str(ROOT / "scripts" / "capture_native.py"),
            "--pid",
            str(desktop_pid),
            "--output",
            str(output / "chief-window-after-workflow.png"),
        ],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=50,
    )
    return {
        "runtime": "simulated",
        "objective_id": objective["id"],
        "chief_task_id": objective["chief_task_id"],
        "job_id": job["id"],
        "scout_task_id": task_id,
        "scout_task_completed_by_simulated_harness": True,
        "artifact_id": artifact["id"],
        "artifact_sha256": artifact["sha256"],
        "objective_scoped_search_hits": len(hits),
        "rpc_artifact_read_bytes": len(page["text"].encode()),
        "rpc_artifact_read_matches_stored_text": True,
        "evidence_marker": marker,
        "native_window_capture": {
            "status": "passed" if capture.returncode == 0 else "failed",
            "path": str(output / "chief-window-after-workflow.png") if capture.returncode == 0 else None,
            "reason": capture.stderr.strip()[:1000] if capture.returncode else None,
        },
    }


def workload_loop(bin_dir, endpoint, token, output, active_minimum_seconds, state, stop, desktop_pid):
    started = time.monotonic()
    runs = []
    active_seconds = 0.0
    for index in range(1, 9):
        if stop.is_set():
            raise RuntimeError("Connected workload was stopped")
        target = output / f"acceptance-{index:02d}"
        log_path = output / f"acceptance-{index:02d}.log"
        environment = {**os.environ, "DESKBOUND_TOKEN": token}
        with log_path.open("w") as log:
            process = subprocess.Popen(
                [
                    str(bin_dir / "deskbound-acceptance"),
                    "--connected",
                    endpoint,
                    "--report",
                    str(target),
                ],
                cwd=ROOT,
                env=environment,
                stdout=log,
                stderr=subprocess.STDOUT,
            )
            run_started = time.monotonic()
            with state["lock"]:
                state["workload_processes"].append(process)
            code = process.wait(timeout=150)
            run_finished = time.monotonic()
        duration = round(run_finished - run_started, 3)
        active_seconds += duration
        state["run_windows"].append((run_started, run_finished))
        runs.append({"index": index, "exit_code": code, "duration_seconds": duration, "report": str(target / "report.json")})
        if code != 0:
            raise RuntimeError(f"Connected acceptance run {index} failed; see {log_path}")
        if active_seconds >= active_minimum_seconds:
            acceptance_report = target
            break
    else:
        raise RuntimeError("Eight connected acceptance runs did not meet the active workload minimum")

    state["acceptance_windows"] = [
        {"started": started_at, "finished": ended_at} for started_at, ended_at in state["run_windows"]
    ]
    result = run_chief_workflow(
        endpoint,
        token,
        acceptance_report / "project",
        acceptance_report,
        output,
        desktop_pid,
    )
    state["workload_result"] = {
        "runs": runs,
        "active_connected_acceptance_seconds": round(active_seconds, 3),
        "chief_workflow": result,
    }


def run_workload_loop(bin_dir, endpoint, token, output, active_minimum_seconds, state, stop, desktop_pid):
    try:
        workload_loop(
            bin_dir,
            endpoint,
            token,
            output,
            active_minimum_seconds,
            state,
            stop,
            desktop_pid,
        )
    except Exception as error:
        state["workload_error"] = str(error)


def sample_external_driver(state, interval, stop):
    samples = []
    peaks = {}
    while not stop.is_set():
        table = process_table()
        with state["lock"]:
            roots = [process.pid for process in state["workload_processes"]]
        current = {}
        for root in roots:
            if root not in table:
                continue
            for pid, depth in [(root, 0), *descendants(table, root)]:
                row = table.get(pid)
                if row is None:
                    continue
                current[pid] = row
                record = peaks.setdefault(
                    pid,
                    {
                        "pid": pid,
                        "ppid": row["ppid"],
                        "depth": depth,
                        "command": row["command"],
                        "peak_resident_bytes": 0,
                        "samples_present": 0,
                    },
                )
                record["peak_resident_bytes"] = max(record["peak_resident_bytes"], row["resident_bytes"])
                record["samples_present"] += 1
        samples.append(sum(row["resident_bytes"] for row in current.values()))
        stop.wait(interval)
    return {
        "scope": "The connected acceptance driver process and its descendants, sampled separately from desktop/service RSS.",
        "sample_count": len(samples),
        "peak_sampled_tree_bytes": max(samples, default=0),
        "processes": sorted(peaks.values(), key=lambda item: item["pid"]),
    }


def terminate(process):
    if process is None or process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=8)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def run(arguments):
    output = arguments.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    bin_dir = arguments.bin_dir.resolve()
    for name in ("deskbound-service", "deskbound-desktop", "deskbound-acceptance"):
        if not (bin_dir / name).is_file():
            raise RuntimeError(f"Required release binary is missing: {bin_dir / name}")

    token = secrets.token_hex(32)
    environment = {**os.environ, "DESKBOUND_TOKEN": token}
    state = {
        "lock": threading.Lock(),
        "workload_processes": [],
        "run_windows": [],
        "workload_result": None,
    }
    service = desktop = None
    workload_stop = threading.Event()
    stop_external = threading.Event()
    workload_thread = None
    external_thread = None
    native_window_capture = {"status": "not_attempted"}
    with tempfile.TemporaryDirectory(prefix="deskbound-chief-memory-") as data_dir:
        service_log = (output / "service.log").open("w")
        desktop_log = (output / "desktop.log").open("w")
        try:
            service = subprocess.Popen(
                [str(bin_dir / "deskbound-service"), "--data-dir", data_dir, "--port", "0"],
                cwd=ROOT,
                env=environment,
                stdout=subprocess.PIPE,
                stderr=service_log,
                text=True,
            )
            with selectors.DefaultSelector() as selector:
                selector.register(service.stdout, selectors.EVENT_READ)
                if not selector.select(20):
                    raise TimeoutError("Service did not publish a launch record")
                line = service.stdout.readline().strip()
            if " at http://" not in line:
                raise RuntimeError("Service did not report its loopback endpoint")
            endpoint = line.split(" at ", 1)[1]

            desktop = subprocess.Popen(
                [
                    str(bin_dir / "deskbound-desktop"),
                    "--service-url",
                    endpoint,
                    "--benchmark-seconds",
                    str(max(180, int(arguments.seconds) + 60)),
                ],
                cwd=ROOT,
                env=environment,
                stdout=desktop_log,
                stderr=subprocess.STDOUT,
            )
            deadline = time.monotonic() + 20
            while time.monotonic() < deadline and desktop.poll() is None:
                table = process_table()
                if desktop.pid in table and service.pid in table:
                    break
                time.sleep(0.1)
            if desktop.poll() is not None:
                raise RuntimeError("Native desktop exited before memory sampling")

            capture = subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "scripts" / "capture_native.py"),
                    "--pid",
                    str(desktop.pid),
                    "--output",
                    str(output / "chief-window.png"),
                ],
                cwd=ROOT,
                capture_output=True,
                text=True,
                timeout=50,
            )
            native_window_capture = {
                "status": "passed" if capture.returncode == 0 else "failed",
                "path": str(output / "chief-window.png") if capture.returncode == 0 else None,
                "reason": capture.stderr.strip()[:1000] if capture.returncode else None,
            }

            workload_thread = threading.Thread(
                target=run_workload_loop,
                args=(
                    bin_dir,
                    endpoint,
                    token,
                    output,
                    arguments.active_minimum_seconds,
                    state,
                    workload_stop,
                    desktop.pid,
                ),
                daemon=True,
            )
            workload_thread.start()
            external_result = {}
            external_thread = threading.Thread(
                target=lambda: external_result.update(
                    sample_external_driver(state, arguments.interval, stop_external)
                ),
                daemon=True,
            )
            external_thread.start()

            measure_started = time.monotonic()
            memory = measure_pids(
                desktop.pid,
                service.pid,
                arguments.seconds,
                arguments.interval,
                mode="connected_load",
                idle=False,
                data_directory=data_dir,
                desktop_bin=bin_dir / "deskbound-desktop",
                service_bin=bin_dir / "deskbound-service",
                extra_limitations=(
                    "The connected acceptance driver and its descendants are separately sampled; their RSS is excluded from the app-process cap.",
                    "The scripted acceptance uses actual Git and Cargo file/process operations, but scripted model decisions are not live-provider compatibility evidence.",
                    "The Chief/Scout workflow turn uses the simulated runtime and is not a live-provider check.",
                ),
            )
            measure_finished = time.monotonic()
            (output / "combined-memory.json").write_text(json.dumps(memory, indent=2) + "\n")

            workload_thread.join(timeout=240)
            if workload_thread.is_alive():
                workload_stop.set()
                with state["lock"]:
                    active = list(state["workload_processes"])
                for process in active:
                    terminate(process)
                workload_thread.join(timeout=15)
                raise TimeoutError("Connected coding and Chief workflow did not finish within 240 seconds")
            stop_external.set()
            external_thread.join(timeout=10)
            if "workload_error" in state:
                raise RuntimeError(state["workload_error"])
            if state["workload_result"] is None:
                raise RuntimeError("Connected workload produced no result")
            acceptance_overlap = sum(
                max(0.0, min(measure_finished, end) - max(measure_started, start))
                for start, end in state["run_windows"]
            )
            if acceptance_overlap < arguments.active_minimum_seconds:
                raise RuntimeError(
                    f"Connected acceptance overlapped only {acceptance_overlap:.1f}s of the memory window; "
                    f"{arguments.active_minimum_seconds:.1f}s is required"
                )
            external_result.setdefault("scope", "No connected acceptance process was sampled.")
            result = {
                "status": memory["status"],
                "scope": "One native desktop and Rust service during connected acceptance file/process work, followed by one simulated Chief/Scout evidence flow.",
                "memory_report": "combined-memory.json",
                "combined_peak_bytes": memory["combined_peak_bytes"],
                "combined_limit_bytes": memory["thresholds"]["combined_limit_bytes"],
                "within_combined_limit": memory["thresholds"]["within_limit"],
                "sample_count": memory["sample_count"],
                "sampled_seconds": memory["sampled_seconds"],
                "connected_acceptance_overlap_seconds": round(acceptance_overlap, 3),
                "external_app_descendants_peak_bytes": memory["external_peak_sampled_bytes"],
                "acceptance_driver_tree": external_result,
                "workload": state["workload_result"],
                "gpu": memory["gpu"],
                "native_window_capture": native_window_capture,
                "attribution_gaps": memory["attribution_gaps"],
                "limitations": memory["limitations"],
            }
            (output / "report.json").write_text(json.dumps(result, indent=2) + "\n")
            print(json.dumps({key: result[key] for key in ("status", "combined_peak_bytes", "combined_limit_bytes", "sample_count", "sampled_seconds", "connected_acceptance_overlap_seconds", "external_app_descendants_peak_bytes")}, indent=2))
            return 0 if memory["result"]["passed"] else 1
        finally:
            workload_stop.set()
            stop_external.set()
            active = list(state["workload_processes"])
            for process in active:
                terminate(process)
            if workload_thread and workload_thread.is_alive():
                workload_thread.join(timeout=15)
            if external_thread and external_thread.is_alive():
                external_thread.join(timeout=10)
            terminate(desktop)
            terminate(service)
            if service and service.stdout:
                service.stdout.close()
            service_log.close()
            desktop_log.close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/release")
    parser.add_argument("--seconds", type=float, default=60)
    parser.add_argument("--interval", type=float, default=0.25)
    parser.add_argument("--active-minimum-seconds", type=float, default=30)
    arguments = parser.parse_args()
    if arguments.seconds < 30:
        parser.error("--seconds must be at least 30")
    if arguments.active_minimum_seconds < 30:
        parser.error("--active-minimum-seconds must be at least 30")
    if not 0.05 <= arguments.interval <= arguments.seconds:
        parser.error("--interval must be between 0.05 and --seconds")
    output = arguments.output.resolve()
    output_already_existed = output.exists()
    try:
        return run(arguments)
    except Exception as error:
        if not output_already_existed and output.is_dir():
            (output / "run-error.json").write_text(
                json.dumps({"status": "failed", "reason": str(error)}, indent=2) + "\n"
            )
        print(f"check_chief_memory: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
