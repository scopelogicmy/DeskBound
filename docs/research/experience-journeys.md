# Experience verification journeys

This document prepares repeatable native acceptance runs for the experience-quality plan. It defines observations and scoring; it is not evidence that a journey has passed. Record the build, operator, display scale, provider, timings, screenshots, failures, and outcome in a separate run record for each session.

## Test setup

Use a release build of the exact revision under review and run the desktop with its managed service. For scripted preparation only, the connected simulator can create real files and worktrees, but it does not establish native-provider compatibility. Use a disposable Git repository with a clean `main` branch and a configured provider for user journeys. Do not use a valuable checkout. Record whether the provider is scripted or real. Keep credentials out of screenshots and notes.

Run the same state matrix at 1280×800 and 1500×905 at the platform's normal display scale. Repeat the empty, selected-task, conversation, and changes states at 1024×768 and at enlarged text/display scale. Preserve window dimensions and scale in screenshot filenames. At each size, verify keyboard traversal as well as pointer use. Capture the full window, including navigation and bottom controls.

Prepare actual states rather than relying on labels or mock cards:

| State | Preparation and required observation |
| --- | --- |
| Empty | Fresh application data and a disposable empty repository. Verify there is a clear first action and no fabricated worker activity. |
| Starting | Submit a valid task and observe the accepted/queued/starting transition through provider startup. Note whether durable service acceptance is distinguishable from startup. |
| Running | Keep one task active while an unrelated task is selected. Verify its task state and latest observed activity remain understandable. |
| Queued | Occupy the available role capacity, submit another task, and verify queue state/position and that queued cancellation does not launch work. |
| Approval | Trigger an approval request through a supported provider/tool path. Verify owner, exact action and scope, allow/deny controls, and resolved/stale status. Deny a real side-effect request and inspect the target to confirm it did not happen. |
| Failure | Cause a disposable task/check to fail. Verify retained output and a specific recovery action; do not accept partial output as success. |
| Completed | Finish a task with a real candidate diff. Inspect changed files, revision-bound evidence, and the explicit accept/apply distinction. |
| Disconnected | Interrupt the service connection while work exists. Confirm last-known state is marked stale and the UI does not imply execution stopped. |
| Restored | Restore the service connection or restart the managed service. Confirm history is available, state reconciles, and no task/message/edit is duplicated or blindly replayed. |

At 1024×768 and enlarged scale, include the states with the densest content (running conversation, approval, changes/diff, and navigation). Record clipping, overlap, unreachable controls, wrapped tabs, and whether returning to the task preserves selection and draft. Do not infer contrast, focus visibility, or text legibility from source constants; inspect native rendering. Record measured contrast for normal text (4.5:1 target) and meaningful control/focus boundaries (3:1 target).

## Core user journeys

Use five representative developers who have not been coached through the interface. Give each person the task prompt and repository, but no control-by-control directions. Record time, clicks or key actions, wrong turns, moderator prompts, observed results, and confidence ratings. Run journeys independently and reset to the stated starting condition between participants. A core journey passes for a participant only when completed without moderator instruction and the stated artifact/state is verified.

### 1. First task from an empty project

Starting condition: configured provider, fresh DeskBound state, clean disposable repository, no recent project. Prompt: “Add a short usage section to README.md explaining how to run the project’s existing check.”

Ask the participant to select the repository, choose an agent/runtime and execution mode, submit the task, and identify what happens next. Record time from opening the app to durable submission, excluding provider execution and authentication. Verify that the created task is selected and that the actual repository/candidate contains the requested change. Record whether prerequisites, selected model/runtime, and execution mode were clear and whether the draft survived any inline validation error.

### 2. Follow activity, inspect older messages, preserve a draft, and respond to approval

Starting condition: one deliberately paced task with multiple observed messages and an approval-capable operation. Use a task that makes a harmless, reviewable edit in the disposable repository. During the run, navigate to another task and back; scroll up to read an earlier message while new activity arrives; switch follow-live off and on; enter a follow-up draft without sending it; visit another view and return to the conversation.

Verify that older-message reading does not jump unexpectedly, follow-live is explicit, the draft remains attached to the correct thread, and “Jump to latest” (or equivalent) returns to current activity. When an approval appears, identify its owning task, requested operation, scope, and consequences. Deny once and verify no side effect; if the operation is safely repeatable, request it again and allow it. Confirm the UI shows the resolved state and the real result. Record interaction latency for warm local controls; target p95 is below 100 ms under the acceptance workload.

### 3. Inspect evidence and apply a result deliberately

Starting condition: completed candidate with at least one changed file and available verification evidence. Ask the participant to locate the result, identify the candidate revision and target branch, inspect the diff, distinguish passed, failed, absent, or stale evidence, accept the result, then explicitly apply it.

Verify the repository's target branch changed only after the explicit apply action, and that its resulting HEAD is the reviewed candidate. Also verify that a changed candidate revision invalidates prior revision-bound evidence. Record any confusion between accepting a result and changing the branch.

