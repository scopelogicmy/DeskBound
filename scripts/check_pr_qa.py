"""Run deterministic PR checks and write machine and human readable reports."""

import argparse
from datetime import datetime, timezone
import json
import os
from pathlib import Path
import subprocess
import sys
import time

ROOT = Path(__file__).resolve().parents[1]


def run_steps(steps, output, runner=subprocess.run, advisory_review_base=None):
    output.mkdir(parents=True, exist_ok=False)
    results = []
    started = time.monotonic()
    for index, (name, command) in enumerate(steps):
        step_started = time.monotonic()
        log_path = output / f"step-{index + 1}.log"
        try:
            with log_path.open("w") as log:
                completed = runner(command, cwd=ROOT, text=True, stdout=log, stderr=subprocess.STDOUT, check=False, timeout=1800)
            returncode, error = completed.returncode, None
        except subprocess.TimeoutExpired as exception:
            returncode, error = 124, f"Timed out after {exception.timeout} seconds"
        except OSError as exception:
            returncode, error = 127, str(exception)
        results.append({"name": name, "command": command, "returncode": returncode,
                        "log": str(log_path), "error": error,
                        "duration_seconds": round(time.monotonic() - step_started, 3)})
        if returncode:
            results.extend({"name": later_name, "command": later_command, "status": "skipped"}
                           for later_name, later_command in steps[index + 1:])
            break

    advisory_review = None
    if advisory_review_base:
        review_file = output / "advisory-review.md"
        command = ["codex", "exec", "review", "--base", advisory_review_base, "--ephemeral", "--ignore-user-config",
                   "-c", 'sandbox_mode="read-only"', "-o", str(review_file)]
        try:
            with (output / "advisory-review.log").open("w") as log:
                completed = runner(command, cwd=ROOT, text=True, stdout=log, stderr=subprocess.STDOUT,
                                   check=False, timeout=900)
            review_code, review_error = completed.returncode, None
        except (OSError, subprocess.TimeoutExpired) as exception:
            review_code = 127 if isinstance(exception, OSError) else 124
            review_error = str(exception)
        advisory_review = {
            "status": "completed" if review_code == 0 and review_file.is_file() else "unavailable",
            "command": command,
            "returncode": review_code,
            "error": review_error,
            "log": str(output / "advisory-review.log"),
            "report": str(review_file) if review_file.is_file() else None,
            "blocking": False,
        }
    report = {
        "status": "passed" if len(results) == len(steps) and all(r["returncode"] == 0 for r in results) else "failed",
        "created_at": datetime.now(timezone.utc).isoformat(),
        "duration_seconds": round(time.monotonic() - started, 3),
        "provenance": {
            "head_sha": git_value("rev-parse", "HEAD"),
            "dirty": bool(git_value("status", "--porcelain")),
            "github_event_sha": os.environ.get("GITHUB_SHA"),
            "github_pr_head_sha": os.environ.get("GITHUB_PR_HEAD_SHA"),
        },
        "steps": results,
        "advisory_review": advisory_review,
    }
    (output / "report.json").write_text(json.dumps(report, indent=2) + "\n")
    lines = ["# PR QA report", "", f"**Status:** {report['status']}", "", "| Check | Result |", "| --- | --- |"]
    for step in results:
        status = step.get("status") or ("PASS" if step.get("returncode") == 0 else "FAIL")
        lines.append(f"| {step['name']} | {status.upper()} |")
    if advisory_review:
        lines.extend(["", f"**AI review (advisory):** {advisory_review['status']} (never changes the deterministic result)."])
    lines.extend(["", f"Duration: {report['duration_seconds']:.1f}s", ""])
    (output / "summary.md").write_text("\n".join(lines))
    return report


def git_value(*arguments):
    try:
        return subprocess.run(["git", *arguments], cwd=ROOT, text=True, capture_output=True,
                              check=True, timeout=10).stdout.strip()
    except (OSError, subprocess.SubprocessError):
        return None


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--connected-output", type=Path)
    parser.add_argument("--advisory-review-base", help="Opt in to local Codex CLI review against a trusted base branch")
    args = parser.parse_args()
    output = args.output.resolve()
    connected = str((args.connected_output or output / "connected").resolve())
    steps = [
        ("QA automation unit tests", [sys.executable, "-m", "unittest", "scripts.test_check_pr_qa", "scripts.test_review_pr", "scripts.test_native_journey"]),
        ("Rust formatting", ["cargo", "fmt", "--all", "--check"]),
        ("Rust clippy", ["cargo", "clippy", "--workspace", "--all-targets", "--", "-D", "warnings"]),
        ("Rust tests", ["cargo", "test", "--workspace"]),
        ("Architecture boundaries", [sys.executable, "scripts/check_boundaries.py"]),
        ("Connected simulated acceptance build", ["cargo", "build", "-p", "deskbound-service", "-p", "deskbound-acceptance"]),
        ("Connected simulated acceptance", [sys.executable, "scripts/check_connected.py", "--output", connected]),
    ]
    report = run_steps(steps, output, advisory_review_base=args.advisory_review_base)
    print((output / "summary.md").read_text(), end="")
    return 0 if report["status"] == "passed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
