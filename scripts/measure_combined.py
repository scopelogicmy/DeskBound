#!/usr/bin/env python3
import argparse
import hashlib
import json
import math
import os
import platform
import secrets
import selectors
import shutil
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
MEMORY_LIMIT_BYTES = 200_000_000
DEFAULT_DESKTOP_BIN = ROOT / "target" / "release" / "deskbound-desktop"
DEFAULT_SERVICE_BIN = ROOT / "target" / "release" / "deskbound-service"
DEFAULT_REPORT = ROOT / "artifacts" / "combined-memory.json"
DEFAULT_SECONDS = 15.0
DEFAULT_INTERVAL_SECONDS = 0.2
MINIMUM_SECONDS = 1.0
MINIMUM_INTERVAL_SECONDS = 0.05
PROCESS_TABLE_TIMEOUT_SECONDS = 30
APP_PROCESS_TIMEOUT_SECONDS = 5
EXTERNAL_SAMPLE_INTERVAL_SECONDS = 15.0
STARTUP_TIMEOUT_SECONDS = 20
READY_TIMEOUT_SECONDS = 10
SHUTDOWN_TIMEOUT_SECONDS = 10
GPU_NOTES = (
    "No standard-library interface reports per-process GPU or VRAM residency on macOS or Linux; GPU allocations remain unattributed.",
    "macOS unified memory means Metal and driver allocations may appear inside an app process RSS; the combined sample includes any residency the OS attributes to those processes.",
    "No GPU residency was subtracted from either process.",
)


class MeasureError(RuntimeError):
    pass


class MissingProcessError(MeasureError):
    pass


def process_table():
    if sys.platform.startswith("linux"):
        return linux_process_table()
    return ps_process_table()


def parse_ps_rows(text):
    table = {}
    for line in text.splitlines():
        fields = line.split(None, 4)
        if len(fields) < 4:
            continue
        try:
            pid = int(fields[0])
            ppid = int(fields[1])
            resident_bytes = int(fields[2]) * 1024
            cpu_percent = float(fields[3])
        except ValueError:
            continue
        table[pid] = {
            "ppid": ppid,
            "resident_bytes": resident_bytes,
            "cpu_percent": cpu_percent,
            "command": fields[4] if len(fields) > 4 else "",
        }
    return table


def ps_process_table():
    completed = subprocess.run(
        ["ps", "-axo", "pid=,ppid=,rss=,pcpu=,command="],
        capture_output=True,
        text=True,
        timeout=PROCESS_TABLE_TIMEOUT_SECONDS,
        env={**os.environ, "LC_ALL": "C"},
    )
    if completed.returncode != 0:
        raise MeasureError(
            f"process table could not be read: {completed.stderr.strip()}"
        )
    return parse_ps_rows(completed.stdout)


def app_process_rows(pids):
    completed = subprocess.run(
        ["ps", "-p", ",".join(str(pid) for pid in pids), "-o", "pid=,ppid=,rss=,pcpu=,command="],
        capture_output=True,
        text=True,
        timeout=APP_PROCESS_TIMEOUT_SECONDS,
        env={**os.environ, "LC_ALL": "C"},
    )
    if completed.returncode != 0:
        raise MeasureError(
            f"app process rows could not be read: {completed.stderr.strip()}"
        )
    return parse_ps_rows(completed.stdout)


def linux_process_table():
    table = {}
    for entry in os.scandir("/proc"):
        if not entry.name.isdigit():
            continue
        pid = int(entry.name)
        try:
            stat = Path(entry.path, "stat").read_text()
            status = Path(entry.path, "status").read_text()
            command = Path(entry.path, "cmdline").read_bytes().replace(b"\0", b" ").strip()
        except (FileNotFoundError, PermissionError, ProcessLookupError):
            continue
        ppid_field = stat.rsplit(")", 1)[-1].split()
        resident = None
        for line in status.splitlines():
            if line.startswith("VmRSS:"):
                resident = int(line.split()[1]) * 1024
                break
        if len(ppid_field) < 2 or resident is None:
            continue
        table[pid] = {
            "ppid": int(ppid_field[1]),
            "resident_bytes": resident,
            "cpu_percent": None,
            "command": command.decode(errors="replace"),
        }
    return table


