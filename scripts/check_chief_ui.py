#!/usr/bin/env python3
"""Capture bounded native DeskBound first-run, workflow, and settings views."""

import argparse
import json
import os
from pathlib import Path
import secrets
import selectors
import struct
import subprocess
import sys
import tempfile
import time
from datetime import datetime, timezone
import uuid

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))
from check_live_provider import post


def workflow(endpoint, token, command):
    return post(endpoint, token, {"type": "workflow", "command": command})["response"]


def configure_simulated_profile(endpoint, token, identifier, name, role):
    snapshot = post(endpoint, token, {"type": "snapshot"})["snapshot"]
    configuration = next(
        (item for item in snapshot["agents"] if item["id"] == identifier and item["role"] == role),
        None,
    )
    if configuration is None:
        raise RuntimeError(f"Expected default {role} profile {identifier!r} was not present")
    configuration = dict(configuration)
    configuration.update(
        name=name,
        runtime="simulated",
        model="simulated",
        instructions=f"Review the assigned {role} evidence and return a concise report.",
        allow_edits=False,
        allow_shell=False,
        require_approval=False,
    )
    post(
        endpoint,
        token,
        {
            "type": "configure_agent",
            "configuration": configuration,
        },
    )


def create_project(path):
    path.mkdir(parents=True)
    readme = path / "README.md"
    readme.write_text(
        "# Chief UI evidence fixture\n\n"
        "The Scout reviewed this real file for the native UI capture.\n"
        "Evidence marker: chief-ui-native-artifact.\n"
    )
    subprocess.run(["git", "init", "-b", "main"], cwd=path, check=True, capture_output=True, text=True)
    subprocess.run(["git", "config", "user.name", "DeskBound UI Fixture"], cwd=path, check=True)
    subprocess.run(
        ["git", "config", "user.email", "ui-fixture@deskbound.invalid"],
        cwd=path,
        check=True,
    )
    subprocess.run(["git", "add", "README.md"], cwd=path, check=True)
    subprocess.run(
        ["git", "commit", "-m", "test: seed Chief UI fixture"],
        cwd=path,
        check=True,
        capture_output=True,
        text=True,
    )
    revision = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=path, text=True).strip()
    return readme.read_text(), revision


