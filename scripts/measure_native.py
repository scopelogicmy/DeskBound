import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import subprocess
import sys
import time

MEMORY_LIMIT_BYTES = 100_000_000


def measure(executable, output, seconds, idle):
    output.parent.mkdir(parents=True, exist_ok=True)
    arguments = [str(executable.resolve()), "--benchmark-seconds", str(seconds)]
    if idle:
        arguments.append("--idle")
    started = time.monotonic()
    samples = []
    with output.with_suffix(".log").open("w") as log:
        process = subprocess.Popen(arguments, stdout=log, stderr=log)
        usage = None
        while True:
            completed, status, current_usage = os.wait4(process.pid, os.WNOHANG)
            if completed:
                usage = current_usage
                process.returncode = os.waitstatus_to_exitcode(status)
                break
            try:
                value = subprocess.check_output(["ps", "-o", "rss=,pcpu=", "-p", str(process.pid)], text=True).split()
                if len(value) == 2:
                    samples.append({"elapsed_seconds": round(time.monotonic() - started, 3), "resident_bytes": int(value[0]) * 1024, "cpu_percent": float(value[1])})
            except subprocess.CalledProcessError:
                pass
            if time.monotonic() - started > seconds + 45:
                process.kill()
                _, status, usage = os.wait4(process.pid, 0)
                process.returncode = os.waitstatus_to_exitcode(status)
                break
            time.sleep(0.2)
    peak_resident_bytes = usage.ru_maxrss if sys.platform == "darwin" else usage.ru_maxrss * 1024
    report = {
        "platform": platform.platform(), "architecture": platform.machine(),
        "binary_sha256": hashlib.sha256(executable.read_bytes()).hexdigest(),
        "command": arguments, "mode": "reduced-motion idle" if idle else "animated preview",
        "exit_code": process.returncode, "wall_seconds": round(time.monotonic() - started, 3),
        "peak_resident_bytes": peak_resident_bytes,
        "memory_limit_bytes": MEMORY_LIMIT_BYTES,
        "desktop_alone_within_limit": peak_resident_bytes <= MEMORY_LIMIT_BYTES,
        "user_cpu_seconds": usage.ru_utime, "system_cpu_seconds": usage.ru_stime,
        "scope": "Actual native desktop process only; no service exists yet. GPU/driver allocations are not separately attributed; unified-memory graphics may contribute to process RSS. This is a feasibility lower bound, not full app acceptance.",
        "measurement": "OS wait4 process high-water RSS plus 200ms ps samples. macOS ru_maxrss is bytes; Linux is KiB.",
        "samples": samples,
    }
    output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({key: value for key, value in report.items() if key != "samples"}, indent=2))
    return 0 if process.returncode == 0 and peak_resident_bytes <= MEMORY_LIMIT_BYTES else 1


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--executable", type=Path, default=Path("target/release/deskbound-desktop"))
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--seconds", type=int, default=15)
    parser.add_argument("--idle", action="store_true")
    arguments = parser.parse_args()
    if arguments.seconds < 3:
        parser.error("at least 3 seconds are required")
    sys.exit(measure(arguments.executable, arguments.output, arguments.seconds, arguments.idle))