def descendants(table, root_pid):
    children = {}
    for pid, row in table.items():
        children.setdefault(row["ppid"], []).append(pid)
    found = []
    visited = {root_pid}
    pending = [(root_pid, 0)]
    while pending:
        pid, depth = pending.pop()
        for child in children.get(pid, []):
            if child in visited:
                continue
            visited.add(child)
            found.append((child, depth + 1))
            pending.append((child, depth + 1))
    return found


def merge_external(aggregated, pid, row, role, depth, data_directory):
    entry = aggregated.setdefault(
        pid,
        {
            "pid": pid,
            "ppid": row["ppid"],
            "role": role,
            "depth": depth,
            "command": row["command"],
            "peak_resident_bytes": 0,
            "samples_present": 0,
            "names_application_data_directory": bool(
                data_directory and str(data_directory) in row["command"]
            ),
        },
    )
    entry["peak_resident_bytes"] = max(
        entry["peak_resident_bytes"], row["resident_bytes"]
    )
    entry["samples_present"] += 1


def sample_window(
    desktop_pid,
    service_pid,
    seconds,
    interval,
    read_table=process_table,
    read_app=None,
    external_interval=EXTERNAL_SAMPLE_INTERVAL_SECONDS,
    monotonic=time.monotonic,
    sleep=time.sleep,
    data_directory=None,
):
    if seconds < MINIMUM_SECONDS:
        raise ValueError(f"sampling needs at least {MINIMUM_SECONDS} seconds")
    if interval < MINIMUM_INTERVAL_SECONDS or interval > seconds:
        raise ValueError("sampling interval is outside the bounded range")
    samples = []
    gaps = []
    sampling_errors = []
    external = {}
    external_peak_bytes = 0
    started = monotonic()
    deadline = started + seconds
    next_sample_at = started
    ended_early = False
    table = None
    next_external = 0.0
    consecutive_app_errors = 0
    while True:
        now = monotonic()
        if now < next_sample_at:
            sleep(min(next_sample_at - now, deadline - now))
            continue
        if now > deadline:
            break
        elapsed = now - started
        refresh_external = True
        if read_app is None:
            table = read_table()
            rows = table
        else:
            try:
                rows = read_app((desktop_pid, service_pid))
                consecutive_app_errors = 0
            except MeasureError as error:
                consecutive_app_errors += 1
                sampling_errors.append(
                    {"elapsed_seconds": round(elapsed, 3), "reason": str(error)}
                )
                if consecutive_app_errors >= 5:
                    raise
                sleep(min(interval, seconds - elapsed))
                continue
            if table is None or elapsed >= next_external:
                try:
                    table = read_table()
                    next_external = elapsed + external_interval
                except MeasureError as error:
                    sampling_errors.append(
                        {"elapsed_seconds": round(elapsed, 3), "reason": str(error)}
                    )
                    table = None
            else:
                refresh_external = False
        desktop_row = rows.get(desktop_pid)
        service_row = rows.get(service_pid)
        missing = [
            name
            for name, row in (("desktop", desktop_row), ("service", service_row))
            if row is None
        ]
        combined = None
        if not missing:
            combined = desktop_row["resident_bytes"] + service_row["resident_bytes"]
        sample = {
            "timestamp": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
            "elapsed_seconds": round(elapsed, 3),
            "desktop_pid": desktop_pid,
            "desktop_resident_bytes": None if desktop_row is None else desktop_row["resident_bytes"],
            "desktop_cpu_percent": None if desktop_row is None else desktop_row["cpu_percent"],
            "service_pid": service_pid,
            "service_resident_bytes": None if service_row is None else service_row["resident_bytes"],
            "service_cpu_percent": None if service_row is None else service_row["cpu_percent"],
            "combined_resident_bytes": combined,
        }
        samples.append(sample)
        if missing:
            gaps.append(
                {
                    "elapsed_seconds": sample["elapsed_seconds"],
                    "missing": missing,
                }
            )
            if len(missing) == 2:
                ended_early = True
                break
        if table is not None and refresh_external:
            external_total = 0
            for root_pid, role in ((desktop_pid, "desktop"), (service_pid, "service")):
                if table.get(root_pid) is None:
                    continue
                for pid, depth in descendants(table, root_pid):
                    row = table[pid]
                    merge_external(
                        external,
                        pid,
                        row,
                        f"{role}_descendant",
                        depth,
                        data_directory,
                    )
                    external_total += row["resident_bytes"]
            external_peak_bytes = max(external_peak_bytes, external_total)
        next_sample_at += interval
        after_sample = monotonic()
        while next_sample_at <= after_sample:
            next_sample_at += interval
        if next_sample_at > deadline:
            next_sample_at = deadline
            if after_sample >= next_sample_at:
                break
    complete = [sample for sample in samples if sample["combined_resident_bytes"] is not None]
    if not complete:
        raise MissingProcessError(
            f"neither app process could be sampled (desktop {desktop_pid}, service {service_pid})"
        )
    return {
        "samples": samples,
        "complete_samples": complete,
        "gaps": gaps,
        "ended_early": ended_early,
        "external_processes": sorted(
            external.values(), key=lambda entry: entry["pid"]
        ),
        "external_peak_sampled_bytes": external_peak_bytes,
        "sampling_errors": sampling_errors,
        "sampled_seconds": samples[-1]["elapsed_seconds"],
    }


