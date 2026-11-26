# Integrated chat redesign review

## Current recheck, 2026-11-26

- Checkout: `/Users/moose/Desktop/Productivity/DeskBound`
- Source revision: `3be6db955d5d70aec487d79d3632cac716e95f3f`
- Release build: `cargo build --release -p deskbound-desktop` — passed; completed before the captures.
- Native experience runner: `python3 scripts/check_experience.py --bin-dir target/release --output artifacts/experience-pinned-chat-native` — passed.
- Enlarged runner: `python3 scripts/check_experience.py --bin-dir target/release --scale-only --ui-scale 1.25 --output artifacts/experience-pinned-chat-enlarged` — passed.
- Additional 1024×768 conversation capture: `artifacts/experience-pinned-chat-1024/1024-768-1024-conversation.png`, produced with the existing native capture and service helpers.
- The three relevant conversation captures were visually inspected: native 1280×800, native 1024×768, and 125% 1280×800.

The native runner captured first-run, returning project, invalid project, new task, office at 1024×768, 1280×800, and 1500×905, reduced-motion office, work, approval, disconnected, and restored states. The enlarged runner captured reduced-motion office, work, and new-task composer at 125% UI scale.

## Findings

- **1280×800 work:** the complete reply textarea, Reply label, availability text, and Send control are visible above the fixed decision strip.
- **1024×768 work:** the complete reply textarea, Reply label, availability text, and Send control are visible above the fixed decision strip. The profile/history content remains in the left column.
- **125% work:** the composer is still clipped. The reply textarea extends to the bottom edge of the conversation viewport, and the Reply row is cut off there: the Send button is only partially visible. The fixed decision strip remains below that viewport. This is visible in `artifacts/experience-pinned-chat-enlarged/1280-800-enlarged-work.png`; the new `show_inside` placement and removal of the hardcoded height did not resolve the enlarged layout.
- **125% new-task composer:** the task form and Start task action are visible.
- The global navigation remains legible at inspected sizes. Long task names truncate in the task list.
- The prompt has moved inside the transcript scroll region. The fixture still contains only the initial user prompt; it has no assistant text, tool call, or tool result. Chronological speaker ordering, tool-result readability, and actual-provider transcript behavior remain unverified. No synthetic agent response was added.

## Evidence and limits

The runner reports `passed: true`, 3 occupied seats for each of Planner, Builder, Reviewer, and Tester, 5 queued builders, 12 pending approvals, and restored interrupted tasks. It does not drive keyboard or mouse input. These native captures do not establish input, IME, accessibility, or interaction success.

The release desktop SHA-256 is `665b06312a6c8de7dd425e534354658044ce59cb04dadbfe2947b9cbd7f4df51`; service SHA-256 is `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`. The capture reports record source revision `3be6db955d5d70aec487d79d3632cac716e95f3f`. Packaging was refreshed from these exact binaries; it was not signed or notarized.

The design references in [experience-chat-design.md](experience-chat-design.md) are interaction-pattern references only. They are not DeskBound contracts and do not establish real-provider compatibility.

## Primary compact-header recheck

Source `b72dad8` follows the earlier clipping findings with a metric-sized reply panel, a compact More menu, explicit transcript clipping, and a smaller conversation header. The primary visually inspected `artifacts/experience-chat-header-native/1280-800-enlarged-work.png` after the release build and scale-only capture completed successfully. At 125%, the initial You message is readable, the transcript stays above the reply field, and the full More/status/Send row sits above the decision strip. This closes the observed enlarged clipping/overlap defect for this capture, not native input, expanded menus, or populated agent/tool chronology. The local app bundle was refreshed from this release. A final five-minute resource measurement is pending against this exact binary.
