# Chief final verification — 2026-12-04

## Connected memory run

The rerunnable driver is [check_chief_memory.py](../../scripts/check_chief_memory.py). It requires the primary to confirm that the integrated release binaries are ready before execution. Default invocation:

```sh
python3 scripts/check_chief_memory.py \
  --output artifacts/chief-final-20261204-connected \
  --bin-dir target/release \
  --seconds 60 \
  --interval 0.25 \
  --active-minimum-seconds 30
```

The script launches a private loopback service and the native desktop with a per-run token passed only through the environment. It captures only the DeskBound window before and after the simulated Chief/Scout workflow using `scripts/capture_native.py`. It runs the actual connected acceptance binary until at least 30 seconds of connected file/process workload overlaps the paired RSS measurement. If a single acceptance run is shorter, it repeats the actual scenario, up to eight runs. It then configures simulated Chief and Scout profiles, creates a Chief objective and Scout job, starts and completes the simulated Scout task, stores evidence from the connected run's actual `report.json` and `final.diff`, and verifies objective-scoped FTS search plus an RPC artifact read. It uses no live provider session.

The driver records the desktop/service sampled RSS using `scripts.measure_combined.measure_pids`. It also samples the acceptance driver and its descendants as a separate external workload tree. The paired desktop/service sum is compared to the hard 200,000,000-byte limit; external workload memory does not count toward that app-process limit. The existing sampler reports app descendant processes separately. GPU residency remains unattributed and is not subtracted.

### Run evidence

The command completed with exit 0 on the primary's release-ready `target/release` binaries:

```sh
python3 scripts/check_chief_memory.py --output artifacts/chief-final-20261204-connected --bin-dir target/release --seconds 60 --interval 0.25 --active-minimum-seconds 30
```

The detailed paired memory sample is [combined-memory.json](../../artifacts/chief-final-20261204-connected/combined-memory.json); the scoped summary is [report.json](../../artifacts/chief-final-20261204-connected/report.json).

| Measure | Observed result |
| --- | ---: |
| Paired desktop + service sampled peak | **145,555,456 bytes** |
| Hard app-process budget | **200,000,000 bytes** |
| Headroom at measured peak | **54,444,544 bytes** |
| Desktop individual sampled peak | 133,496,832 bytes |
| Service individual sampled peak | 12,779,520 bytes |
| Sample count / duration | 240 / 59.754 seconds |
| Connected acceptance overlap during sample | 30.922 seconds |
| Connected acceptance runs | 8, all passed |
| Acceptance driver + descendant sampled peak | **272,302,080 bytes**, separately reported |
| Desktop/service descendant workload peak | 0 bytes observed |
| GPU residency | Unattributed; 0 bytes subtracted |

The driver loop repeated the connected acceptance run until it accumulated at least 30 seconds of active workload. That workload exercised the real HTTP/MCP service and actual Git/Cargo file/process commands. Its process tree is measured separately from the application cap. Shared RSS may be counted more than once within a process-tree sum. The primary later clarified that its separate Codex attempt failed before a model turn because `allow_shell=false` was unsupported, so it did not use a live model. Do not treat this run's external workload number as a host-wide process total.

The following post-workflow evidence also passed: the simulated Chief objective created a simulated Scout job; the harness completed the Scout task; objective-scoped evidence search returned one hit; and the RPC artifact read returned 1,835 bytes identical to the stored text, which came from the connected acceptance report and integrated diff. This demonstrates the connected service workflow path under a scripted simulated runtime, not live-provider behavior.

Both native captures succeeded and contain only the DeskBound window:

- [Window capture before the workflow](../../artifacts/chief-final-20261204-connected/chief-window.png)
- [Window capture after the workflow](../../artifacts/chief-final-20261204-connected/chief-window-after-workflow.png)

The after-workflow capture shows visible layout defects: role/desk labels and status counts overlap in the center; the board is wider than the visible window and clips after Review; and the Chief callout says “Needs approval” with one pending decision. The screenshot is evidence for UI follow-up, not a UI acceptance pass.

The measurement remains a sampled peak, not proof against between-sample spikes. GPU residency is unattributed, and external tools can be missed if they start and exit between samples or are reparented without naming the service data directory. This bounded run does not verify all roles, provider compatibility, loaded GPU use, full workflow coverage, or the remaining plan acceptance matrix.

## Primary integrated checks

The primary reported these outcomes for the integrated revision before starting the final audit runner: release workspace build passed; Rust suite reported 183 passed, 0 failed, 1 ignored; formatting, Clippy, and crate boundary checks passed; Python accounting reported 17 checks passed and lifecycle utility tests reported 2 passed. A separate live transport check was running and is not included in those counts. The primary owns those commands and this report records the results as primary-reported rather than as checks run by the memory driver.

## Live Codex retrieval checks

