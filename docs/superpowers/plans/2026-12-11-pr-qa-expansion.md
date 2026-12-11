# PR QA expansion implementation plan

> **For agentic workers:** Execute the assigned units directly. AGENTS.md requires Luna implementation workers and forbids their further delegation.

**Goal:** Enforce the deterministic merge gate, automate advisory AI review, and capture an actual native interaction journey.

**Architecture:** GitHub branch protection requires the existing deterministic check from the GitHub Actions app. A trusted-base workflow retrieves PR changes as data and calls a model without executing PR code. A local macOS harness owns its service and desktop processes, sends native input, and checks service state independently of screenshots.

**Tech stack:** GitHub Actions and REST API, Python standard library, macOS native input/capture, existing Rust binaries.

## Required merge gate

- [x] Require `deterministic PR QA` from GitHub Actions app ID 15368 on `main`, including administrators, with strict up-to-date checking.
- [x] Read back branch protection and record the exact gate.
- [x] Exercise a deliberate failing revision followed by a passing revision on a disposable draft PR; do not merge the fixture.

## Automatic advisory review

- [x] Implement `.github/workflows/ai-review.yml`, `scripts/review_pr.py`, and `scripts/test_review_pr.py`.
- [x] Check out trusted base code only. Retrieve PR metadata and bounded patches through GitHub's API. Never execute PR content in the credential-bearing job.
- [x] Record reviewed head SHA, omitted context, provider errors, and stale-head status. Missing credentials mean unavailable review, never a successful review.
- [x] Run local HTTP-mocked tests for successful review, missing credentials, API failures, and response validation. Live review requires a separately supplied repository API credential.

## Native interaction journey

- [x] Implement `scripts/check_native_journey.py` and its focused failure-mode tests, plus native helper only if necessary.
- [ ] Launch isolated owned service/desktop processes with fresh binaries and temporary state. Drive the real native interface and verify the resulting service records.
- [ ] Capture evidence and a video where screen recording and native input permissions permit. Permission failure is an explicit failed/unavailable result.
- [x] Keep rendered screenshots, native input assertions, seeded fixtures, scripted providers, and live providers separately identified.

## Integration

- [x] Extend required Python tests in `scripts/check_pr_qa.py` and update `docs/qa/pr-qa.md` and README with actual evidence and remaining prerequisites.
- [ ] Run the deterministic entry point and inspect generated reports. Push changes to PR #4 and observe hosted results before claiming acceptance.
