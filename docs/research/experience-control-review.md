# Experience control recheck, 2026-11-26

Rechecked primary checkout `/Users/moose/Desktop/Productivity/DeskBound` at source revision `079575d76df32195ae35b757c87bcc791f1eb3f4`. Read `AGENTS.md` and `docs/superpowers/plans/2026-11-16-agent-office.md` before running the checks. No product source files were changed for this review.

## Current capture

Command:

```sh
python3 scripts/check_experience.py --bin-dir target/release --output artifacts/experience-room-padding-native
```

The runner reported `passed: true`, with twelve native-window captures, fixture scheduling of three occupied desks per role, five queued builders, twelve approvals, and restored interrupted/queued states. Desktop SHA-256: `e612a398630b0c14a9a390f8101cababd86663601e7312f2fb01e636ca6b87b2`. Service SHA-256: `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`.

I inspected all twelve PNGs in `artifacts/experience-room-padding-native`. At 1024×768, 1280×800, and 1500×905, the Planner, Builder, Reviewer, and Tester names are visible inside the extended room backgrounds. The 1500×905 screen shows all five queued builders standing in the aisle below the Builder room; the waiting count is readable, but the aisle is crowded and the queue overlaps the lower room boundary visually. At 125% UI scale, `1280-800-enlarged-reduced-motion.png` is entirely black in the captured image (2784×1888); that image cannot establish whether labels or footer spacing render correctly. The native capture runner passes, but this makes the enlarged state visually unverified.

The first-run and returning-task screens show project path text truncated in the single-line field. The invalid-project screen displays its repository error once. The approval view shows a long requested action wrapped in its code block but still readable. The conversation search control and button align; the screenshot alone does not verify their interaction. The disconnected and restored screens display the expected connection and interrupted-task states.

## Capture hashes

| Capture | SHA-256 |
| --- | --- |
| `1280-800-first-run.png` | `26955b2ab01af32643016505bfa1170482821a12f8fabdf0d1c0d6a096320f72` |
| `1280-800-returning-task.png` | `050e6d1c1c57f10993316517beace70be4e84e248ea184fe3ef82af54a6d70e8` |
| `1280-800-invalid-project.png` | `57dfa6217cf4f572e50f321fc3e9bea7b433cdec3ba1d37241e53d9c5bd17d4a` |
| `1280-800-new-task.png` | `5d5ddf316aa8e05b8872488414b555caaa1ac583ff1b65fa948593f1a9891750` |
| `1024-768-office.png` | `ec01bb2f6d5fc8082e25902a39c7d0065d9f0c15dd144cd6c4b813255fd70d29` |
| `1280-800-office.png` | `a073b237ad014cb7edbb23f012aafbd5fdd5618a68cc0cd6438ae7c2a28e8309` |
| `1500-905-office.png` | `00e4ab87ee696f25f634ef6184ff7fd4bf6efc6d7c01914ab05cbe941c03e77a` |
| `1280-800-enlarged-reduced-motion.png` | `9933ccc8d6c18b7b402932d8c03e574e95251b1b76bdbfe46f56efa880ff77a2` |
| `1280-800-work.png` | `e25ff064ef5f7c28a86f23289e1580d91ffcb70f8a8e6363e844d4506097283a` |
| `1280-800-approval.png` | `b83add90a386fed96be5e3c0fcc9ec48b8e758fb437d7498399ad1cddbee8637` |
| `1280-800-disconnected.png` | `6a9bb55519a79759b8bbd04f955eafce67ad1a4b2473ceef8ef72a1bca89baed` |
| `1280-800-restored.png` | `087a4c754e187c818ff9a6c840329a941239ad5d3ef73f4e94bc13f02d1b6794` |

## Limits

These are scripted fixture states and native screenshots, not a usability study or provider compatibility check. No mouse/keyboard input, actual scrolling, editability of truncated paths, or real provider execution was tested. The prior reports' concerns about duplicated invalid-repository guidance and the 125% label/footer collision are superseded for the normal-scale captures where applicable; the 125% frame is black and cannot resolve that issue. Queue layout remains crowded. Do not assign a visual score from these captures.