def ancestor_pids(table, pid):
    ancestors = set()
    current = table.get(pid)
    while current is not None:
        parent = current["ppid"]
        if parent in ancestors or parent == pid:
            break
        ancestors.add(parent)
        current = table.get(parent)
    return ancestors


def external_outside_tree(table, app_pids, data_directory):
    if not data_directory:
        return []
    needle = str(data_directory)
    excluded = set(app_pids) | {os.getpid()} | ancestor_pids(table, os.getpid())
    outside = []
    for pid, row in table.items():
        if pid in excluded:
            continue
        if needle in row["command"]:
            outside.append(
                {
                    "pid": pid,
                    "ppid": row["ppid"],
                    "resident_bytes": row["resident_bytes"],
                    "command": row["command"],
                }
            )
    return sorted(outside, key=lambda entry: entry["pid"])


def binary_identity(path):
    path = Path(path)
    if not path.is_file():
        return {"path": str(path), "exists": False}
    return {
        "path": str(path.resolve()),
        "exists": True,
        "size_bytes": path.stat().st_size,
        "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
    }


def host_description():
    host = {
        "platform": platform.platform(),
        "machine": platform.machine(),
        "python": platform.python_version(),
        "logical_cores": os.cpu_count(),
        "physical_memory_bytes": None,
    }
    try:
        if sys.platform == "darwin":
            completed = subprocess.run(
                ["sysctl", "-n", "hw.memsize"],
                capture_output=True,
                text=True,
                timeout=5,
            )
            if completed.returncode == 0:
                host["physical_memory_bytes"] = int(completed.stdout.strip())
        elif sys.platform.startswith("linux"):
            for line in Path("/proc/meminfo").read_text().splitlines():
                if line.startswith("MemTotal:"):
                    host["physical_memory_bytes"] = int(line.split()[1]) * 1024
                    break
    except (OSError, ValueError, subprocess.TimeoutExpired):
        host["physical_memory_bytes"] = None
    return host


