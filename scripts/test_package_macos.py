import argparse
import json
import os
import plistlib
import secrets
import shutil
import signal
import socket
import subprocess
import sys
import tempfile
import time
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import package_macos

ROOT = package_macos.ROOT
LAUNCH_PORT = 4379
BENCHMARK_SECONDS = 2
DESKTOP_TIMEOUT_SECONDS = 120
SERVICE_TIMEOUT_SECONDS = 25
SHUTDOWN_TIMEOUT_SECONDS = 10
POLL_SECONDS = 0.1
DEFAULT_REPORT = ROOT / "artifacts" / "package-macos-smoke.json"


class SmokeFailure(RuntimeError):
    pass


def process_line(pid):
    completed = subprocess.run(
        ["ps", "-p", str(pid), "-o", "stat=,command="],
        capture_output=True,
        text=True,
    )
    line = completed.stdout.strip()
    if not line or line.startswith("Z") or "<defunct>" in line:
        return None
    return line


def process_running(pid):
    return process_line(pid) is not None


def wait_until_gone(pid, timeout):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if not process_running(pid):
            return True
        time.sleep(POLL_SECONDS)
    return not process_running(pid)


def tail(path, limit=4000):
    try:
        text = Path(path).read_text(errors="replace")
    except OSError:
        return ""
    return text[-limit:]


def read_launch_record(path):
    try:
        return json.loads(Path(path).read_text())
    except (OSError, json.JSONDecodeError):
        return None


def wait_for_launch_record(path, deadline, expected_service_pid=None, process=None):
    while time.monotonic() < deadline:
        if process is not None and process.poll() is not None:
            return None
        record = read_launch_record(path)
        if record and (
            expected_service_pid is None
            or record.get("service_pid") == expected_service_pid
        ):
            return record
        time.sleep(POLL_SECONDS)
    return None


def wait_for_exit(process, deadline):
    remaining = max(0.0, deadline - time.monotonic())
    try:
        return process.wait(timeout=remaining)
    except subprocess.TimeoutExpired:
        return None


def port_available(port):
    with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as probe:
        probe.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        try:
            probe.bind(("127.0.0.1", port))
        except OSError:
            return False
    return True


def gui_session_available():
    if sys.platform != "darwin":
        return False
    try:
        completed = subprocess.run(
            ["launchctl", "managername"], capture_output=True, text=True, timeout=10
        )
    except (OSError, subprocess.TimeoutExpired):
        return False
    return completed.returncode == 0 and completed.stdout.strip() == "Aqua"


def inspect_bundle(bundle, version):
    contents = Path(bundle) / "Contents"
    problems = []
    executables = {}
    for executable in package_macos.BUNDLED_EXECUTABLES:
        path = contents / "MacOS" / executable
        if not path.is_file():
            problems.append(f"{path} is missing")
            continue
        mode = path.stat().st_mode & 0o777
        if mode & 0o111 == 0:
            problems.append(f"{path} is not executable (mode {mode:o})")
        kind = subprocess.run(
            ["file", "-b", str(path)], capture_output=True, text=True
        ).stdout.strip()
        if "Mach-O" not in kind:
            problems.append(f"{path} is not a Mach-O executable: {kind}")
        executables[executable] = {
            "path": str(path),
            "mode": f"{mode:o}",
            "file": kind,
            "size_bytes": path.stat().st_size,
        }
    plist_path = contents / "Info.plist"
    try:
        info = plistlib.loads(plist_path.read_bytes())
    except (OSError, plistlib.InvalidFileException) as error:
        problems.append(f"{plist_path} cannot be read: {error}")
        info = {}
    for key, expected in (
        ("CFBundleIdentifier", package_macos.BUNDLE_IDENTIFIER),
        ("CFBundleExecutable", package_macos.DESKTOP_EXECUTABLE),
        ("CFBundleName", package_macos.APP_NAME),
        ("CFBundleShortVersionString", version),
        ("CFBundlePackageType", "APPL"),
    ):
        if info.get(key) != expected:
            problems.append(f"Info.plist {key} is {info.get(key)!r}, expected {expected!r}")
    notice = contents / "Resources" / "NOTICE.txt"
    if not notice.is_file():
        problems.append(f"{notice} is missing")
    return {"problems": problems, "executables": executables, "info_plist": info}


