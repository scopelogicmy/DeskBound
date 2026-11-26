# Experience acceptance record

Implementation and verification are in progress. No 9/10 score or release acceptance is claimed.

## Implemented behavior

- Task-first shell with a prominent task action, independently scrolling task/history/profile lists, conditional task details, and separate Office and Work views.
- Guided repository/task composer with recent paths, a native macOS folder picker, asynchronous Git checks, immutable starting revision, and explicit single-agent versus reviewed workflow choice.
- Per-thread message and follow-up drafts, recent project/selection persistence, and background atomic writes with shutdown flush.
- Office hover/selection details, larger people, distinct role capacity, waiting positions, and readable desk numbers without repeated label bars.
- Bounded attention list with a full action review window, task-owned conversation links, explicit allow/deny, paged tool output, and follow-live controls.
- Follow-ups create a new run in the existing conversation. An active run blocks continuation. Submitted drafts survive until service acceptance or actual note recording confirms the result.
- Contextual results and revision-bound delivery evidence. Acceptance and applying to a branch remain separate actions.
- Socket-derived connection status, retained stale state, interrupted-work guidance, and explicit leave-running versus cancel-and-quit choices.

## Evidence collected

The baseline release idle sample peaked at 139,608,064 bytes for desktop and service together. This is baseline feasibility evidence, not the redesigned release's memory result. GPU attribution was unavailable and no GPU residency was subtracted. External workloads were absent.

The workspace suite passed after initial delivery integration and restoration of explicit attached-task cancellation. The real-process transport test then passed after updating its startup wait for socket-derived connection state and adding a rejected-command health assertion. Desktop-specific suites and focused repository/draft tests also passed. The original connected release coding scenario passed against actual fixture files/processes. These results do not establish the final release's native workflow or live-provider compatibility.

Native window captures under `artifacts/experience-wave2-capacity-final` cover twelve executions held at provider-start approvals, five queued builders, three target window sizes, and Work view. No provider-start approval was granted and no model turn was executed. Captures exposed defects that were corrected during integration; final captures are still required after the last changes.

## Open acceptance gates

- Independent ten-domain review on the final integrated build, average at least 9/10 and no domain below 8.
- Five representative developers' unassisted journeys, timings, clarity, and confidence ratings.
- Native input/focus, approval-window interaction, completed delivery inspection, and explicit branch application from the UI. Enlarged text capture is being added in the refinement pass.
- Final release combined memory, heavy output with 10,000 retained messages, response latency, and a 30-minute mixed-workload soak.
- Fresh real-provider execution and scoped approval/cancellation passed for the installed Codex lifecycle/provenance journeys. Broader provider behavior remains outside this evidence.
- Configuration-derived model labels do not prove provider/model availability. The UI does not yet have a verified live model catalog check before submission.
- Durable wall-clock task duration is not exposed by the current task contract. No fabricated elapsed times or ETAs are displayed.

## Review rules

Score the same ten domains and state/size matrix as the baseline. Report missing evidence as unverified. Scripted models and source inspection cannot prove native input behavior or live-provider compatibility. Every final report must identify its build revision and actual checks.

## Independent review and refinement

The first independent screenshot review scored the release 82/100. The target was not met. A second implementation pass reduces permanent attention space, keeps stale status visible locally, compacts task rows, simplifies task setup, surfaces recovery before history, and adds legible seated-worker names. Display settings now support persisted 100–150% UI scale and reduced motion. The enlarged office projection uses the same coordinate conversion as egui. A new independent review and final resource measurements must assess the refined build.

The live workflow report records actual connected fixture changes and installed Codex approval denial, one audited callback plus native command success, cancellation without surviving tracked descendants, and matching skill/configuration provenance. Lifecycle and provenance were run in separate supported script modes. These are bounded compatibility checks, not proof of every provider capability.

## Final clarity checkpoint

The second independent review scored source `b7b6cd8` at 89/100, with typography at 8 and the other nine domains at 9. That score remains below the target. Source `b2689f6` widens office desk/name spacing, removes duplicate invalid-project guidance, and frames exact approval actions as selectable monospace text. Fresh native captures are recorded under `artifacts/experience-final-clarity-native`; an independent reassessment is pending.

The final clarity release build succeeded. All 20 lifecycle integration tests and desktop all-target Clippy with warnings denied passed after test-only commit `2c260d0` isolated fixture executables. The original reparenting test passed alone after an intermittent shared-debug-executable launch failure; fixtures now build once and copy the executable into each owned temporary directory. Boundary checks passed. The local unsigned app bundle at `artifacts/DeskBound-experience.app` was refreshed from the clarity release binaries. No native input or long-soak acceptance is implied by these checks.