def measure_pids(
    desktop_pid,
    service_pid,
    seconds,
    interval,
    *,
    mode="attach",
    idle=False,
    list_only=False,
    data_directory=None,
    desktop_bin=None,
    service_bin=None,
    read_table=process_table,
    monotonic=time.monotonic,
    sleep=time.sleep,
    extra_limitations=(),
):
    table = read_table()
    for name, pid in (("desktop", desktop_pid), ("service", service_pid)):
        if table.get(pid) is None:
            raise MissingProcessError(f"{name} process {pid} is not running")
        if pid == os.getpid():
            raise MeasureError(f"refusing to measure the measuring process as {name}")
    window = sample_window(
        desktop_pid,
        service_pid,
        seconds,
        interval,
        read_table=read_table,
        read_app=app_process_rows if read_table is process_table else None,
        monotonic=monotonic,
        sleep=sleep,
        data_directory=data_directory,
    )
    peak = max(
        sample["combined_resident_bytes"] for sample in window["complete_samples"]
    )
    individual_peak = {
        "desktop_resident_bytes": max(
            sample["desktop_resident_bytes"] for sample in window["complete_samples"]
        ),
        "service_resident_bytes": max(
            sample["service_resident_bytes"] for sample in window["complete_samples"]
        ),
    }
    identity = read_table()
    desktop_identity = identity.get(desktop_pid, {})
    service_identity = identity.get(service_pid, {})
    outside = external_outside_tree(
        identity, {desktop_pid, service_pid}, data_directory
    )
    gaps = list(window["gaps"])
    gaps.extend(
        {
            "elapsed_seconds": None,
            "attribution": "process names the application-data directory but is outside both app process trees",
            "process": entry,
        }
        for entry in outside
    )
    limitations = [
        "The combined figure is a sampled peak; it is not proof that no spike occurred between samples.",
        "Resident-set sums double-count shared pages mapped into both app processes.",
        "External provider, tool, and workload processes are reported separately and excluded from the app combined peak.",
        "Provider or tool processes that start and exit between samples, or that are reparented without naming the application-data directory, are not observed.",
        "GPU allocations are unattributed; no GPU residency is subtracted from either app process.",
        *extra_limitations,
    ]
    if mode == "attach":
        limitations.append(
            "The launch record names only the owned service; the desktop PID was supplied explicitly."
        )
    passed = (
        peak <= MEMORY_LIMIT_BYTES
        and not gaps
        and not window["ended_early"]
        and window["sampled_seconds"] >= seconds - interval
    )
    reasons = []
    if peak > MEMORY_LIMIT_BYTES:
        reasons.append(
            f"combined sampled peak {peak} bytes exceeds {MEMORY_LIMIT_BYTES} bytes"
        )
    if gaps:
        reasons.append(
            f"{len(gaps)} sample(s) lacked a readable app process or clean attribution"
        )
    if window["ended_early"]:
        reasons.append("both app processes disappeared before the window completed")
    if window["sampled_seconds"] < seconds - interval:
        reasons.append(
            f"sampling stopped at {window['sampled_seconds']}s of {seconds}s"
        )
    if not reasons:
        reasons.append(
            f"combined sampled peak {peak} bytes is within {MEMORY_LIMIT_BYTES} bytes"
        )
    return {
        "scope": "Combined desktop and service resident memory for one DeskBound application; external workloads and GPU allocations are reported separately.",
        "status": "passed" if passed else "failed",
        "host": host_description(),
        "binaries": {
            "desktop": binary_identity(desktop_bin) if desktop_bin else {
                "path": desktop_identity.get("command", ""),
                "exists": True,
            },
            "service": binary_identity(service_bin) if service_bin else {
                "path": service_identity.get("command", ""),
                "exists": True,
            },
        },
        "scenario": {
            "mode": mode,
            "label": "soak" if seconds >= 600 else "sample",
            "seconds": seconds,
            "interval_seconds": interval,
            "idle": idle,
            "list_only": list_only,
            "data_dir": None if data_directory is None else str(data_directory),
        },
        "processes": {
            "desktop": {
                "pid": desktop_pid,
                "command": desktop_identity.get("command", ""),
            },
            "service": {
                "pid": service_pid,
                "command": service_identity.get("command", ""),
            },
        },
        "samples": window["samples"],
        "sample_count": len(window["samples"]),
        "sampled_seconds": window["sampled_seconds"],
        "combined_peak_bytes": peak,
        "individual_peak_bytes": individual_peak,
        "sum_of_individual_peaks_bytes": individual_peak["desktop_resident_bytes"]
        + individual_peak["service_resident_bytes"],
        "thresholds": {
            "combined_limit_bytes": MEMORY_LIMIT_BYTES,
            "within_limit": peak <= MEMORY_LIMIT_BYTES,
            "comparison": "sampled peak of paired RSS sums",
        },
        "external_processes": window["external_processes"],
        "external_peak_sampled_bytes": window["external_peak_sampled_bytes"],
        "gpu": {
            "attributed_bytes": None,
            "subtracted_bytes": 0,
            "method": "unavailable_standard_library",
            "notes": list(GPU_NOTES),
        },
        "attribution_gaps": gaps
        + [
            {"reason": error["reason"], "elapsed_seconds": error["elapsed_seconds"]}
            for error in window.get("sampling_errors", [])
        ],
        "limitations": limitations,
        "measurement": "One process-table snapshot per sample pairs desktop and service RSS at the same instant; the peak is the maximum of those paired sums. macOS uses ps RSS (KiB) and macOS ru_maxrss is not used. Linux reads /proc VmRSS.",
        "result": {"passed": passed, "reasons": reasons},
    }