def bundle_token_hits(bundle, token):
    needle = token.encode()
    hits = []
    for path in Path(bundle).rglob("*"):
        if path.is_file() and needle in path.read_bytes():
            hits.append(str(path))
    return hits


def suspicious_bundle_files(bundle):
    names = {"token", ".env", "launch.json", "service.log"}
    return [
        str(path)
        for path in Path(bundle).rglob("*")
        if path.is_file() and (path.name in names or path.name.startswith(".env."))
    ]


def bundle_snapshot(bundle):
    return {
        str(path.relative_to(bundle)): [path.stat().st_size, path.stat().st_mtime_ns]
        for path in Path(bundle).rglob("*")
        if path.is_file()
    }


def start_desktop(bundle, cwd, env, log_path):
    log = Path(log_path).open("wb")
    process = subprocess.Popen(
        [
            str(bundle / "Contents" / "MacOS" / package_macos.DESKTOP_EXECUTABLE),
            "--benchmark-seconds",
            str(BENCHMARK_SECONDS),
            "--list-only",
        ],
        cwd=str(cwd),
        env=env,
        stdout=log,
        stderr=subprocess.STDOUT,
    )
    return process, log


def stop_process(process, log):
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    log.close()
    return process.returncode


def stop_owned_pid(pid, data_directory):
    line = process_line(pid)
    if line is None:
        return {"pid": pid, "stopped": True, "already_exited": True}
    if str(data_directory) not in line:
        return {
            "pid": pid,
            "stopped": False,
            "reason": "process does not name the smoke data directory",
        }
    os.kill(pid, signal.SIGTERM)
    if wait_until_gone(pid, SHUTDOWN_TIMEOUT_SECONDS):
        return {"pid": pid, "stopped": True, "forced": False}
    os.kill(pid, signal.SIGKILL)
    return {"pid": pid, "stopped": wait_until_gone(pid, 5), "forced": True}


def start_bundled_service(bundle, data_dir, cwd, env, log_path):
    log = Path(log_path).open("wb")
    service = subprocess.Popen(
        [
            str(bundle / "Contents" / "MacOS" / package_macos.SERVICE_EXECUTABLE),
            "--data-dir",
            str(data_dir),
            "--port",
            str(LAUNCH_PORT),
        ],
        cwd=str(cwd),
        env=env,
        stdout=log,
        stderr=subprocess.STDOUT,
    )
    return service, log


def standalone_service_check(bundle, data_dir, cwd, temp_root, base_env):
    data_dir.mkdir(parents=True, exist_ok=True)
    os.chmod(data_dir, 0o700)
    token = secrets.token_hex(32)
    env = dict(base_env)
    env["DESKBOUND_TOKEN"] = token
    service, log = start_bundled_service(
        bundle, data_dir, cwd, env, temp_root / "service standalone.log"
    )
    try:
        record = wait_for_launch_record(
            data_dir / "launch.json",
            time.monotonic() + SERVICE_TIMEOUT_SECONDS,
            expected_service_pid=service.pid,
            process=service,
        )
        if record is None:
            raise SmokeFailure(
                f"bundled service did not publish a launch record: {tail(temp_root / 'service standalone.log')}"
            )
        service.terminate()
        exit_code = service.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
    finally:
        if service.poll() is None:
            service.kill()
            service.wait()
        log.close()
    return {
        "performed": True,
        "service_pid": service.pid,
        "exit_code": exit_code,
        "instance_id": record["instance_id"],
        "endpoint": record["endpoint"],
        "launch_record_removed": not (data_dir / "launch.json").exists(),
    }


def finish(report, report_path, code):
    report["finished_at"] = time.strftime("%Y-%m-%dT%H:%M:%S%z")
    package_macos.write_report(report_path, report)
    print(f"report: {Path(report_path).resolve()}")
    print(f"status: {report['status']}")
    if report.get("failures"):
        for failure in report["failures"]:
            print(f"failure: {failure}", file=sys.stderr)
    if report.get("bundle_path"):
        print(f"bundle: {report['bundle_path']}")
    signing = report.get("signing")
    if signing:
        print(f"signing: {signing['packaged_signing']}; notarization: {signing['notarization']}")
    return code


