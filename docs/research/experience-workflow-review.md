# Experience workflow review

## Scope and build

Independent verification of `afa1efc8e1d90df0acf0f3fe8d1985e2fab49160` on 2026-11-26. All executable checks used the primary release directory `/Users/moose/Desktop/Productivity/DeskBound/target/release`, not this worker's build.

| Binary | SHA-256 |
| --- | --- |
| `deskbound-desktop` | `15a097e5872d61904697b67f0cd4002d720c0dc066cb236ad4d9b4f2abf1f893` |
| `deskbound-service` | `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458` |
| `deskbound-acceptance` | `d44101e3f577f7c763214b5d8a16cffd9bd45c6b8315944f08834445b7d24241` |

## Actual checks

### Connected workflow with real files and processes

Ran:

```sh
python3 scripts/check_connected.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --output /Users/moose/Desktop/Productivity/DeskBound/artifacts/wave3b-connected-20261126-01
```

Result: passed. The isolated scenario made real Git changes, built and ran Cargo tools, recorded successful process exit codes, exercised service-managed worktrees and MCP delegation, and detected its deliberate failure. Evidence is in `scenario/report.json`, `scenario/final.diff`, `scenario/verification.txt`, and `scenario/tools/` under that output directory. This uses scripted model streams; it does not establish compatibility with a live model/provider.

### Installed Codex provider lifecycle

Codex CLI login and app-server prerequisites were available. Credential values were not read or recorded.

The requested combined invocation

```sh
python3 scripts/check_live_provider.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --output /Users/moose/Desktop/Productivity/DeskBound/artifacts/wave3b-provider-20261126-lifecycle --lifecycle --verify-provenance
```

is rejected by the script's argument validation: `--verify-provenance` is available only with smoke and acceptance-only modes. No provider run started for this rejected invocation. I then ran the supported checks separately:

```sh
python3 scripts/check_live_provider.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --output /Users/moose/Desktop/Productivity/DeskBound/artifacts/wave3b-provider-20261126-lifecycle-supported --lifecycle
python3 scripts/check_live_provider.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --output /Users/moose/Desktop/Productivity/DeskBound/artifacts/wave3b-provider-20261126-provenance-supported --acceptance-only --verify-provenance
```

Both passed against the installed Codex app-server using the configured `gpt-6-luna` runtime/model. In the lifecycle run, approval denial ended failed without an MCP call or service child process; approval acceptance completed with one successful native `pwd` command and exactly one audited `read_task` callback; active cancellation ended cancelled and left no tracked provider descendants. The provenance smoke completed with a successful native command and callback, observed the requested marker, matched the frozen configuration revision, and matched the selected skill's hash to its actual fixture bytes. Evidence is in `lifecycle.json`, `smoke.json`, and `cancellation.json` in the respective output directories. No provider compatibility failure occurred in these journeys.

## Existing behavior coverage inspected

Source/test inspection found focused coverage for:

- Continuation run attribution, preserving project and agent, carrying the completed base revision, rejecting continuation while a run is active, rejecting invalid requests, and retaining queued follow-up messages: `crates/service/tests/conversations.rs`.
- Approval scoping, denial, and stale decision rejection: `crates/service/tests/workflows.rs`.
- Candidate/evidence revision matching and explicit acceptance/application protections: `crates/service/tests/delivery.rs` and `crates/service/tests/repository_changes.rs`.
- Service restart, attachment, cancellation-on-close, and bounded shutdown: `crates/desktop/tests/lifecycle.rs`; authenticated transport restart and rejected-command socket health: `crates/desktop/tests/service_transport.rs`.

I did not rerun the workspace suite or transport check; the primary reported those checks passed. The connected and live-provider scripts above were run independently against the primary release binaries.

## Findings and limits

- **Verification invocation mismatch:** lifecycle and provenance cannot be requested in one `check_live_provider.py` invocation, despite the assigned combined command. Running the supported modes separately produced both kinds of evidence. The report does not claim that one combined invocation passed.
- No additional concrete correctness defect was reproduced in the assigned continuation, approval, cancellation, restart, or revision-bound acceptance scope. Service behavior in the connected script is model-simulated; provider evidence covers the explicit Codex journeys listed above only.
- I did not drive native windows, review screenshots, or measure memory; those were outside this worker's assigned scope.