def report_exit_code(report):
    return 0 if report.get("result", {}).get("passed") else 1


def read_launch_record(path):
    try:
        record = json.loads(Path(path).read_text())
    except (OSError, json.JSONDecodeError):
        return None
    if not isinstance(record, dict):
        return None
    return record


def wait_for_launch_record(path, expected_service_pid, deadline, process=None):
    while time.monotonic() < deadline:
        if process is not None and process.poll() is not None:
            return None
        record = read_launch_record(path)
        if record and record.get("service_pid") == expected_service_pid:
            return record
        time.sleep(0.1)
    return None


def wait_for_processes(table_reader, pids, deadline):
    while time.monotonic() < deadline:
        table = table_reader()
        if all(pid in table for pid in pids):
            return table
        time.sleep(0.1)
    return None


def prepare_data_directory(path, reuse):
    path = Path(path)
    if path.exists():
        if any(path.iterdir()) and not reuse:
            raise MeasureError(
                f"application-data directory {path} is not empty; pass --reuse-data-dir to use it"
            )
    path.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(path, 0o700)
    return path


def desktop_launch_arguments(
    desktop_bin, endpoint, seconds, idle, list_only
):
    arguments = [
        str(desktop_bin),
        "--service-url",
        endpoint,
        "--benchmark-seconds",
        str(math.ceil(seconds) + 5),
    ]
    if idle:
        arguments.append("--idle")
    if list_only:
        arguments.append("--list-only")
    return arguments


def terminate_child(process):
    if process is None or process.poll() is not None:
        return None
    process.terminate()
    try:
        return process.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
    except subprocess.TimeoutExpired:
        process.kill()
        return process.wait()


