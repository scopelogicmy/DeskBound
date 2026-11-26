# Integrated chat redesign review

## Run details

- Checkout: `/Users/moose/Desktop/Productivity/DeskBound`
- Source revision: `35faff677c5026a7ef45c360f81c7f376d1a0dba`
- Release build: `cargo build --release -p deskbound-desktop` — passed; artifacts already up to date.
- Native experience runner: `python3 scripts/check_experience.py --bin-dir target/release --output artifacts/experience-chat-native` — passed.
- Enlarged runner: `python3 scripts/check_experience.py --bin-dir target/release --scale-only --ui-scale 1.25 --output artifacts/experience-chat-enlarged` — passed.
- Supplemental 1024×768 work capture used the runner's existing `capture`, service, and fixture helpers; no product or automation source was changed.
- All 16 generated PNG captures were visually inspected.

The native runner covered first-run, returning project, invalid project, new task, office at 1024×768, 1280×800, and 1500×905, reduced-motion office, work, approval, disconnected, and restored states. The enlarged runner added reduced-motion office, work, and composer at 125% UI scale. The separate 1024×768 work capture is `artifacts/experience-chat-1024/1024-768-1024-conversation.png`.

## Findings

- **1280×800 work:** the conversation view keeps its header, tabs, search, follow-live control, reply field, reply label, availability text, and Send control in view. The persistent composer is visible.
- **1024×768 work:** the title, conversation tabs, search, follow-live control, task prompt, and complete reply composer remain visible. The extra left-side profile/history content uses the available space without obscuring the conversation.
- **125% work:** the reply field extends under the fixed bottom decision bar. Only its top edge is visible; the reply label and Send row are below the bar. This is a reproducible clipping issue in `1280-800-enlarged-work.png`.
- **125% new-task composer:** the form's primary fields and Start task button are visible. Its overlay fills most of the window but does not obscure its own primary action.
- The global navigation remains legible and does not overlap at the inspected sizes. Long task names in the left task list truncate with ellipses.
- Captured conversations contain the initial user task prompt only. No assistant response, tool call, or tool result was present in the fixture, so chronological speaker ordering and tool-result readability remain unverified. These captures do not demonstrate provider behavior.

## Evidence

The runner reports `passed: true`, 3 occupied seats for each of Planner, Builder, Reviewer, and Tester, 5 queued builders, and 12 pending approvals. It also records restored interrupted tasks. It does not drive keyboard or mouse input; the focused fields and rendered views are native captures, not evidence of input, IME, accessibility, or interaction success.

The release desktop SHA-256 is `5f0a4b55559f1b797190d2c43207400fcea43638fb165c31123c834d53a61e1b`; service SHA-256 is `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`. Both capture reports record source revision `35faff677c5026a7ef45c360f81c7f376d1a0dba`. Packaging was refreshed from these exact binaries; it was not signed or notarized.

The design references in [experience-chat-design.md](experience-chat-design.md) are interaction-pattern references only. They are not DeskBound contracts and do not establish real-provider compatibility.
