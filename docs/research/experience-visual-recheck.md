# Experience visual recheck, 2026-11-26

Independent screenshot reassessment of source revision `b7b6cd8b3a4317f5afa30fec61b12c608a71a750`. I viewed all twelve PNGs listed in `/Users/moose/Desktop/Productivity/DeskBound/artifacts/experience-reviewed-native/report.json`: first-run, returning-task, invalid-project, new-task, office at 1024×768, 1280×800, and 1500×905, enlarged text with reduced motion, Work, approval, disconnected, and restored/interrupted. The captures report native window dimensions and use the Bevy egui display-density correction.

The report records desktop SHA-256 `93bc115ec4125f472609e89157bb8de2347f1b4c457a40e175d685c1a3b25025` and service SHA-256 `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`. Its fixture has twelve occupied desks, five queued workers, twelve approvals, and restored queued/interrupted states. I treated these as fixture/capture metadata, not proof of provider execution or user success.

## Scores

Same ten domains and 1–10 scale as the previous review. Scores judge the rendered evidence, not implementation intent.

| Domain | Score | Evidence and rationale |
| --- | ---: | --- |
| Hierarchy | 9 | First-run and returning-user dialogs lead with the task request and keep project readiness, agent choice, and submission in a clear order. Office attention has one compact pending count and direct “Review next” / “View all” actions. The 12-item queue itself requires opening a separate surface. |
| Typography | 8 | Normal-size body and task labels are readable throughout the three office sizes. At 125% the text remains readable, but role labels wrap and Planner/Reviewer names become abbreviated (`Pla… 1`, `Rev… 1`). Long approval paths also form dense wrapped text. |
| Color / contrast | 9 | Warm surfaces and accent remain consistent; connection, approval, and error states carry text as well as color. Source theme contrast measurements from the prior review remain applicable: INK/PANEL 13.53:1, MUTED/PANEL 5.53:1, white/ACCENT 6.33:1, DANGER/PANEL 6.43:1, SUCCESS/PANEL 5.69:1, WARNING/PANEL 5.90:1. Quiet BORDER/PANEL remains 1.31:1, so it should not be the only control boundary. This is not a per-pixel audit of every rendered state. |
| Layout / proportions | 9 | The office fits at all three target sizes. Work uses a broad task surface; Office keeps the scene central. The composer exposes its essential fields and primary action in the first-task and returning-task captures. The approval detail dialog is large and covers much of the 1280×800 office while open. |
| Spacing / density | 9 | The approval strip is 64–70 px and shows the 12-pending count without consuming the old tall queue area. Five waiting people fit in a row, with overflow still represented in the role count and task list. Dense full paths remain confined to approval details. |
| Navigation | 9 | Office/Work and task tabs are visible and do not wrap at normal scale. Task cards remain two-line and focusable by appearance, attention links to the owning conversation, and the disconnected view marks task state stale. The screenshots do not prove keyboard traversal or mouse hit behavior. |
| Assignment | 9 | The first-run path explains the task and asks for a project; the returning case restores a draft, recent repository, repository-ready branch, and configured Codex `gpt-6-luna` choice. The invalid-project state names the corrective issue. The first-run fixture shows Simulation; screenshots do not prove general model-catalog discovery or availability. |
| Empty state | 9 | A fresh task state offers “Start your first task,” a concrete example, project browsing, and agent/workflow selection without fake work. The disabled action explains that the task description is required. The invalid-project capture repeats the same repository error below the project field and in the footer. |
| Office visualization | 9 | Four role rooms, three occupied desks each, worker identities, role counts, and the five-person builder queue are legible at normal scale. The reduced-motion capture preserves the same state information. At 125%, some scene role/name labels are abbreviated or wrap, so the score is below 10. |
| Visual consistency | 9 | Header, cards, modal surfaces, tabs, warm theme, and status treatments remain coherent across composer, office, Work, approval, disconnect, and recovery. The duplicated invalid-project explanation is a small consistency/content defect. |

**Total: 89/100 (8.9/10 average).** The target of 90/100 with no domain below 8 is not met. No rounding is applied.

## Remaining visible defects

1. **Enlarged office labels lose readability.** In `crates/desktop/src/office/mod.rs`, the scene-painted role/count labels and person labels do not adapt cleanly to the 125% capture: “Building 3/3 · 5 waiting” wraps, and Planner/Reviewer names are ellipsized. Preserve the readable role and person identity at the enlarged setting, for example by using a larger scene layout or moving full identity to a nearby readable label.
2. **Invalid repository guidance is duplicated.** `1280-800-invalid-project.png` repeats “This folder is not a Git repository.” under the project field and in the footer. Keep one actionable inline explanation.
3. **Approval path details are visually dense.** The exact requested action and role permissions are visible in `1280-800-approval.png`, but the long execution path wraps into a large block. Consider making the path copyable/collapsible while keeping the action and permission summary prominent.

The title truncation in task cards remains visible, but the second line retains owner/role and state; it is lower severity than the three items above. The composer shows the essential controls in these captures, and the approval queue no longer occupies a permanent 180 px band.

## Evidence and limits

Relevant implementation paths inspected: [`task_workspace.rs`](/Users/moose/.t3/worktrees/DeskBound/t3-8a2318e8-bee0bb1fe5d1f01c/crates/desktop/src/ui/task_workspace.rs), [`task_composer.rs`](/Users/moose/.t3/worktrees/DeskBound/t3-8a2318e8-bee0bb1fe5d1f01c/crates/desktop/src/ui/task_composer.rs), [`attention.rs`](/Users/moose/.t3/worktrees/DeskBound/t3-8a2318e8-bee0bb1fe5d1f01c/crates/desktop/src/ui/attention.rs), [`office/mod.rs`](/Users/moose/.t3/worktrees/DeskBound/t3-8a2318e8-bee0bb1fe5d1f01c/crates/desktop/src/office/mod.rs), [`inspector.rs`](/Users/moose/.t3/worktrees/DeskBound/t3-8a2318e8-bee0bb1fe5d1f01c/crates/desktop/src/ui/inspector.rs), and [`office_view.rs`](/Users/moose/.t3/worktrees/DeskBound/t3-8a2318e8-bee0bb1fe5d1f01c/crates/desktop/src/office_view.rs). The prior `experience-visual-review.md` recorded 82/100; this recheck raises the score by seven points based on the new screenshots and still does not meet the plan threshold.

This is a screenshot-model review only. It does not establish keyboard focus/navigation, mouse/input behavior, reduced-motion behavior beyond the captured static appearance, task timing, approval resolution, safe recovery, five-user comprehension, or real-provider compatibility. The report scope explicitly excludes provider execution and UI input automation. A configured Codex model is visible in the returning-task capture, but there is no general model-catalog discovery proof. No service, test, or performance workload was run for this reassessment.