def launch_and_measure(arguments):
    for binary, name in (
        (arguments.desktop_bin, "desktop"),
        (arguments.service_bin, "service"),
    ):
        if not Path(binary).is_file():
            raise MissingProcessError(f"{name} binary {binary} does not exist")
    if arguments.data_dir is None:
        data_directory = Path(
            tempfile.mkdtemp(prefix="deskbound-combined-data-")
        )
        remove_data_directory = True
    else:
        data_directory = prepare_data_directory(
            arguments.data_dir, arguments.reuse_data_dir
        )
        remove_data_directory = False
    log_directory = Path(tempfile.mkdtemp(prefix="deskbound-combined-logs-"))
    token = secrets.token_hex(32)
    token_file = data_directory / "token"
    descriptor = os.open(token_file, os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
    with os.fdopen(descriptor, "w") as handle:
        handle.write(token)
    env = {**os.environ, "DESKBOUND_TOKEN": token}
    service = None
    desktop = None
    service_log = (log_directory / "service.log").open("wb")
    desktop_log = (log_directory / "desktop.log").open("wb")
    try:
        service = subprocess.Popen(
            [
                str(arguments.service_bin),
                "--data-dir",
                str(data_directory),
                "--port",
                "0",
            ],
            stdout=service_log,
            stderr=subprocess.STDOUT,
            env=env,
        )
        record = wait_for_launch_record(
            data_directory / "launch.json",
            service.pid,
            time.monotonic() + STARTUP_TIMEOUT_SECONDS,
            process=service,
        )
        if record is None:
            raise MissingProcessError(
                f"service {service.pid} did not publish a launch record within {STARTUP_TIMEOUT_SECONDS}s; log: {log_directory / 'service.log'}"
            )
        endpoint = record.get("endpoint")
        if not isinstance(endpoint, str):
            raise MeasureError("launch record has no usable endpoint")
        desktop = subprocess.Popen(
            desktop_launch_arguments(
                arguments.desktop_bin,
                endpoint,
                arguments.seconds,
                arguments.idle,
                arguments.list_only,
            ),
            stdout=desktop_log,
            stderr=subprocess.STDOUT,
            env=env,
        )
        if wait_for_processes(
            process_table,
            (desktop.pid, service.pid),
            time.monotonic() + STARTUP_TIMEOUT_SECONDS,
        ) is None:
            raise MissingProcessError(
                f"desktop {desktop.pid} and service {service.pid} were not both observable within {STARTUP_TIMEOUT_SECONDS}s"
            )
        report = measure_pids(
            desktop.pid,
            service.pid,
            arguments.seconds,
            arguments.interval,
            mode="launch",
            idle=arguments.idle,
            list_only=arguments.list_only,
            data_directory=data_directory,
            desktop_bin=arguments.desktop_bin,
            service_bin=arguments.service_bin,
            extra_limitations=(
                f"Launch logs are retained at {log_directory}.",
            ),
        )
    finally:
        terminate_child(desktop)
        terminate_child(service)
        service_log.close()
        desktop_log.close()
        if remove_data_directory and not arguments.keep_data_dir:
            shutil.rmtree(data_directory, ignore_errors=True)
        report_logs = {
            "directory": str(log_directory),
            "service": str(log_directory / "service.log"),
            "desktop": str(log_directory / "desktop.log"),
        }
    report["logs"] = report_logs
    report["runtime_cleanup"] = {
        "desktop_exit_code": None if desktop is None else desktop.returncode,
        "service_exit_code": None if service is None else service.returncode,
        "data_directory_retained": not remove_data_directory
        or arguments.keep_data_dir,
    }
    return report


def attach_and_measure(arguments):
    desktop_pid = arguments.desktop
    service_pid = arguments.service
    if service_pid is None:
        if arguments.data_dir is None:
            raise MeasureError(
                "attach mode needs --service PID or --data-dir with a launch record"
            )
        record = read_launch_record(Path(arguments.data_dir) / "launch.json")
        if record is None:
            raise MissingProcessError(
                f"no readable launch record in {arguments.data_dir}"
            )
        service_pid = record.get("service_pid")
        if not isinstance(service_pid, int) or service_pid <= 0:
            raise MeasureError("launch record has no usable service PID")
    if desktop_pid is None:
        raise MeasureError(
            "attach mode needs an explicit --desktop PID; the launch record names only the service"
        )
    if desktop_pid == service_pid:
        raise MeasureError("desktop and service PIDs must differ")
    return measure_pids(
        desktop_pid,
        service_pid,
        arguments.seconds,
        arguments.interval,
        mode="attach",
        idle=arguments.idle,
        list_only=arguments.list_only,
        data_directory=arguments.data_dir,
        desktop_bin=arguments.desktop_bin if arguments.desktop_bin.is_file() else None,
        service_bin=arguments.service_bin if arguments.service_bin.is_file() else None,
    )


def failure_report(arguments, reason):
    return {
        "scope": "Combined desktop and service resident memory; the run failed before a valid sample was available.",
        "status": "failed",
        "host": host_description(),
        "binaries": {
            "desktop": binary_identity(arguments.desktop_bin),
            "service": binary_identity(arguments.service_bin),
        },
        "scenario": {
            "mode": "launch" if arguments.launch else "attach",
            "seconds": arguments.seconds,
            "interval_seconds": arguments.interval,
            "idle": arguments.idle,
            "list_only": arguments.list_only,
            "data_dir": None
            if arguments.data_dir is None
            else str(arguments.data_dir),
        },
        "samples": [],
        "combined_peak_bytes": None,
        "thresholds": {
            "combined_limit_bytes": MEMORY_LIMIT_BYTES,
            "within_limit": None,
            "comparison": "no valid paired sample",
        },
        "external_processes": [],
        "gpu": {
            "attributed_bytes": None,
            "subtracted_bytes": 0,
            "method": "unavailable_standard_library",
            "notes": list(GPU_NOTES),
        },
        "attribution_gaps": [{"reason": reason}],
        "limitations": [
            "No combined peak is reported because the app processes could not be paired.",
        ],
        "result": {"passed": False, "reasons": [reason]},
    }


CONSUMER_SOURCE = """
import sys
size = int(sys.argv[1])
buffer = bytearray(size)
for offset in range(0, size, 4096):
    buffer[offset] = 1
print("ready", flush=True)
sys.stdin.buffer.read()
"""


class ResidentConsumer:
    def __init__(self, requested_bytes):
        self.requested_bytes = requested_bytes
        self.process = None

    def __enter__(self):
        self.process = subprocess.Popen(
            [sys.executable, "-c", CONSUMER_SOURCE, str(self.requested_bytes)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
        )
        selector = selectors.DefaultSelector()
        selector.register(self.process.stdout, selectors.EVENT_READ)
        line = ""
        deadline = time.monotonic() + READY_TIMEOUT_SECONDS
        try:
            while time.monotonic() < deadline:
                remaining = max(0.0, deadline - time.monotonic())
                if not selector.select(min(0.25, remaining)):
                    if self.process.poll() is not None:
                        break
                    continue
                line = self.process.stdout.readline()
                break
        finally:
            selector.close()
        if line.strip() != "ready":
            self.stop()
            raise MeasureError(
                f"resident consumer exited before reporting readiness: {self.process.returncode}"
            )
        self.wait_for_resident()
        return self

    def wait_for_resident(self, timeout=READY_TIMEOUT_SECONDS):
        deadline = time.monotonic() + timeout
        minimum = int(self.requested_bytes * 0.8)
        while time.monotonic() < deadline:
            table = process_table()
            row = table.get(self.process.pid)
            if row and row["resident_bytes"] >= minimum:
                return row["resident_bytes"]
            if self.process.poll() is not None:
                raise MeasureError("resident consumer exited while growing")
            time.sleep(0.05)
        raise MeasureError(
            f"resident consumer {self.process.pid} did not reach {minimum} bytes in time"
        )

    def stop(self):
        if self.process is None:
            return
        if self.process.stdin is not None:
            try:
                self.process.stdin.close()
            except OSError:
                pass
        terminate_child(self.process)
        if self.process.stdout is not None:
            self.process.stdout.close()

    def __exit__(self, exc_type, exc_value, traceback):
        self.stop()


def fake_table(rows):
    return {
        pid: {
            "ppid": ppid,
            "resident_bytes": resident_bytes,
            "cpu_percent": 0.0,
            "command": command,
        }
        for pid, ppid, resident_bytes, command in rows
    }


def self_test():
    tables = [
        fake_table(
            [
                (10, 1, 100_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service"),
                (30, 10, 400_000_000, "codex tool"),
            ]
        ),
        fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 100_000_000, "deskbound-service"),
                (30, 10, 400_000_000, "codex tool"),
            ]
        ),
        fake_table(
            [
                (10, 1, 10_000_000, "deskbound-desktop"),
                (20, 1, 10_000_000, "deskbound-service"),
                (30, 10, 400_000_000, "codex tool"),
            ]
        ),
    ]
    sequence = iter(tables)
    clock = [0.0]

    def fake_monotonic():
        return clock[0]

    def fake_sleep(seconds):
        clock[0] += seconds

    report = measure_pids(
        10,
        20,
        2.0,
        1.0,
        read_table=lambda: next(sequence, tables[-1]),
        monotonic=fake_monotonic,
        sleep=fake_sleep,
    )
    if report["combined_peak_bytes"] != 110_000_000:
        raise MeasureError("paired-sum peak accounting is incorrect")
    if report["external_processes"][0]["peak_resident_bytes"] != 400_000_000:
        raise MeasureError("external workload was not reported separately")
    if report["result"]["passed"] is not True:
        raise MeasureError("within-budget synthetic run did not pass")
    over_budget_table = fake_table(
        [
            (10, 1, 150_000_000, "deskbound-desktop"),
            (20, 1, 100_000_000, "deskbound-service"),
        ]
    )
    over_budget = measure_pids(
        10,
        20,
        1.0,
        1.0,
        read_table=lambda: over_budget_table,
        monotonic=fake_monotonic,
        sleep=fake_sleep,
    )
    if over_budget["result"]["passed"] is not False:
        raise MeasureError("over-budget synthetic run passed")
    with ResidentConsumer(16_000_000) as first, ResidentConsumer(16_000_000) as second:
        real = measure_pids(first.process.pid, second.process.pid, 1.0, 0.2)
    if not real["result"]["passed"] or real["combined_peak_bytes"] < 24_000_000:
        raise MeasureError("real controlled-process accounting did not pass")
    if real["external_processes"]:
        raise MeasureError("unrelated processes were attributed as app descendants")
    print("measure_combined self-test passed")
    return 0


