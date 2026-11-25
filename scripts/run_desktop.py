#!/usr/bin/env python3
import argparse
import os
from pathlib import Path
import secrets
import selectors
import subprocess
import sys
import tempfile
import time


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin-dir", type=Path)
    parser.add_argument("--data-dir", type=Path)
    parser.add_argument("--simulate", action="store_true")
    parser.add_argument("--report", type=Path)
    args, desktop_args = parser.parse_known_args()

    root = Path(__file__).resolve().parent.parent
    bin_dir = args.bin_dir or root / "target" / "release"
    if args.data_dir:
        data_dir = args.data_dir
    elif sys.platform == "darwin":
        data_dir = Path.home() / "Library" / "Application Support" / "DeskBound"
    else:
        data_dir = Path(os.environ.get("XDG_DATA_HOME", Path.home() / ".local/share")) / "deskbound"
    data_dir.mkdir(parents=True, exist_ok=True, mode=0o700)
    os.chmod(data_dir, 0o700)
    token_path = data_dir / "admin.token"
    if not token_path.exists():
        fd = os.open(token_path, os.O_WRONLY | os.O_CREAT | os.O_EXCL, 0o600)
        with os.fdopen(fd, "w") as token_file:
            token_file.write(secrets.token_hex(32))
    os.chmod(token_path, 0o600)

    env = os.environ.copy()
    env["DESKBOUND_TOKEN"] = token_path.read_text().strip()
    service_log = open(data_dir / "service.log", "ab")
    service = subprocess.Popen(
        [str(bin_dir / "deskbound-service"), "--data-dir", str(data_dir), "--port", "0"],
        stdout=subprocess.PIPE, stderr=service_log, env=env, bufsize=0,
    )
    desktop = simulator = None
    try:
        selector = selectors.DefaultSelector()
        selector.register(service.stdout, selectors.EVENT_READ)
        deadline = time.monotonic() + 15
        ready_url = None
        while time.monotonic() < deadline and service.poll() is None:
            for key, _ in selector.select(min(0.25, max(0, deadline-time.monotonic()))):
                line = key.fileobj.readline()
                if line:
                    value = line.decode(errors="replace").strip()
                    if " at http://" in value:
                        ready_url = value.split(" at ", 1)[1]
                        break
            if ready_url:
                break
        selector.close()
        if not ready_url:
            raise RuntimeError("service did not report a ready URL within 15 seconds")

        desktop = subprocess.Popen([str(bin_dir / "deskbound-desktop"), "--service-url", ready_url, *desktop_args], env=env)
        if args.simulate:
            report = args.report or Path(tempfile.mkdtemp(prefix="deskbound-report-")) / "workload"
            simulator = subprocess.Popen([str(bin_dir / "deskbound-acceptance"), "--connected", ready_url, "--report", str(report)], env=env)
        desktop_code = desktop.wait()
        simulator_code = simulator.wait() if simulator else 0
        return desktop_code or simulator_code
    finally:
        if simulator and simulator.poll() is None:
            simulator.terminate()
            try: simulator.wait(timeout=5)
            except subprocess.TimeoutExpired: simulator.kill(); simulator.wait()
        if desktop and desktop.poll() is None:
            desktop.terminate()
            try: desktop.wait(timeout=5)
            except subprocess.TimeoutExpired: desktop.kill(); desktop.wait()
        if service.poll() is None:
            service.terminate()
            try: service.wait(timeout=5)
            except subprocess.TimeoutExpired: service.kill(); service.wait()
        service.stdout.close()
        service_log.close()


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as exc:
        print(f"run_desktop: {exc}", file=sys.stderr)
        sys.exit(1)
