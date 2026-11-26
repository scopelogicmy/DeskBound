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

The workspace suite passed after initial delivery integration and restoration of explicit attached-task cancellation. Desktop-specific suites and focused repository/draft tests also passed. The original connected release coding scenario passed against actual fixture files/processes. These results do not establish the final release's native workflow or live-provider compatibility.

Native window captures under `artifacts/experience-wave2-capacity-final` cover twelve executions held at provider-start approvals, five queued builders, three target window sizes, and Work view. No provider-start approval was granted and no model turn was executed. Captures exposed defects that were corrected during integration; final captures are still required after the last changes.

## Open acceptance gates

- Independent ten-domain review on the final integrated build, average at least 9/10 and no domain below 8.
- Five representative developers' unassisted journeys, timings, clarity, and confidence ratings.
- Native input/focus and enlarged-text checks, approval-window interaction, completed delivery inspection, and explicit branch application from the UI.
- Final release combined memory, heavy output with 10,000 retained messages, response latency, and a 30-minute mixed-workload soak.
- Fresh real-provider execution, scoped approval/cancellation, and configuration compatibility evidence.
- Configuration-derived model labels do not prove provider/model availability. The UI does not yet have a verified live model catalog check before submission.
- Durable wall-clock task duration is not exposed by the current task contract. No fabricated elapsed times or ETAs are displayed.

## Review rules

Score the same ten domains and state/size matrix as the baseline. Report missing evidence as unverified. Scripted models and source inspection cannot prove native input behavior or live-provider compatibility. Every final report must identify its build revision and actual checks.