def parse_arguments(argv=None):
    parser = argparse.ArgumentParser(
        description="Measure DeskBound desktop and service combined resident memory"
    )
    parser.add_argument("--desktop", type=int, help="explicit desktop PID")
    parser.add_argument("--service", type=int, help="explicit service PID")
    parser.add_argument("--launch", action="store_true", help="launch both binaries")
    parser.add_argument("--desktop-bin", type=Path, default=DEFAULT_DESKTOP_BIN)
    parser.add_argument("--service-bin", type=Path, default=DEFAULT_SERVICE_BIN)
    parser.add_argument("--data-dir", type=Path)
    parser.add_argument("--reuse-data-dir", action="store_true")
    parser.add_argument("--keep-data-dir", action="store_true")
    parser.add_argument("--seconds", type=float, default=DEFAULT_SECONDS)
    parser.add_argument("--interval", type=float, default=DEFAULT_INTERVAL_SECONDS)
    parser.add_argument("--idle", action="store_true")
    parser.add_argument("--list-only", action="store_true")
    parser.add_argument("--report", type=Path, default=DEFAULT_REPORT)
    parser.add_argument("--self-test", action="store_true")
    arguments = parser.parse_args(argv)
    if arguments.self_test:
        return arguments
    if arguments.seconds < MINIMUM_SECONDS:
        parser.error(f"--seconds must be at least {MINIMUM_SECONDS}")
    if not MINIMUM_INTERVAL_SECONDS <= arguments.interval <= arguments.seconds:
        parser.error(
            f"--interval must be between {MINIMUM_INTERVAL_SECONDS} and --seconds"
        )
    if arguments.launch and (arguments.desktop or arguments.service):
        parser.error("--launch cannot be combined with explicit PIDs")
    if not arguments.launch and arguments.desktop is None:
        parser.error("attach mode requires --desktop PID")
    return arguments


def write_report(report, path):
    path = Path(path)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(report, indent=2) + "\n")
    return path


def main(argv=None):
    arguments = parse_arguments(argv)
    if arguments.self_test:
        return self_test()
    try:
        report = launch_and_measure(arguments) if arguments.launch else attach_and_measure(arguments)
    except (MeasureError, OSError, subprocess.SubprocessError) as error:
        report = failure_report(arguments, str(error))
    path = write_report(report, arguments.report)
    summary = {
        key: value
        for key, value in report.items()
        if key not in {"samples", "external_processes"}
    }
    print(json.dumps(summary, indent=2))
    print(f"report: {path.resolve()}")
    if report["result"].get("passed") is not True:
        for reason in report["result"].get("reasons", []):
            print(f"failure: {reason}", file=sys.stderr)
    return report_exit_code(report)


if __name__ == "__main__":
    sys.exit(main())