### 4. Recover after disconnect and restart

Starting condition: active or approval-waiting task, unsent thread draft, and a second completed task in history. Disconnect or restart the service using the supported test procedure. Ask the participant to interpret the status, reconnect, find the active task and completed history, and decide what to do next.

Verify stale status is visible during disconnection, the UI does not claim the worker stopped, the draft and task selection survive where supported, and recovery does not duplicate messages, edits, or launches. Any uncertain/interrupted operation must be explained before retry. Record whether the user can identify who is working, what is blocked, and what requires input within ten seconds.

For the five-person study, at least four participants must complete each core journey without moderator instructions. Record failures rather than replacing them with satisfaction ratings. At least four of five should rate both clarity and confidence 4/5 or higher. Treat these results as formative evidence, not statistical proof.

## Ten-domain review rubric

Score each domain from 1 to 10 using the same matched states, window dimensions, display scale, and evidence at baseline and final review. A score describes observed quality, not completion of a checklist. Add a short evidence-based rationale and screenshot references for every score. Use whole-number scores; do not round an average. Passing the visual gate requires at least 90/100 total and no domain below 8.

| Domain | What a 1 looks like | What a 5 looks like | What a 10 requires evidence for |
| --- | --- | --- | --- |
| Visual hierarchy | No clear current task or next action | Main task is findable, but secondary information competes | Four of five observers identify the next action within five seconds across empty, running, approval, and result states |
| Typography | Text is unreadable or clipped at normal use | Most text is legible; dense or scaled states strain | Body/secondary/heading hierarchy remains legible at target and enlarged scales without clipping |
| Color and contrast | Status relies on color; text/focus is hard to see | Most controls are distinguishable; some focus/status cues are weak | Measured contrast targets are met and status remains clear without color; keyboard focus is visible in native rendering |
| Layout and proportions | Core content is hidden or squeezed | Main work fits, but panels compete or waste space | Matched sizes show readable work area, responsive narrow layout, and no inaccessible controls |
| Spacing and density | Overlap or crowding blocks use | Routine states fit; full/exception states are crowded | Full queues, long conversation, approval, and diff remain scannable without overlap |
| Navigation | Users lose task context or cannot return | Common destinations work but require hunting | Unassisted users move between tasks, parent/child context, conversation, changes, and recovery while retaining selection/draft |
| Task assignment | Submission is blocked by unexplained requirements | A knowledgeable user can submit with some friction | First/returning timing targets pass; selected project/agent/runtime/mode and validation remedies are clear |
| Empty-state design | Blank or misleading; suggests nonexistent activity | Offers a usable start but omits context or next steps | Fresh-project user can identify and begin a valid task without fake activity or hidden prerequisites |
| Office visualization | State/person relationships cannot be read | Most workers are distinguishable; queues or selection are unclear | Full-capacity scene has collision-free labels, text/icon state, reliable selection, and useful queue visibility |
| Visual consistency | Same action/status changes meaning across screens | Most controls align; several states feel unrelated | Shared hierarchy, status language, focus, spacing, and action emphasis remain coherent across all matched states |

## Existing automated coverage and native-test boundary

Existing checks already cover adjacent cross-boundary behavior: `crates/desktop/tests/service_transport.rs` exercises desktop connection authentication and recovery across a real service restart (ignored unless run with `scripts/check_desktop_transport.py`); `crates/acceptance/tests/gate_a_journey.rs` drives a disposable repository/service journey; and `crates/acceptance/tests/delivery_journey.rs` exercises approval, candidate inspection, verification, explicit application, and reopen behavior through the service protocol. Service tests additionally cover persistence, continuation, delivery, and revision evidence.

No new `crates/desktop/tests/experience.rs` is added in this preparation. There is no existing native UI automation harness or public UI interaction/snapshot seam for faithfully exercising keyboard focus, follow-live, per-thread drafts, clipping, or native rendering. A test that asserts source text or private egui state would not verify those user-visible behaviors; duplicating the existing real-service transport test would not protect a distinct experience behavior. Run those checks in the native five-person and keyboard journeys above. If stable public UI automation interfaces are introduced later, add regression tests there and keep service/protocol behavior in their current cross-boundary suites.

## Run record template

For each run, record:

- Revision/build identifier, OS, provider/runtime and capability notes, display scale, window size, and whether the flow used a real provider or scripted simulation.
- Participant identifier (non-identifying), journey, start/end times, completion, moderator prompts, wrong turns, and verified file/process/repository outcome.
- Screenshot paths and ten individual domain scores with concise rationale.
- Keyboard focus, contrast measurements, control response timings, clipping/overlap, approval denial result, reconnect/restart result, and memory report reference.
- Limitations, unavailable external-process/GPU measurement, and any failure that blocks acceptance.

Native journey evidence and memory measurements are separate artifacts. Report external provider/tool workloads and GPU accounting separately from the combined desktop/service resident-memory total; compare the latter with the 200,000,000-byte hard limit.
