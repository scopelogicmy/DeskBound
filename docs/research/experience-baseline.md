# Experience baseline, 2026-11-26

The supplied 1500×905 screenshot is the visual baseline. Its ten domain scores sum to 47/100. Small scene text, overlapping person labels, permanently empty detail space, wrapped navigation, and an inconspicuous task action are directly visible. This is a screenshot review, not a completed usability study.

A fresh launch of the existing release desktop and service completed on 2026-11-26 using:

```sh
python3 scripts/measure_combined.py --launch --seconds 12 --idle --report artifacts/experience-baseline-memory.json
```

Combined sampled peak RSS was 139,608,064 bytes, below the 200,000,000-byte feasibility limit. The report contains binary hashes, process identities, sampling limits, and GPU accounting notes. This revalidates idle feasibility only. It does not establish full-workload acceptance or source-to-release equivalence. External workloads were absent; dedicated GPU attribution was unavailable, and no GPU residency was subtracted.

The source baseline is `5a53e5b`; `c9e8143` adds the experience plan and shared workspace-view fields. Existing task creation, transcript paging, continuation, delivery, approval, and lifecycle behavior is present in source. Native interaction across the planned state/size matrix, five-user timing and satisfaction measurements, current live-provider workflow, and redesigned-build resource acceptance remain open.

# Integration contract

Primary owns state, module registration, main composition, protocol, manifests, and lockfile. Wave 1 workers share these view fields:

```rust
pub(crate) enum WorkspaceView {
    Office,
    Work,
}
```

`Office.workspace_view` selects the presentation. `task_composer_open` and `agent_configuration_open` control their respective surfaces. Existing task/project/composer fields remain available. The office camera continues to fit `egui::Context::available_rect()`. A Work central panel covers the scene; Office keeps the central region available for its camera. There is one selected task across both views.

Workers must request shared changes rather than independently editing this contract. Wave 1 native layout checks precede Wave 2 integration.

The current source workspace test suite passed before UI integration. The existing release connected coding scenario also passed using `python3 scripts/check_connected.py --bin-dir target/release --output artifacts/experience-baseline-connected`. It exercised real fixture file/process behavior through the service; it was scripted and does not establish live-provider compatibility or native UI usability.

## Shell integration checkpoint

The task-first shell was inspected in a real native window at the default 1220×800 client size. `artifacts/experience-wave1-native.png` includes actual egui controls and the existing office. The empty inspector is gone, the task action is prominent, and profiles/history are collapsed. Office readability work is still pending at this checkpoint.

Bevy's built-in screenshot path omitted egui overlays in this pinned integration. That path was removed rather than used as UI proof. `scripts/capture_native.py --pid <desktop-pid> --output <image.png>` captures a visible macOS window including overlays. Window-size CLI options allow repeatable target dimensions. Native capture requires local screen-capture access and Swift.

Computed WCAG sRGB contrast ratios for the integrated shell theme: body/panel 13.53:1, secondary/panel 5.53:1, white primary-button text/accent 6.33:1, inactive input boundary/background 3.24:1, and error/panel 6.43:1. These validate the named color pairs, not every rendered state.

## Full-capacity integration checkpoint

`scripts/check_experience.py --bin-dir target/debug --output artifacts/experience-wave1-capacity` exercised the real service with twelve executions held at explicit provider-start approvals and five queued builders. Each role occupied exactly three desks. No approval was granted and no model turn was launched. Native captures cover 1024×768, 1280×800, and 1500×905 plus a selected Work view.

The captures exposed an unbounded approval strip and office overlays appearing over Work view. The office overlays were suppressed in Work view; the approval case was assigned to the active conversation/attention worker. This is a failed full-capacity layout checkpoint awaiting Wave 2 correction, not graphical acceptance. Empty-window review alone had missed these defects.

Profile clicks now open the configuration surface instead of changing the task tab. Office detail access is independent of Work view, and hidden Work-view decoration stops moving. Persistence round-trip, thread-draft isolation, and shutdown flush tests passed. Five-person usability review, real input timing, real-provider end-to-end acceptance, and final release resource checks remain outstanding.

## Guided task creation integration

The guided composer is registered and replaces the temporary raw form. Integration corrected folder-picker result loss, stale validation after path edits, canonical-path expectations on macOS, and read-only agent admission. Three focused tests passed, including disposable Git dirty-file preservation and folder-result state handoff. Desktop Clippy with warnings denied passed after integration.

Native capture `artifacts/experience-composer-layout-fixed/1280-800-new-task.png` confirmed the request is visible at opening and the submit action stays below the independently scrolling setup. Subsequent copy/layout refinements collapse raw repository details and link directly to agent configuration. Simulation profiles explicitly state that they do not launch a coding runtime. Provider/model availability is still configuration-derived; the composer does not prove remote model availability.

## Conversation and attention integration

The integrated desktop test suite passed with 6 library, 35 binary, 20 lifecycle, and 2 transport tests; the real-service transport test remained intentionally ignored in this invocation. A subsequent focused test also passed for note confirmation: an old message or a different thread cannot clear the current draft.

`artifacts/experience-wave2-capacity-final` captured twelve pending requests and five queued builders at the three target sizes and in Work view. The office no longer collapses to a miniature block, and scene labels no longer overlay the transcript. Inspection found that direct approval controls could precede an action below the panel fold. The panel was changed to a compact request list with a full request window; that final request-window change still requires native verification.

Follow-ups now wait for service acceptance before clearing drafts and cannot start while the conversation has an active run. Saved notes remain drafts until a newly recorded matching user message confirms persistence. The transcript's default view hides note-taking and historical run metadata behind explicit disclosures.

## Native density and refinement checkpoint

The first independent visual review scored 82/100, below the target. The second pass addresses its four concrete findings, adds named seated workers, and provides persisted text scaling and reduced-motion controls. Captures exposed two display issues during this pass: context-only zoom was inconsistent with the Bevy renderer, and forced scale factor 1 made the window half-size on the current Retina display. The implementation now uses `EguiContextSettings::scale_factor` and the native window density.

The corrected release idle sample in `artifacts/experience-native-density-memory.json` passed at 138,330,112 bytes combined sampled peak over 14.804 seconds. No GPU residency was subtracted. This is a fresh feasibility check on the corrected display configuration, not the 30-minute mixed workload result. Desktop tests passed after the display fix. Final native captures and independent reassessment are pending at this checkpoint.