def create_seeded_workflow(endpoint, token, project, readme, revision):
    configure_simulated_profile(endpoint, token, "chief", "Chief (simulated)", "chief")
    configure_simulated_profile(endpoint, token, "scout", "Scout (simulated)", "scout")
    configured = post(endpoint, token, {"type": "snapshot"})["snapshot"]["agents"]
    for identifier, role in (("chief", "chief"), ("scout", "scout")):
        profile = next(item for item in configured if item["id"] == identifier)
        if profile["role"] != role or profile["runtime"] != "simulated" or profile["require_approval"]:
            raise RuntimeError(f"Default {role} profile was not switched to the simulated runtime")
    request = {
        "goal": "Review the project README and return one evidence-backed finding",
        "project_path": str(project.resolve()),
        "boundary": {
            "budget_units": 10,
            "deadline": None,
            "approval_rules": ["Do not publish or change production"],
            "correction_limit": 1,
        },
    }
    objective = workflow(
        endpoint,
        token,
        {"type": "create_objective", "request": request},
    )["objective"]
    job = workflow(
        endpoint,
        token,
        {
            "type": "create_job",
            "draft": {
                "objective_id": objective["id"],
                "title": "Inspect the README evidence",
                "role": "scout",
                "dependencies": [],
                "spec_revision": None,
                "instructions": "Read README.md and store its evidence marker in a durable artifact.",
                "review_of": None,
            },
        },
    )["job"]
    job = workflow(endpoint, token, {"type": "ready_job", "job_id": job["id"]})["job"]
    job = workflow(
        endpoint,
        token,
        {"type": "start_job", "job_id": job["id"], "agent_id": "scout"},
    )["job"]
    task_id = job["owner_task_id"]
    deadline = time.monotonic() + 25
    while time.monotonic() < deadline:
        snapshot = post(endpoint, token, {"type": "snapshot"})["snapshot"]
        task = next((item for item in snapshot["tasks"] if item["id"] == task_id), None)
        if task is None:
            raise RuntimeError("Seeded Scout task disappeared")
        if task["state"]["status"] == "running":
            break
        if task["state"]["status"] in {"failed", "cancelled", "interrupted"}:
            raise RuntimeError("Seeded Scout task failed before it could record evidence")
        time.sleep(0.1)
    else:
        raise TimeoutError("Seeded Scout task did not receive a desk")

    credential = post(endpoint, token, {"type": "session_credential", "task_id": task_id})["token"]
    artifact_text = f"Scout README finding\nSource revision: {revision}\n\n{readme}"
    post(
        endpoint,
        credential,
        {
            "type": "report_message",
            "task_id": task_id,
            "message_id": str(uuid.uuid4()),
            "kind": {"kind": "assistant"},
            "text": "Read the seeded project README and saved its marker as an artifact.",
            "append": False,
        },
    )
    artifact = workflow(
        endpoint,
        credential,
        {
            "type": "store_artifact",
            "upload": {
                "objective_id": objective["id"],
                "job_id": job["id"],
                "title": "Scout README finding",
                "revision": revision,
                "source": "README.md in the seeded Git project",
                "text": artifact_text,
            },
        },
    )["artifact"]
    chief_task_id = objective["chief_task_id"]
    package = {
        "schema_version": 1,
        "handoff_id": str(uuid.uuid4()),
        "objective_id": objective["id"],
        "job_id": job["id"],
        "attempt": job["attempt"],
        "run_id": task["run_id"],
        "producer": {"role": "scout", "task_id": task_id},
        "recipient": {"role": "chief", "task_id": chief_task_id},
        "created_at": datetime.now(timezone.utc).isoformat(),
        "spec": {"status": "not_yet_defined", "reason": "Scout evidence is collected before Spec criteria."},
        "goal_scope": "Inspect README.md and return the actual source evidence.",
        "boundary": request["boundary"],
        "sources": [
            {
                "location": "README.md",
                "checked_at": datetime.now(timezone.utc).isoformat(),
                "revision": revision,
            }
        ],
        "decisions": [{"claim": "The README contains the seeded evidence marker.", "evidence": [artifact]}],
        "artifacts": [artifact],
        "criterion_proof": [],
        "verification": [],
        "open_questions": [],
        "blockers": [],
        "next_action": "Chief reviews the Scout evidence and may assign Spec.",
        "stop_conditions": ["Do not publish or change production."],
        "outcome": "submitted",
        "supersedes": None,
    }
    handoff = workflow(endpoint, credential, {"type": "submit_handoff", "package": package})["package"]
    persisted_handoff = workflow(
        endpoint,
        credential,
        {"type": "read_handoff", "handoff_id": handoff["handoff_id"]},
    )["package"]
    artifact_page = workflow(
        endpoint,
        credential,
        {"type": "read_artifact", "artifact": artifact, "offset": 0, "limit": 4096},
    )["page"]
    if persisted_handoff["artifacts"] != [artifact] or artifact_page["text"] != artifact_text:
        raise RuntimeError("Stored Scout handoff or artifact read differed from the actual project evidence")
    post(
        endpoint,
        credential,
        {
            "type": "finish_task",
            "task_id": task_id,
            "success": True,
            "summary": "Recorded the README evidence for Chief review.",
            "revision": revision,
        },
    )
    board = workflow(
        endpoint,
        token,
        {"type": "read_board", "objective_id": objective["id"], "offset": 0, "limit": 20},
    )
    job_in_review = next((item for item in board["jobs"] if item["id"] == job["id"]), None)
    if job_in_review is None or job_in_review["state"].get("state") != "review":
        raise RuntimeError("Seeded Scout job did not reach Review")
    if handoff["artifacts"] != [artifact]:
        raise RuntimeError("Scout handoff does not point at the actual stored artifact")
    snapshot = post(endpoint, token, {"type": "snapshot"})["snapshot"]
    if any(task["configuration"]["runtime"] != "simulated" for task in snapshot["tasks"]):
        raise RuntimeError("A non-simulated task was created by the UI fixture")
    return {
        "objective": objective,
        "job": job_in_review,
        "task": next(item for item in snapshot["tasks"] if item["id"] == task_id),
        "handoff": handoff,
        "artifact": artifact,
        "artifact_read_matches_project_file": True,
        "snapshot": snapshot,
        "configured_profiles": [
            item
            for item in snapshot["agents"]
            if item["id"] in {"chief", "scout"}
        ],
        "seed_project_revision": revision,
        "artifact_text_bytes": len(artifact_text.encode()),
    }


