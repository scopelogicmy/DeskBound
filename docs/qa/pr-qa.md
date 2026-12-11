# Pull request QA

The `deterministic PR QA` check in the `PR QA` workflow runs on pull requests with read-only repository permissions. It checks the report runner, advisory reviewer and native harness unit tests, Rust formatting, clippy warnings, workspace tests, dependency boundaries, and the existing connected simulated acceptance executable. The workflow uploads its JSON/Markdown report, connected acceptance output, and service logs when present.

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

On December 11, 2026, `main` was configured to require `deterministic PR QA` from the GitHub Actions app, ID 15368. The protection requires the branch to be up to date and applies to administrators. No additional human review requirement was added. Read back the configuration with:

```sh
gh api repos/scopelogicmy/DeskBound/branches/main/protection
```

The deterministic workflow has `contents: read`, disables persisted checkout credentials, and receives no model credentials. A missing or failing required check prevents merging; the advisory AI workflow is not a required check.

## Demonstrate a failure and pass

To demonstrate failure, make a temporary change that violates formatting or a Rust test, push a PR, and confirm the workflow reports the failing step, marks the job failed, and uploads `report.json` plus the available logs. Revert the deliberate breakage; the PR check should pass on the corrected revision. Alternatively, run the same commands locally through the runner:

```sh
python3 scripts/check_pr_qa.py --output artifacts/pr-qa-demo
```

The output directory must not already exist. The report records each executed command, captured output, exit code, and duration. Execution stops at the first deterministic failure, and the runner exits nonzero. The CI job still publishes the partial report and artifacts before enforcing failure.

The disposable [PR #5](https://github.com/scopelogicmy/DeskBound/pull/5) exercises this sequence without merging its fixture. Revision `463d1211149e228fc2f32de5d4a97cedec1bbb2d` deliberately violated Rust formatting. [Hosted run 48726332843](https://github.com/scopelogicmy/DeskBound/actions/runs/48726332843) failed at formatting, skipped later checks, and preserved its report. GitHub reported the PR merge state as `BLOCKED`. Revision `0f18d4221859acdd195efd3368b9dd59c2d3da3c` removed the deliberate defect. [Hosted run 48726892180](https://github.com/scopelogicmy/DeskBound/actions/runs/48726892180) passed the required check, and GitHub reported merge state `CLEAN`. The disposable PR was closed without merging. This establishes both halves of the required-check demonstration.

## Automatic advisory review

`.github/workflows/ai-review.yml` runs on PR creation and updates once installed on the default branch. It checks out only the trusted base revision and retrieves PR metadata and patches through GitHub's API. It never checks out or executes the PR's code, grants no model tools, and does not post comments, approve, or merge.

Configure repository secret `OPENAI_API_KEY` and optionally variable `AI_REVIEW_MODEL`, which defaults to `gpt-5.4-mini`. API inference can incur usage charges. A manual workflow dispatch accepts a PR number. Without a key, the JSON report and run summary explicitly say `unavailable`; successful completion of the workflow is not evidence that AI review took place. API failures, empty or incomplete responses are also unavailable results. The report records the reviewed head, notes truncated or missing patches, and checks whether the PR head changed during review.

The API credential request was declined during this POC. The missing-key path and mocked API behavior were tested; no live model review was performed. Activation and a live review remain pending default-branch installation and a credential. The retired GitHub Models service is not used.

## Native interaction harness

Run locally on macOS after enabling Accessibility and Screen Recording permissions for the invoking application:

```sh
python3 scripts/check_native_journey.py --build --output artifacts/native-journey
```

The harness builds current binaries, launches isolated service and desktop processes, configures a simulated Chief, enters an objective through native pointer/keyboard input, verifies the resulting objective and Chief runtime through service state, and toggles a setting then verifies its persisted value. The native helper identifies the owned DeskBound window, activates that process, and refuses input if foreground ownership changes. Reports include screenshots and source/binary provenance. It does not exercise approval, job acceptance, or live-provider paths.

The first real attempt stopped at the macOS Accessibility permission gate. Native execution was then explicitly left pending by the user. No passing native journey or interaction video has been produced. The current harness captures step screenshots, not continuous video; recording and broader Chief interactions remain additional acceptance work.

## Optional advisory Codex review

The runner can invoke an already-installed and authenticated Codex CLI against a local base branch:

```sh
python3 scripts/check_pr_qa.py --output artifacts/pr-qa-review --advisory-review-base origin/main
```

This is an explicit local opt-in. It runs `codex exec review --base ... --ephemeral`, records the review as advisory, and never changes deterministic pass/fail. If Codex is unavailable or review fails, the report says `unavailable`. Review PR content as untrusted input; do not grant write access or pass deployment/provider secrets. GitHub Actions does not run this option, and no credential-based AI reviewer is configured.
