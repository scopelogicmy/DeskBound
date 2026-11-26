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