def start_service(binary, data_dir, token, log_path):
    environment = {**os.environ, "DESKBOUND_TOKEN": token}
    log = log_path.open("w")
    service = subprocess.Popen(
        [str(binary), "--data-dir", str(data_dir), "--port", "0"],
        cwd=ROOT,
        env=environment,
        stdout=subprocess.PIPE,
        stderr=log,
        text=True,
    )
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(service.stdout, selectors.EVENT_READ)
            if not selector.select(20):
                raise TimeoutError("Service did not publish a launch record")
            line = service.stdout.readline().strip()
        if " at http://" not in line:
            raise RuntimeError("Service did not report its loopback endpoint")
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


def capture_scenario(binary, endpoint, token, output, name, width, height, scale=None, settings=False):
    screenshot = output / f"{name}.png"
    log_path = output / f"{name}.desktop.log"
    arguments = [
        str(binary),
        "--service-url",
        endpoint,
        "--benchmark-seconds",
        "60",
        "--window-width",
        str(width),
        "--window-height",
        str(height),
    ]
    if scale is not None:
        arguments.extend(["--ui-scale", str(scale)])
    if settings:
        arguments.append("--settings")
    environment = {**os.environ, "DESKBOUND_TOKEN": token}
    with log_path.open("w") as log:
        desktop = subprocess.Popen(
            arguments,
            cwd=ROOT,
            env=environment,
            stdout=log,
            stderr=subprocess.STDOUT,
        )
        try:
            time.sleep(2.5)
            if desktop.poll() is not None:
                raise RuntimeError(f"Desktop exited before capture: {name}; see {log_path}")
            subprocess.run(
                [
                    sys.executable,
                    str(ROOT / "scripts" / "capture_native.py"),
                    "--pid",
                    str(desktop.pid),
                    "--output",
                    str(screenshot),
                ],
                cwd=ROOT,
                check=True,
                timeout=50,
                capture_output=True,
                text=True,
            )
        finally:
            stop_owned(desktop)

    image = screenshot.read_bytes()
    if len(image) < 24 or image[:8] != b"\x89PNG\r\n\x1a\n":
        raise RuntimeError(f"Native capture is not a PNG image: {screenshot}")
    pixel_width, pixel_height = struct.unpack(">II", image[16:24])
    return {
        "scenario": name,
        "window_route": "settings" if settings else "chief_board",
        "requested_client_size": {"width": width, "height": height},
        "requested_ui_scale": scale,
        "image_pixel_size": {"width": pixel_width, "height": pixel_height},
        "image_bytes": len(image),
        "capture": str(screenshot),
        "desktop_log": str(log_path),
    }


