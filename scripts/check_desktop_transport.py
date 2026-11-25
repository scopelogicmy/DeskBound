#!/usr/bin/env python3
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
STARTUP_TIMEOUT = 20
RUN_TIMEOUT = 120


def wait_for_service(process: subprocess.Popen[bytes], address: tuple[str, int]) -> None:
    deadline = time.monotonic() + STARTUP_TIMEOUT
    while time.monotonic() < deadline:
        if process.poll() is not None:
            raise RuntimeError("deskbound-service exited before becoming ready")
        try:
            with socket.create_connection(address, timeout=0.2):
                return
        except OSError:
            time.sleep(0.05)
    raise TimeoutError("deskbound-service did not become ready")


def stop_service(process: subprocess.Popen[bytes]) -> None:
    if process.poll() is not None:
        process.wait()
        return
    process.terminate()
    try:
        process.wait(timeout=5)
    except subprocess.TimeoutExpired:
        process.kill()
        process.wait(timeout=5)


def verify_rpc_fixture(address: tuple[str, int], token: str) -> None:
    import json

    request = urllib.request.Request(
        f"http://{address[0]}:{address[1]}/rpc",
        data=json.dumps(
            {"command_id": "fixture-preflight", "command": {"type": "snapshot"}}
        ).encode(),
        headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json"},
        method="POST",
    )
    with urllib.request.urlopen(request, timeout=5) as response:
        reply = json.loads(response.read())
    if reply.get("result", {}).get("Ok", {}).get("type") != "snapshot":
        raise RuntimeError("deskbound-service RPC fixture did not return a snapshot")


def main() -> int:
    build = subprocess.run(
        ["cargo", "build", "-p", "deskbound-service"], cwd=ROOT, check=False
    )
    if build.returncode != 0:
        return build.returncode

    metadata = subprocess.run(
        ["cargo", "metadata", "--no-deps", "--format-version", "1"],
        cwd=ROOT,
        check=True,
        capture_output=True,
        text=True,
    )
    import json

    target_directory = Path(json.loads(metadata.stdout)["target_directory"])
    service_binary = target_directory / "debug" / "deskbound-service"
    if not service_binary.is_file():
        raise FileNotFoundError("built deskbound-service binary was not found")

    with tempfile.TemporaryDirectory(prefix="deskbound-transport-") as temporary:
        control_directory = Path(temporary)
        data_directory = control_directory / "service-state"
        token = secrets.token_urlsafe(48)
        with socket.socket() as reservation:
            reservation.bind(("127.0.0.1", 0))
            port = reservation.getsockname()[1]
        address = ("127.0.0.1", port)
        environment = os.environ.copy()
        environment["DESKBOUND_TOKEN"] = token
        environment["DESKBOUND_TEST_TOKEN"] = token
        environment["DESKBOUND_TEST_URL"] = f"http://127.0.0.1:{port}"
        environment["DESKBOUND_TEST_CONTROL"] = str(control_directory)
        command = [
            str(service_binary),
            "--data-dir",
            str(data_directory),
            "--port",
            str(port),
        ]
        service = subprocess.Popen(
            command,
            cwd=ROOT,
            env=environment,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.DEVNULL,
        )
        test: subprocess.Popen[bytes] | None = None
        try:
            wait_for_service(service, address)
            verify_rpc_fixture(address, token)
            test = subprocess.Popen(
                [
                    "cargo",
                    "test",
                    "-p",
                    "deskbound-desktop",
                    "--test",
                    "service_transport",
                    "--",
                    "--ignored",
                    "--nocapture",
                ],
                cwd=ROOT,
                env=environment,
            )
            deadline = time.monotonic() + RUN_TIMEOUT
            restart_handled = False
            while test.poll() is None and time.monotonic() < deadline:
                if (control_directory / "restart.request").exists() and not restart_handled:
                    stop_service(service)
                    service = subprocess.Popen(
                        command,
                        cwd=ROOT,
                        env=environment,
                        stdout=subprocess.DEVNULL,
                        stderr=subprocess.DEVNULL,
                    )
                    wait_for_service(service, address)
                    (control_directory / "restart.ready").write_text("ready")
                    restart_handled = True
                time.sleep(0.05)
            if test.poll() is None:
                test.kill()
                test.wait()
                raise TimeoutError("desktop transport integration test exceeded its timeout")
            if test.returncode != 0:
                return test.returncode
            if not restart_handled:
                raise RuntimeError("transport test completed without requesting service restart")
            print("Desktop transport verified against the real service process.")
            return 0
        finally:
            if test is not None and test.poll() is None:
                test.terminate()
                try:
                    test.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    test.kill()
                    test.wait(timeout=5)
            stop_service(service)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, RuntimeError, subprocess.SubprocessError, TimeoutError) as error:
        print(f"desktop transport check failed: {error}", file=sys.stderr)
        sys.exit(1)
