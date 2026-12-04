# Chief native UI verification — 2026-12-04

## Capture runner

The bounded native-window runner is [check_chief_ui.py](../../scripts/check_chief_ui.py). It must only be run after the primary confirms **UI RELEASE READY**; it does not build binaries or start providers.

```sh
python3 scripts/check_chief_ui.py \
  --output artifacts/chief-ui-repaired-20261204-clean2 \
  --bin-dir target/release
```

It launches private services with temporary state and in-memory tokens, initializes an isolated Git fixture, and launches only owned release desktop PIDs. The accepted capture set is under [artifacts/chief-ui-repaired-20261204-clean2](../../artifacts/chief-ui-repaired-20261204-clean2/). It includes an empty first-run at 1220×800, a loaded Chief objective with one Scout job in Review and an actual README artifact/handoff, Settings at 1220×800, and empty first-run plus Settings at 1024×768 with UI scale 1.25. Before creating work, the runner switches the existing default `chief` and `scout` profiles to `simulated` with approval disabled, then verifies the created Chief and Scout tasks also use the simulated runtime. It saves the service snapshot, objective/job/handoff/artifact references, requested geometry and PNG pixel sizes alongside the images. The runner stopped all processes it launched; a post-run check found no process naming its unique `deskbound-chief-ui-*` temporary directory.

The earlier memory-run capture at [chief-window-after-workflow.png](../../artifacts/chief-final-20261204-connected/chief-window-after-workflow.png) is historical evidence of the prior layout: role/desk labels and counts overlap, the job board clips horizontally after Review, and the Chief card shows a pending approval. It is not evidence about the repaired release.

## UI release run

The primary's **UI RELEASE READY** signal arrived, and the capture command above completed with exit 0 using the current `target/release` binaries. No Cargo build was run by this worker.

| Scenario | Requested size / scale | PNG pixel size | Capture |
| --- | --- | --- | --- |
| Empty first run | 1220×800 / 100% | 1332×944 | [first-run-1220x800.png](../../artifacts/chief-ui-repaired-20261204-clean2/first-run-1220x800.png) |
| Loaded Scout Review job | 1220×800 / 100% | 1332×944 | [loaded-review-1220x800.png](../../artifacts/chief-ui-repaired-20261204-clean2/loaded-review-1220x800.png) |
| Settings | 1220×800 / 100% | 1288×900 | [settings-1220x800.png](../../artifacts/chief-ui-repaired-20261204-clean2/settings-1220x800.png) |
| Empty first run | 1024×768 / 125% | 1092×868 | [first-run-1024x768-scale-1_25.png](../../artifacts/chief-ui-repaired-20261204-clean2/first-run-1024x768-scale-1_25.png) |
| Settings | 1024×768 / 125% | 1092×868 | [settings-1024x768-scale-1_25.png](../../artifacts/chief-ui-repaired-20261204-clean2/settings-1024x768-scale-1_25.png) |

The loaded Review capture opens at the top. The six board columns align, the old overlay and horizontal scrollbar are absent, and the Review card identifies the completed Scout attempt. At this viewport, lower board and inspector content continues below the fold and is available by vertical scrolling. The 1220 first-run status reads “No objective yet” while the header shows “Service connected.” At 1024×768 and 125%, Settings wraps “Provider & updates” to a second tab row, and the Appearance panel confirms 125%. The 1024 first-run capture also opens at the top; its lower board and inspector content continues below the fold.

The accepted simulated seed is detailed in [report.json](../../artifacts/chief-ui-repaired-20261204-clean2/report.json), [service-snapshot.json](../../artifacts/chief-ui-repaired-20261204-clean2/service-snapshot.json), and [workflow-seed.json](../../artifacts/chief-ui-repaired-20261204-clean2/workflow-seed.json). It records a Scout job in Review, its submitted handoff, and a content-addressed artifact whose RPC read matched the actual fixture `README.md`. Both configured defaults and both created task records are explicitly simulated; the run made no live model call.

Several earlier capture directories are preserved but are **not accepted provider-free evidence**. The first script version added simulated profiles under new IDs instead of modifying the existing `chief` default. The workflow therefore selected the original default Chief with `runtime=codex`; the saved snapshot in `artifacts/chief-ui-repaired-20261204-final` confirms that misconfiguration and a running task. The service log was empty, but the run does not prove whether a provider process or model turn occurred. Do not make simulated-runtime or no-provider claims from `captures`, `captures-retry1`, `captures-retry2`, or `final`. The `clean` attempt changed the correct defaults but stopped before worker dispatch on a stale Scout ID; `clean2` corrected that ID and is the accepted evidence set above.

## Concurrent provider note

The prior final-verification report said a separate live Codex retrieval check was running concurrently. The primary corrected that: the provider attempt failed before a model turn because `allow_shell=false` was unsupported, so it did not use a live model. The transport restart check subsequently passed.

## Review limits

Native screenshots establish rendered states at requested window sizes. They do not establish pointer, keyboard, focus, display-scaling, or accessibility behavior. This fixture covers one Scout job, one handoff/artifact, and Settings; it is not the complete workflow acceptance matrix.
