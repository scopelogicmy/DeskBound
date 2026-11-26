#!/usr/bin/env python3
import argparse
import hashlib
import json
import os
from pathlib import Path
import secrets
import selectors
import subprocess
import tempfile
import time

from check_live_provider import create_fixture, post


def stop(process):
    if process is not None and process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait(timeout=5)


def capture(desktop_binary, url, environment, output, width, height, extra, label=None, before_capture=None):
    mode = label or ("new-task" if "--new-task" in extra else "work" if "--work" in extra else "office")
    destination = output / f"{width}-{height}-{mode}.png"
    with (destination.with_suffix(".log")).open("w") as log:
        desktop = subprocess.Popen([
            str(desktop_binary), "--service-url", url,
            "--window-width", str(width), "--window-height", str(height), *extra,
        ], env=environment, stdout=log, stderr=subprocess.STDOUT)
        try:
            time.sleep(4)
            if before_capture:
                before_capture()
                time.sleep(1)
            subprocess.run([
                "python3", str(Path(__file__).with_name("capture_native.py")),
                "--pid", str(desktop.pid), "--output", str(destination),
            ], check=True, timeout=45)
        finally:
            stop(desktop)
    return str(destination)


def start_service(binary, state, environment, log):
    service = subprocess.Popen([str(binary), "--data-dir", str(state), "--port", "0"], env=environment, stdout=subprocess.PIPE, stderr=log, text=True)
    try:
        with selectors.DefaultSelector() as selector:
            selector.register(service.stdout, selectors.EVENT_READ)
            if not selector.select(15):
                raise RuntimeError("Service did not become ready")
            ready = service.stdout.readline().strip()
        if " at http://" not in ready:
            raise RuntimeError("Service did not report its endpoint")
        return service, ready.split(" at ", 1)[1]
    except Exception:
        stop(service)
        service.stdout.close()
        raise


def main():
    parser = argparse.ArgumentParser(description="Exercise real role capacity and capture the native experience without approving model execution")
    parser.add_argument("--bin-dir", type=Path, default=Path("target/release"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--composer-only", action="store_true")
    parser.add_argument("--scale-only", action="store_true")
    parser.add_argument("--ui-scale", type=float, default=1.25)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)
    binaries = args.bin_dir.resolve()
    environment = os.environ.copy()
    token = secrets.token_hex(32)
    environment["DESKBOUND_TOKEN"] = token
    report = {"source_revision_at_start": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
              "binary_sha256": {name: hashlib.sha256((binaries / name).read_bytes()).hexdigest() for name in ["deskbound-desktop", "deskbound-service"]},
              "scope": "Real service scheduling and native window captures; no provider execution or UI input automation", "captures": []}
    with tempfile.TemporaryDirectory(prefix="deskbound-experience-") as temporary:
        root = Path(temporary)
        project = root / "project"
        create_fixture(project)
        with (args.output / "service.log").open("w") as log:
            service, url = start_service(binaries / "deskbound-service", root / "state", environment, log)
            try:
                snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
                if not args.scale_only:
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--new-task"], label="first-run"))
                    configured = next(agent for agent in snapshot["agents"] if agent["id"] == "builder")
                    configured.update(runtime="codex", model="gpt-6-luna", allow_shell=True)
                    post(url, token, {"type": "configure_agent", "configuration": configured})
                    workspace_file = root / "workspace.json"
                    workspace_file.write_text(json.dumps({"project": str(project), "recent_projects": [str(project)], "selected_agent": "builder", "task_title": "Fix the login regression and report the check results."}))
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--new-task", "--workspace-file", str(workspace_file)], label="returning-task"))
                    invalid = root / "not-a-repository"
                    invalid.mkdir()
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--new-task", "--workspace-file", str(workspace_file), "--project", str(invalid)], label="invalid-project"))
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--new-task", "--project", str(project)]))
                    if args.composer_only:
                        report["passed"] = True
                        (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
                        print(args.output / "report.json")
                        return
                template = next(agent for agent in snapshot["agents"] if agent["id"] == "builder")
                tasks = []
                for role in ["planner", "builder", "reviewer", "tester"]:
                    for index in range(8 if role == "builder" else 3):
                        agent = dict(template, id=f"experience-{role}-{index}", name=f"{role.title()} {index+1}", role=role, runtime="codex", allow_shell=True, require_approval=True)
                        post(url, token, {"type": "configure_agent", "configuration": agent})
                        result = post(url, token, {"type": "delegate_task", "spec": {
                            "agent_id": agent["id"], "title": f"Inspect isolated fixture with {agent['name']}",
                            "project_path": str(project), "base_revision": None, "parent_task_id": None, "dependencies": [],
                        }})
                        tasks.append(result["task"]["id"])
                deadline = time.monotonic() + 30
                while time.monotonic() < deadline:
                    snapshot = post(url, token, {"type": "snapshot"})["snapshot"]
                    if len(snapshot["approvals"]) == 12:
                        break
                    time.sleep(.1)
                counts = {role: sum(task["configuration"]["role"] == role and task["state"]["status"] == "awaiting_approval" for task in snapshot["tasks"]) for role in ["planner", "builder", "reviewer", "tester"]}
                queued = sum(task["state"]["status"] == "queued" for task in snapshot["tasks"])
                if list(counts.values()) != [3, 3, 3, 3] or queued != 5:
                    raise RuntimeError(f"Capacity fixture did not settle: {counts}, queued={queued}")
                report.update(occupied_by_role=counts, queued=queued, approvals=len(snapshot["approvals"]))
                for width, height in ([] if args.scale_only else [(1024, 768), (1280, 800), (1500, 905)]):
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, width, height, []))
                report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--ui-scale", str(args.ui_scale), "--idle"], label="enlarged-reduced-motion"))
                if args.scale_only:
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--ui-scale", str(args.ui_scale), "--work", "--select-task", tasks[0]], label="enlarged-work"))
                    report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--ui-scale", str(args.ui_scale), "--new-task", "--project", str(project)], label="enlarged-composer"))
                    report["passed"] = True
                    (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
                    print(args.output / "report.json")
                    return
                report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--work", "--select-task", tasks[0]]))
                report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--review-approval", snapshot["approvals"][0]["id"]], label="approval"))
                report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--work", "--select-task", tasks[0]], label="disconnected", before_capture=lambda: stop(service)))
                service.stdout.close()
                service, url = start_service(binaries / "deskbound-service", root / "state", environment, log)
                restored = post(url, token, {"type": "snapshot"})["snapshot"]
                report["restored_states"] = {task["id"]: task["state"]["status"] for task in restored["tasks"]}
                if not any(state == "interrupted" for state in report["restored_states"].values()):
                    raise RuntimeError("Restart did not expose interrupted work")
                report["captures"].append(capture(binaries / "deskbound-desktop", url, environment, args.output, 1280, 800, ["--work", "--select-task", tasks[0]], label="restored"))
                for task_id in tasks:
                    post(url, token, {"type": "cancel_task", "task_id": task_id, "cascade": False})
                report["passed"] = True
                (args.output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
            finally:
                stop(service)
                service.stdout.close()
    print(args.output / "report.json")


if __name__ == "__main__":
    main()