def conclude(report, arguments, code, temp_root):
    report["workspace_retained"] = not arguments.cleanup
    result = finish(report, arguments.report, code)
    if arguments.cleanup:
        shutil.rmtree(temp_root, ignore_errors=True)
    return result


def smoke(arguments):
    report = {
        "scope": "Launch and bundle smoke check; not an installed-package Gate A/B pass.",
        "started_at": time.strftime("%Y-%m-%dT%H:%M:%S%z"),
        "limitations": [
            "Signing and notarization were not performed.",
            "The desktop runs briefly with --benchmark-seconds 2 --list-only; this is not a full user journey.",
            "Only processes started by this check are terminated.",
        ],
        "status": "failed",
        "failures": [],
    }
    temp_root = Path(tempfile.mkdtemp(prefix="deskbound package smoke "))
    package_dir = temp_root / "DeskBound package"
    package_dir.mkdir()
    launch_dir = temp_root / "launch directory"
    launch_dir.mkdir()
    data_home = temp_root / "application data home"
    data_home.mkdir()
    bundle = package_dir / "DeskBound.app"
    data_dir = data_home / "Library" / "Application Support" / "DeskBound"
    report["workspace"] = str(temp_root)
    report["launch"] = {"performed": False}
    report["data_dir"] = str(data_dir)
    if Path(data_dir).resolve().is_relative_to(bundle.resolve()):
        report["failures"].append("application data directory resolves inside the bundle")
        return conclude(report, arguments, 1, temp_root)
    report["data_dir_outside_bundle"] = True

    try:
        document = package_macos.package(
            target_dir=arguments.target_dir,
            output=bundle,
            force=False,
            build=not arguments.no_build,
            offline=arguments.offline,
        )
    except package_macos.PackagingError as error:
        report["failures"].append(f"packaging failed: {error}")
        return conclude(report, arguments, 1, temp_root)

    report.update(
        {
            "bundle_path": document["bundle_path"],
            "bundle_identifier": document["bundle_identifier"],
            "version": document["version"],
            "binaries": {
                name: details["path"] for name, details in document["binaries"].items()
            },
            "build": document["build"],
            "signing": document["signing"],
            "runtime_requirements": document["runtime_requirements"],
        }
    )
    inspection = inspect_bundle(bundle, document["version"])
    report["layout"] = {
        "executables": inspection["executables"],
        "info_plist": inspection["info_plist"],
    }
    if inspection["problems"]:
        report["failures"].extend(inspection["problems"])
        return conclude(report, arguments, 1, temp_root)

    binaries = package_macos.require_binaries(arguments.target_dir)
    overwrite_refused = False
    try:
        package_macos.assemble(bundle, binaries, document["version"], force=False)
    except package_macos.PackagingError:
        overwrite_refused = True
    package_macos.assemble(bundle, binaries, document["version"], force=True)
    report["signing"] = package_macos.signing_state(bundle)
    report["packaging"] = {
        "overwrite_refused_without_force": overwrite_refused,
        "force_replaced": True,
    }
    if not overwrite_refused:
        report["failures"].append("packaging overwrote an existing bundle without --force")
        return conclude(report, arguments, 1, temp_root)
    bundle_before = bundle_snapshot(bundle)

    env = {
        key: value
        for key, value in os.environ.items()
        if key not in {"DESKBOUND_TOKEN", "XDG_DATA_HOME", "DESKBOUND_SERVICE_URL"}
    }
    env["HOME"] = str(data_home)
    report["environment"] = {
        "home": str(data_home),
        "deskbound_token_set": False,
        "cwd": str(launch_dir),
    }

    display_available = gui_session_available()
    gui_available = display_available and not arguments.skip_gui
    report["gui_session_available"] = display_available
    report["port_4379_available"] = port_available(LAUNCH_PORT)
    if not gui_available:
        report["status"] = "skipped_by_request" if arguments.skip_gui else "skipped_no_display"
        report["launch"]["reason"] = (
            "GUI launch skipped by --skip-gui"
            if arguments.skip_gui
            else "no Aqua GUI session; the desktop opens a window"
        )
        if report["port_4379_available"]:
            try:
                report["service_only"] = standalone_service_check(
                    bundle, data_dir, launch_dir, temp_root, env
                )
            except (SmokeFailure, subprocess.TimeoutExpired) as error:
                report["failures"].append(str(error))
                return conclude(report, arguments, 1, temp_root)
        return conclude(report, arguments, 0, temp_root)
    if not report["port_4379_available"]:
        report["status"] = "skipped_endpoint_occupied"
        report["launch"]["reason"] = (
            f"127.0.0.1:{LAUNCH_PORT} is already bound; the desktop has no port override"
        )
        return conclude(report, arguments, 0, temp_root)

    desktop_log = temp_root / "desktop first.log"
    first = None
    first_log = None
    second = None
    second_log = None
    service = None
    service_log = None
    orphan_service_pid = None
    try:
        first, first_log = start_desktop(bundle, launch_dir, env, desktop_log)
        deadline = time.monotonic() + DESKTOP_TIMEOUT_SECONDS
        first_record = wait_for_launch_record(
            data_dir / "launch.json", deadline, process=first
        )
        service_command = (
            process_line(first_record["service_pid"]) if first_record else None
        )
        first_exit = wait_for_exit(first, deadline)
        first_log.close()
        first_log = None
        if first_exit is None:
            raise SmokeFailure(
                f"first desktop launch did not exit within {DESKTOP_TIMEOUT_SECONDS}s: {tail(desktop_log)}"
            )
        if first_exit != 0:
            raise SmokeFailure(
                f"first desktop launch exited with {first_exit}: {tail(desktop_log)}"
            )
        if first_record is None:
            raise SmokeFailure(
                f"first desktop launch published no launch record: {tail(desktop_log)}"
            )
        orphan_service_pid = first_record["service_pid"]
        bundled_service = str(
            bundle / "Contents" / "MacOS" / package_macos.SERVICE_EXECUTABLE
        )
        service_is_bundled = bool(service_command and bundled_service in service_command)
        service_gone = wait_until_gone(orphan_service_pid, SHUTDOWN_TIMEOUT_SECONDS)
        token_path = data_dir / "token"
        token = token_path.read_text().strip()
        token_mode = token_path.stat().st_mode & 0o777
        record_removed = not (data_dir / "launch.json").exists()
        token_hits = bundle_token_hits(bundle, token)
        suspicious = suspicious_bundle_files(bundle)
        report["token"] = {
            "path": str(token_path),
            "mode": f"{token_mode:o}",
            "length": len(token),
            "bundle_contains_token": bool(token_hits),
            "bundle_token_hits": token_hits,
            "bundle_suspicious_files": suspicious,
            "deskbound_token_required": False,
        }
        report["launch"].update(
            {
                "performed": True,
                "command": [
                    str(bundle / "Contents" / "MacOS" / package_macos.DESKTOP_EXECUTABLE),
                    "--benchmark-seconds",
                    str(BENCHMARK_SECONDS),
                    "--list-only",
                ],
                "first": {
                    "desktop_pid": first.pid,
                    "exit_code": first_exit,
                    "service_pid": orphan_service_pid,
                    "instance_id": first_record["instance_id"],
                    "endpoint": first_record["endpoint"],
                    "service_is_bundled": service_is_bundled,
                    "service_command": service_command,
                    "owned_service_terminated": service_gone,
                    "launch_record_removed": record_removed,
                },
            }
        )
        if not service_is_bundled:
            raise SmokeFailure(
                f"desktop launched an unexpected service process: {service_command}"
            )
        if not service_gone:
            raise SmokeFailure(
                f"owned service {orphan_service_pid} survived the first desktop exit"
            )
        if token_mode != 0o600:
            raise SmokeFailure(f"{token_path} mode is {token_mode:o}, expected 600")
        if len(token) < 24:
            raise SmokeFailure("generated token is unexpectedly short")
        if token_hits:
            raise SmokeFailure(f"bundle contains the runtime token: {token_hits}")
        if suspicious:
            raise SmokeFailure(f"bundle contains private runtime files: {suspicious}")
        if not record_removed:
            raise SmokeFailure("launch record survived the owned service shutdown")

        service_env = dict(env)
        service_env["DESKBOUND_TOKEN"] = token
        service_log_path = temp_root / "service second.log"
        service, service_log = start_bundled_service(
            bundle, data_dir, launch_dir, service_env, service_log_path
        )
        service_record = wait_for_launch_record(
            data_dir / "launch.json",
            time.monotonic() + SERVICE_TIMEOUT_SECONDS,
            expected_service_pid=service.pid,
            process=service,
        )
        if service_record is None:
            raise SmokeFailure(
                f"pre-started bundled service did not become ready: {tail(service_log_path)}"
            )
        second, second_log = start_desktop(
            bundle, launch_dir, env, temp_root / "desktop second.log"
        )
        second_exit = wait_for_exit(
            second, time.monotonic() + DESKTOP_TIMEOUT_SECONDS
        )
        second_log.close()
        second_log = None
        survived = process_running(service.pid)
        current_record = read_launch_record(data_dir / "launch.json")
        reused = bool(
            current_record
            and current_record.get("service_pid") == service.pid
            and current_record.get("instance_id") == service_record["instance_id"]
        )
        report["launch"]["second"] = {
            "desktop_pid": second.pid,
            "exit_code": second_exit,
            "service_pid": service.pid,
            "instance_id": service_record["instance_id"],
            "attached_to_existing_service": reused,
            "service_survived_desktop_exit": survived,
        }
        if second_exit is None:
            raise SmokeFailure(
                f"second desktop launch did not exit within {DESKTOP_TIMEOUT_SECONDS}s: "
                f"{tail(temp_root / 'desktop second.log')}"
            )
        if second_exit != 0:
            raise SmokeFailure(
                f"second desktop launch exited with {second_exit}: "
                f"{tail(temp_root / 'desktop second.log')}"
            )
        if not survived:
            raise SmokeFailure("desktop terminated the attached service")
        if not reused:
            raise SmokeFailure("second desktop launch replaced the existing launch record")
        service.terminate()
        service_exit = service.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
        service_log.close()
        service_log = None
        report["launch"]["second"]["service_exit_code"] = service_exit
        report["launch"]["second"]["launch_record_removed"] = not (
            data_dir / "launch.json"
        ).exists()
        if service_exit != 0:
            raise SmokeFailure(f"pre-started service exited with {service_exit}")
        if not report["launch"]["second"]["launch_record_removed"]:
            raise SmokeFailure("service shutdown left a launch record behind")
        bundle_after = bundle_snapshot(bundle)
        changed = sorted(
            path
            for path in set(bundle_before) | set(bundle_after)
            if bundle_before.get(path) != bundle_after.get(path)
        )
        report["bundle_unchanged"] = not changed
        if changed:
            raise SmokeFailure(f"launch wrote into the bundle: {changed}")
        report["status"] = "passed"
        code = 0
    except (SmokeFailure, subprocess.TimeoutExpired) as error:
        report["failures"].append(str(error))
        code = 1
    finally:
        if first_log is not None:
            first_log.close()
        if first is not None and first.poll() is None:
            first.kill()
            first.wait()
        if second_log is not None:
            second_log.close()
        if second is not None and second.poll() is None:
            second.kill()
            second.wait()
        if service is not None and service.poll() is None:
            service.terminate()
            try:
                service.wait(timeout=SHUTDOWN_TIMEOUT_SECONDS)
            except subprocess.TimeoutExpired:
                service.kill()
                service.wait()
        if service_log is not None:
            service_log.close()
        if orphan_service_pid is not None and process_running(orphan_service_pid):
            report.setdefault("cleanup", []).append(
                stop_owned_pid(orphan_service_pid, data_dir)
            )
    return conclude(report, arguments, code, temp_root)


def main():
    parser = argparse.ArgumentParser(description="Smoke test a packaged DeskBound.app")
    parser.add_argument("--target-dir", type=Path, default=package_macos.DEFAULT_TARGET_DIR)
    parser.add_argument("--report", type=Path, default=DEFAULT_REPORT)
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--skip-gui", action="store_true")
    parser.add_argument("--cleanup", action="store_true")
    arguments = parser.parse_args()
    if sys.platform != "darwin":
        parser.error("the macOS bundle smoke test requires a macOS host")
    return smoke(arguments)


if __name__ == "__main__":
    sys.exit(main())
