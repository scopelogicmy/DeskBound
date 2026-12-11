# Pull request QA

The `PR QA / deterministic PR QA` check runs on pull requests with read-only repository permissions. It checks Python report-runner behavior, Rust formatting, clippy warnings, workspace tests, dependency boundaries, and the existing connected simulated acceptance executable. The workflow uploads its JSON/Markdown report, connected acceptance output, and service logs when present.

## What the checks establish

| Chief workflow requirement | CI evidence | Limit |
| --- | --- | --- |
| Service and protocol build and tests run | `cargo test --workspace`, including `crates/service/tests/chief_workflow.rs`, `chief_recovery.rs`, `verification.rs`, `workflows.rs`, `persistence_contracts.rs`, and the other workspace tests | Scripted and in-process tests cover their named scenarios. They do not prove every acceptance path, production concurrency, or a live provider. |
| Crate boundaries stay intact | `scripts/check_boundaries.py` | Checks declared dependency edges and Rust `unwrap`/`expect` use only. |
| Service can serve a connected simulated workflow | `scripts/check_connected.py` after building service and acceptance binaries | This existing external-process scripted journey is legacy task/tool acceptance. The unit/integration suite separately exercises Chief workflow, handoff acceptance, verification, and recovery scenarios; the connected journey itself does not prove those or the full role matrix. |
| Native Chief screen renders | Not run in hosted PR CI | `scripts/check_chief_ui.py` captures screenshots on macOS but uses private services and release desktop binaries; it proves rendered frames only, not keyboard, pointer, focus, or accessibility behavior. Run it locally on macOS and attach its report when UI evidence is needed. |
| Live provider, worker role matrix, authorization and recovery gates | Not run in hosted PR CI | See the open acceptance and release gates in the implementation plan. Scripted providers are not live-provider evidence. |

No native UI result is represented as passed by this workflow. The hosted runner target is macOS 15 to match the project's native platform and Rust toolchain, but the workflow deliberately does not claim UI interaction coverage.

## Required branch check

In GitHub repository settings, add `PR QA / deterministic PR QA` as a required status check for the protected target branch. The workflow has `contents: read`, disables persisted checkout credentials, and does not receive provider or AI credentials. Keep any future AI review out of pull request-triggered jobs.

## Demonstrate a failure and pass

To demonstrate failure, make a temporary change that violates formatting or a Rust test, push a PR, and confirm the workflow reports the failing step, marks the job failed, and uploads `report.json` plus the available logs. Revert the deliberate breakage; the PR check should pass on the corrected revision. Alternatively, run the same commands locally through the runner:

```sh
python3 scripts/check_pr_qa.py --output artifacts/pr-qa-demo
```

The output directory must not already exist. The report records each executed command, captured output, exit code, and duration. Execution stops at the first deterministic failure, and the runner exits nonzero. The CI job still publishes the partial report and artifacts before enforcing failure.

## Optional advisory Codex review

The runner can invoke an already-installed and authenticated Codex CLI against a local base branch:

```sh
python3 scripts/check_pr_qa.py --output artifacts/pr-qa-review --advisory-review-base origin/main
```

This is an explicit local opt-in. It runs `codex exec review --base ... --ephemeral`, records the review as advisory, and never changes deterministic pass/fail. If Codex is unavailable or review fails, the report says `unavailable`. Review PR content as untrusted input; do not grant write access or pass deployment/provider secrets. GitHub Actions does not run this option, and no credential-based AI reviewer is configured.
