# Native UI feasibility findings

Measured on 2026-11-25, macOS 26.6.2, Apple M5 Pro, arm64, 24 GiB system RAM. The selected experimental pairing is Rust 1.87.0, Bevy 0.16.1, and bevy_egui 0.34.1. The application lockfile pins compatible transitive image and UUID versions. This pairing uses the installed compiler; newer framework versions have not been evaluated.

## Current connected-native check

On 2026-11-25, the debug desktop ran for 25 seconds against the actual Rust service while the connected coding simulation executed. Desktop and scenario exit codes were both 0. Evidence is in the local ignored directory `artifacts/native-wave1-yedp96bh/`.

Window capture failed with `could not create image from window`. `CGPreflightScreenCaptureAccess()` returned false. The user chose to keep visual verification pending. This run establishes native launch and concurrent workload execution, not correct rendering, selection, focus, clipboard, IME, or accessibility behavior. It is not a final performance benchmark.

The implemented application now has a connected service, persisted configuration and history, real desk occupancy, queued workers, lifecycle visuals, and a `--list-only` launch mode. The feasibility descriptions below describe earlier checkpoints. Combined-process release measurements remain pending.

## Original 100 MB outcome

The native desktop does not satisfy the hard 100,000,000-byte app memory budget. The final release prototype peaked at **131,956,736 bytes** before adding a service. That measurement stopped native feature expansion under the original budget. This is evidence about this prototype and configuration, not proof that every Bevy application must exceed the limit.

The original prototype peaked at 125,517,824 bytes. A smaller window, a scale-factor override of 1, and disabled multisample antialiasing did not establish an improvement: subsequent animated and reduced-motion runs remained above the cap. Do not attribute normal run-to-run variation to a proven optimization.

The final executable exited successfully after its timed native-window run. The measurement script uses OS high-water RSS and samples process RSS/CPU every 200 ms. It records the final binary SHA-256. Reports are retained in `measurements/`. GPU and driver memory are not separately attributed; some unified-memory graphics allocations may contribute to process RSS. A 15-second run does not prove settled-idle CPU, long-term memory stability, frame pacing, or the complete application budget.

A separate `vmmap -summary` inspection succeeded on the timed reduced-motion process. Its raw summary is retained as `measurements/native-vmmap.txt`. It exposes sizable graphics allocations, but its region totals include shared mappings and are not interchangeable with the RSS acceptance metric. No allocation-level root cause or proven optimization is claimed.

## Original feasibility scope

The prototype contains four role sections and twelve desk/worker placeholders, selection controls, simple animation, incremental preview text, a bounded Unicode transcript, an unsaved instructions editor, and reduced motion. Rendering and UI code occupy separate modules. The preview text is generated locally and explicitly labeled; it does not claim tools actually ran.

The executable compiles and its timed window runs complete. Unicode projection behavior is tested. Mouse interaction, clipboard, IME, accessibility, hidden-window behavior, full sprite art, and visual layout have not been interactively verified. The prototype is not a polished or complete office.

At the original feasibility checkpoint, no backend, persistent settings, native provider session, RPC/MCP connection, real desk occupancy, or queued child-agent rendering was wired into the window. These areas have since received implementation; see the current connected-native check above.

## Reproduce

```sh
cargo build --release -p deskbound-desktop
python3 scripts/measure_native.py --seconds 15 --output artifacts/native-memory.json
```

The script now enforces the revised 200 MB cap and exits 1 when the memory gate fails even when the native executable exits 0. See the root README for the standalone coding simulation and other checks.

## Decision

Keep the Rust backend boundary and standalone simulator independent of rendering. The user subsequently authorized a 200 MB combined desktop/service budget. The existing desktop baseline fits the revised cap, so implementation may continue within that budget. Full backend/workload acceptance is still required. Retain the original 100 MB failures as historical evidence; do not relabel them as original passes. No framework replacement is implied by this budget revision.

## Revised 200 MB measurement

The user-authorized budget recheck peaked at 127,107,072 bytes for the desktop alone and passed. The same executable SHA-256 was used. Normal run-to-run variation is not an optimization claim. At that measurement checkpoint the backend did not exist. Combined memory still needs verification against the current implementation. The new record is `measurements/native-budget-200.json`.