def run(arguments):
    output = arguments.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    binary_dir = arguments.bin_dir.resolve()
    service_binary = binary_dir / "deskbound-service"
    desktop_binary = binary_dir / "deskbound-desktop"
    if not service_binary.is_file() or not desktop_binary.is_file():
        raise RuntimeError("Release service and desktop binaries are required")

    captures = []
    with tempfile.TemporaryDirectory(prefix="deskbound-chief-ui-") as temporary_root:
        temporary = Path(temporary_root)
        first_service = first_log = None
        first_service_token = secrets.token_hex(32)
        first_project = output / "fixture" / "project"
        first_project.parent.mkdir(parents=True)
        readme, revision = create_project(first_project)
        try:
            first_service, first_log, endpoint = start_service(
                service_binary,
                temporary / "chief-state",
                first_service_token,
                output / "service-first.log",
            )
            captures.append(
                capture_scenario(
                    desktop_binary,
                    endpoint,
                    first_service_token,
                    output,
                    "first-run-1220x800",
                    1220,
                    800,
                )
            )
            seeded = create_seeded_workflow(endpoint, first_service_token, first_project, readme, revision)
            (output / "workflow-seed.json").write_text(
                json.dumps(
                    {key: value for key, value in seeded.items() if key != "snapshot"},
                    indent=2,
                )
                + "\n"
            )
            (output / "service-snapshot.json").write_text(
                json.dumps(seeded["snapshot"], indent=2) + "\n"
            )
            captures.append(
                capture_scenario(
                    desktop_binary,
                    endpoint,
                    first_service_token,
                    output,
                    "loaded-review-1220x800",
                    1220,
                    800,
                )
            )
            captures.append(
                capture_scenario(
                    desktop_binary,
                    endpoint,
                    first_service_token,
                    output,
                    "settings-1220x800",
                    1220,
                    800,
                    settings=True,
                )
            )
        finally:
            stop_owned(first_service)
            if first_service and first_service.stdout:
                first_service.stdout.close()
            if first_log:
                first_log.close()

        second_service = second_log = None
        second_service_token = secrets.token_hex(32)
        try:
            second_service, second_log, second_endpoint = start_service(
                service_binary,
                temporary / "empty-state",
                second_service_token,
                output / "service-second.log",
            )
            captures.append(
                capture_scenario(
                    desktop_binary,
                    second_endpoint,
                    second_service_token,
                    output,
                    "first-run-1024x768-scale-1_25",
                    1024,
                    768,
                    scale=1.25,
                )
            )
            captures.append(
                capture_scenario(
                    desktop_binary,
                    second_endpoint,
                    second_service_token,
                    output,
                    "settings-1024x768-scale-1_25",
                    1024,
                    768,
                    scale=1.25,
                    settings=True,
                )
            )
        finally:
            stop_owned(second_service)
            if second_service and second_service.stdout:
                second_service.stdout.close()
            if second_log:
                second_log.close()

    report = {
        "status": "captured",
        "scope": "Native window captures from the release desktop connected to two private simulated services; no live providers were configured or launched.",
        "scenarios": captures,
        "seed": {
            "objective_id": seeded["objective"]["id"],
            "job_id": seeded["job"]["id"],
            "job_state": seeded["job"]["state"],
            "job_role": seeded["job"]["draft"]["role"],
            "handoff_id": seeded["handoff"]["handoff_id"],
            "artifact": seeded["artifact"],
            "artifact_bytes": seeded["artifact_text_bytes"],
            "artifact_read_matches_project_file": seeded["artifact_read_matches_project_file"],
            "artifact_source_file": "fixture/project/README.md",
            "objective_goal": seeded["objective"]["request"]["goal"],
            "profiles": seeded["configured_profiles"],
            "task_runtimes": [
                {
                    "task_id": task["id"],
                    "role": task["configuration"]["role"],
                    "runtime": task["configuration"]["runtime"],
                    "status": task["state"],
                }
                for task in seeded["snapshot"]["tasks"]
            ],
        },
        "limitations": [
            "Screenshots prove rendered window states only; they do not prove pointer, keyboard, focus, or accessibility behavior.",
            "The seed uses one Scout job and one content-addressed artifact; it does not cover the complete role or workflow matrix.",
            "Requested Bevy client size and screenshot pixel dimensions are recorded separately; window chrome affects the PNG dimensions.",
        ],
    }
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"status": report["status"], "captures": [item["capture"] for item in captures]}, indent=2))
    return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--bin-dir", type=Path, default=ROOT / "target/release")
    arguments = parser.parse_args()
    output = arguments.output.resolve()
    existed = output.exists()
    try:
        return run(arguments)
    except Exception as error:
        if not existed and output.is_dir():
            (output / "run-error.json").write_text(
                json.dumps({"status": "failed", "reason": str(error)}, indent=2) + "\n"
            )
        print(f"check_chief_ui: {error}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
