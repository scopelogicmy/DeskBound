#!/usr/bin/env python3
"""Exercise a bounded DeskBound workflow with native macOS pointer and keyboard input."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import selectors
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from check_live_provider import post
from check_chief_ui import configure_simulated_profile


def launch_service(binary, data, token, log_path):
    log = log_path.open("w")
    service = subprocess.Popen(
        [str(binary), "--data-dir", str(data), "--port", "0"],
        cwd=ROOT,
        env={**os.environ, "DESKBOUND_TOKEN": token},
        stdout=subprocess.PIPE,
        stderr=log,
        text=True,
    )
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(service.stdout, selectors.EVENT_READ)
            if not selector.select(20):
                raise TimeoutError("Service did not publish its loopback endpoint")
            line = service.stdout.readline().strip()
        if " at http://" not in line:
            raise RuntimeError(f"Service launch record was unexpected: {line}")
        return service, log, line.split(" at ", 1)[1]
    except Exception:
        stop_owned(service)
        log.close()
        raise


def stop_owned(process):
    if process is None or process.poll() is not None:
        return
    process.terminate()
    try:
        process.wait(timeout=8)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def native(pid, *arguments):
    result = subprocess.run(
        ["swift", str(ROOT / "scripts" / "native_journey.swift"), str(pid), *arguments],
        cwd=ROOT,
        capture_output=True,
        text=True,
        timeout=45,
    )
    if result.returncode:
        message = result.stderr.strip() or result.stdout.strip()
        raise RuntimeError(message)
    return result.stdout.strip()


def capture(pid, output, name):
    path = output / f"{name}.png"
    subprocess.run(
        [sys.executable, str(ROOT / "scripts" / "capture_native.py"), "--pid", str(pid), "--output", str(path)],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
        timeout=50,
    )
    if not path.is_file() or path.stat().st_size < 100:
        raise RuntimeError(f"Native window capture failed: {path}")
    return str(path)


def wait_for_objective(endpoint, token, goal, timeout=12):
    deadline = time.monotonic() + timeout
    latest = None
    while time.monotonic() < deadline:
        latest = post(endpoint, token, {"type": "snapshot"})["snapshot"]
        matches = [item for item in latest.get("objectives", []) if item.get("request", {}).get("goal") == goal]
        if len(matches) == 1:
            return matches[0], latest
        time.sleep(0.15)
    raise TimeoutError(f"Service snapshot did not contain exactly one UI-created objective; observed {latest}")


def run(args):
    if sys.platform != "darwin":
        raise RuntimeError("Native input journey currently supports macOS only")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    binary_dir = args.bin_dir.resolve()
    if args.release and not args.build and args.bin_dir == ROOT / "target/debug":
        binary_dir = ROOT / "target/release"
    service_binary = binary_dir / "deskbound-service"
    desktop_binary = binary_dir / "deskbound-desktop"
    if args.build:
        subprocess.run(["cargo", "build", "-p", "deskbound-service", "-p", "deskbound-desktop"] + (["--release"] if args.release else []), cwd=ROOT, check=True)
        binary_dir = ROOT / "target" / ("release" if args.release else "debug")
        service_binary = binary_dir / "deskbound-service"
        desktop_binary = binary_dir / "deskbound-desktop"
    if not service_binary.is_file() or not desktop_binary.is_file():
        raise RuntimeError(f"Service and desktop binaries are required in {binary_dir}")

    token = secrets.token_hex(32)
    goal = "Native journey objective " + secrets.token_hex(4)
    captures = []
    service = desktop = None
    service_log = None
    desktop_log = output / "desktop.log"
    with tempfile.TemporaryDirectory(prefix="deskbound-native-journey-") as temp:
        temp_path = Path(temp)
        workspace = temp_path / "workspace.json"
        service, service_log, endpoint = launch_service(
            service_binary, temp_path / "service-state", token, output / "service.log"
        )
        try:
            configure_simulated_profile(endpoint, token, "chief", "Chief (simulated native QA)", "chief")
            with desktop_log.open("w") as log:
                desktop = subprocess.Popen(
                    [str(desktop_binary), "--service-url", endpoint, "--new-task", "--window-width", "1220", "--window-height", "800", "--workspace-file", str(workspace)],
                    cwd=ROOT,
                    env={**os.environ, "DESKBOUND_TOKEN": token},
                    stdout=log,
                    stderr=subprocess.STDOUT,
                )
                try:
                    deadline = time.monotonic() + 25
                    initial_capture = None
                    while time.monotonic() < deadline:
                        if desktop.poll() is not None:
                            raise RuntimeError(f"Desktop exited before native interaction; see {desktop_log}")
                        try:
                            initial_capture = capture(desktop.pid, output, "01-objective-form")
                            break
                        except subprocess.CalledProcessError:
                            time.sleep(0.25)
                    else:
                        raise TimeoutError("Owned DeskBound window did not appear")

                    captures.append({"step": "objective_form", "path": initial_capture})
                    native(desktop.pid, "state")
                    native(desktop.pid, "offset", "New objective for Chief", "250", "55")
                    native(desktop.pid, "type", goal)
                    native(desktop.pid, "offset", "Project folder", "210", "0")
                    native(desktop.pid, "type", str(ROOT.resolve()))
                    native(desktop.pid, "click", "Create objective")
                    objective, snapshot = wait_for_objective(endpoint, token, goal)
                    chief_task = next(
                        (task for task in snapshot.get("tasks", []) if task.get("id") == objective.get("chief_task_id")),
                        None,
                    )
                    if chief_task is None or chief_task.get("configuration", {}).get("runtime") != "simulated":
                        raise RuntimeError("UI-created objective did not retain a verifiable simulated Chief task configuration")
                    captures.append({"step": "objective_created", "path": capture(desktop.pid, output, "02-objective-created")})

                    native(desktop.pid, "click", "Settings")
                    time.sleep(0.5)
                    captures.append({"step": "settings", "path": capture(desktop.pid, output, "03-settings")})
                    native(desktop.pid, "click", "Reduce motion and use slower scene updates")
                    deadline = time.monotonic() + 8
                    persisted = None
                    while time.monotonic() < deadline:
                        if workspace.is_file():
                            try:
                                persisted = json.loads(workspace.read_text())
                            except json.JSONDecodeError:
                                persisted = None
                            if persisted and persisted.get("reduced_motion") is True:
                                break
                        time.sleep(0.15)
                    if not persisted or persisted.get("reduced_motion") is not True:
                        raise RuntimeError("Native settings click did not persist reduced_motion=true in the isolated workspace file")
                    persisted_copy = output / "workspace.json"
                    persisted_copy.write_text(json.dumps(persisted, indent=2) + "\n")
                    captures.append({"step": "settings_saved", "path": capture(desktop.pid, output, "04-settings-saved")})

                    report = {
                        "status": "passed",
                        "scope": "Actual native macOS CGEvent pointer/Unicode keyboard input to the DeskBound window identified by owned PID; an explicitly simulated Chief profile is used; objective verified through isolated service snapshot; local setting verified in isolated workspace persistence.",
                        "runtime_scope": "The Chief profile was set to the simulated runtime before the UI created the objective. This does not prove live-provider compatibility.",
                        "objective": {"id": objective["id"], "goal": objective["request"]["goal"], "project_path": objective["request"]["project_path"]},
                        "service_snapshot_objective_count": len(snapshot.get("objectives", [])),
                        "chief_task": {"id": chief_task["id"], "runtime": chief_task["configuration"]["runtime"], "status": chief_task["state"]},
                        "reduced_motion_persisted": persisted["reduced_motion"],
                        "persisted_workspace_evidence": str(persisted_copy.resolve()),
                        "captures": captures,
                        "service_log": str((output / "service.log").resolve()),
                        "desktop_log": str(desktop_log.resolve()),
                        "build_provenance": build_provenance(binary_dir),
                        "limitations": ["Accessibility and Screen Recording permissions are required on macOS.", "No jobs or evidence were pre-seeded; this bounded path proves objective intake and local settings persistence only."],
                    }
                    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
                    print(json.dumps({"status": report["status"], "objective_id": objective["id"], "captures": captures}, indent=2))
                finally:
                    stop_owned(desktop)
        finally:
            stop_owned(service)
            if service and service.stdout:
                service.stdout.close()
            if service_log:
                service_log.close()
    return 0


def build_provenance(binary_dir):
    def digest(path):
        return hashlib.sha256(path.read_bytes()).hexdigest()

    revision = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.strip()
    changes = subprocess.run(["git", "status", "--porcelain"], cwd=ROOT, capture_output=True, text=True, check=True).stdout.splitlines()
    sources = [ROOT / "scripts" / name for name in ("check_native_journey.py", "native_journey.swift", "test_native_journey.py")]
    return {
        "git_revision": revision,
        "working_tree_dirty": bool(changes),
        "dirty_paths": changes,
        "binaries": {
            name: {"path": str((binary_dir / name).resolve()), "sha256": digest(binary_dir / name)}
            for name in ("deskbound-service", "deskbound-desktop")
        },
        "sources": {path.name: digest(path) for path in sources},
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/debug")
    parser.add_argument("--build", action="store_true", help="Build service and desktop before running")
    parser.add_argument("--release", action="store_true", help="Use the release profile with --build")
    args = parser.parse_args()
    existed = args.output.exists()
    try:
        return run(args)
    except Exception as error:
        if not existed and args.output.is_dir():
            evidence = sorted(str(path.resolve()) for path in args.output.glob("*.png"))
            (args.output / "run-error.json").write_text(json.dumps({"status": "failed", "reason": str(error), "captures": evidence}, indent=2) + "\n")
        print(f"check_native_journey: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