The primary ran both modes of `scripts/check_chief_provider.py` against the release service and installed Codex 0.173.0 with gpt-6-luna. Each completed one observed provider turn and reproduced a randomized witness available only through a stored evidence artifact. Scout fixture preparation used the simulated runtime; these checks establish native Chief retrieval only.

| Observed measure | Composed reads | Separate reads |
| --- | ---: | ---: |
| Audited MCP calls | 3 | 4 |
| Returned MCP JSON bytes | 2,781 | 3,338 |
| Reported input tokens | 91,409 | 116,990 |
| Reported cached input tokens | 79,616 | 91,648 |
| Reported output tokens | 404 | 506 |
| Reported compactions | 0 | 0 |

Audit files are `artifacts/chief-final-20261204-provider-composed-fixed/chief-provider.json` and `artifacts/chief-final-20261204-provider-sequential/chief-provider.json`. These are individual runs with different execution paths, not a controlled token benchmark. Input counts accumulate across provider inference requests; the number of internal model calls is unavailable. The result demonstrates smaller returned tool data in this fixture, not elimination of cache reads or a general token reduction guarantee.

## UI repair follow-up

The primary disabled the legacy Office overlay on startup and saved-state restore, removed the provider capability dump from the workspace header, separated intake actions from growing text fields, placed Chief conversation before the board, bounded vertical card scrolling, aligned board column tops, and wrapped Settings navigation. The desktop suite passed after the layout changes, and the final geometry tests passed after adding column alignment assertions. Workspace Clippy and crate-boundary checks passed again. The native capture report is `docs/research/chief-ui-verification-2026-12-04.md`.

A rebuilt development bundle is at `artifacts/DeskBound.app`. Packaging did not sign or notarize this bundle. It was not installed over the user's application.

## Final UI release memory and package checks

The primary reran the same connected memory driver against the final repaired release. `artifacts/chief-ui-repaired-20261204-memory/report.json` reports a paired peak of **146,194,432 bytes**, below the 200,000,000-byte cap, over 240 samples and 59.750 seconds. Connected file/process acceptance overlapped 31.092 seconds and all eight runs passed. The separately sampled acceptance driver/process tree peaked at 384,876,544 bytes; desktop/service descendant workload was zero observed. GPU residency remains unattributed and zero bytes were subtracted. A separate native-provider journey ran concurrently outside this measurement's process attribution, so external numbers are not a host-wide total.

`python3 scripts/test_package_macos.py --no-build --report artifacts/chief-ui-repaired-package-smoke.json` passed with native GUI smoke enabled. The package is unsigned and unnotarized; this does not validate the production updater trust chain.

## Integrated suite after UI repair

`cargo test --workspace` completed with **187 passed, 0 failed, 1 ignored**, across 36 result groups. The ignored authenticated restart test was already exercised separately through `scripts/check_desktop_transport.py`. Output is preserved at `/tmp/deskbound-chief-final-ui-tests.log`.

## Native handoff defect found during acceptance

The first live Chief/Scout journey exceeded its 180-second limit. A bounded 300-second retry completed its provider turns but correctly failed acceptance: Scout stored the raw artifact, yet repeated `submit_handoff` requests failed deserialization and Chief left the job in Review. The MCP tool advertised `package` as a generic object with prose fields, leaving nested evidence, participant, question, and verification types ambiguous. Chief did not treat provider completion as proof or accept missing handoff evidence. A complete nested MCP schema was added with a colocated typed-fixture regression test. It exposes nested required fields and types and prohibits invented verification records in the tool description. The corrected live journey subsequently passed against the rebuilt service; these two runs are failed acceptance evidence, not successes.

The integrated suite after the handoff schema correction completed with **188 passed, 0 failed, 1 ignored**, across 36 result groups, recorded in `/tmp/deskbound-chief-schema-final-tests.log`. Workspace Clippy and boundary checks passed again. The release service was rebuilt and repackaged into the development app bundle.

## Completed live Chief → Scout → Chief journey

`python3 scripts/check_chief_journey.py --output artifacts/chief-final-20261204-native-journey-schema --bin-dir target/release --timeout 300` passed. The audit is `artifacts/chief-final-20261204-native-journey-schema/chief-journey.json`. Three actual Codex gpt-6-luna provider starts used three distinct task credentials and isolated worktrees: initial Chief, Scout, resumed Chief. Scout stored the actual committed fixture, submitted a valid standardized handoff, and the durable wake resumed Chief. Chief read the handoff and raw artifact, reproduced the randomized witness, and accepted the job as Done with the exact handoff ID. No provider process remained after completion.

This proves the observed Scout retrieval/handoff/Chief acceptance path. It does not establish Builder/Breaker/Operator provider compatibility, the full acceptance/soak matrix, or a production signed update installation.
