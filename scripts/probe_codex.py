import argparse
import json
from pathlib import Path
import selectors
import shutil
import subprocess
import time


def probe(output):
    executable = shutil.which("codex")
    if executable is None:
        raise SystemExit("Codex is not installed")
    version = subprocess.check_output([executable, "--version"], text=True).strip()
    request = {"id": 1, "method": "initialize", "params": {"clientInfo": {"name": "deskbound_feasibility", "title": "DeskBound feasibility probe", "version": "0.1.0"}}}
    process = subprocess.Popen([executable, "app-server"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    response = None
    notifications = 0
    try:
        process.stdin.write(json.dumps(request) + "\n")
        process.stdin.flush()
        with selectors.DefaultSelector() as selector:
            selector.register(process.stdout, selectors.EVENT_READ)
            deadline = time.monotonic() + 15
            while time.monotonic() < deadline:
                if not selector.select(timeout=max(0, deadline - time.monotonic())):
                    break
                line = process.stdout.readline(65536)
                if not line:
                    break
                message = json.loads(line)
                if message.get("id") == 1:
                    response = message
                    break
                notifications += 1
        if response is None or "result" not in response:
            raise RuntimeError(f"Initialize did not succeed: {response}")
        process.stdin.write(json.dumps({"method": "initialized", "params": {}}) + "\n")
        process.stdin.flush()
    finally:
        process.terminate()
        try:
            process.wait(timeout=5)
        except subprocess.TimeoutExpired:
            process.kill()
            process.wait()
    response["result"].pop("codexHome", None)
    report = {"version": version, "transport": "stdio JSONL", "initialize_response": response, "notifications_before_response": notifications, "model_turns_requested": 0, "scope": "Initialize handshake only. No session, model, MCP registration, cancellation, or recovery verified."}
    output.parent.mkdir(parents=True, exist_ok=True)
    output.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("--output", type=Path, required=True)
    arguments = parser.parse_args()
    probe(arguments.output)
