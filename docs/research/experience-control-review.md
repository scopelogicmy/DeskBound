# Experience control recheck, 2026-11-26

Rechecked the corrected primary checkout at `/Users/moose/Desktop/Productivity/DeskBound`, source revision `3c2888e6210cea29c45add78e137009a2d932da1`. The required product plan was read before the check. The primary release build completed successfully; its log is `artifacts/experience-control-geometry-build.log` (56.52 seconds). Native captures were made with:

```sh
python3 scripts/check_experience.py --bin-dir target/release --output artifacts/experience-corrected-controls-native
```

The runner reported `passed: true`. It captured twelve native-window PNGs with a real service fixture and no provider execution or UI input automation. Desktop SHA-256: `82bec13d1b1104510e80dbdd318c6d9614cb31cc4878b9cc47f5e115f28d6fd5`. Service SHA-256: `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`.

## Findings

The clipping recheck passes for the Browse row: in first-run and new-task captures the project field and Browse button both fit within the composer, have matching outer heights, and retain visible horizontal and vertical padding. The project field ends before the button with a visible gap. The first-run sidebar shows Tasks first, then the expanded four-profile group, then History; profile rows fit within the sidebar. In Work, the conversation search field and Search conversation button align at the same outer height. These are screenshot observations; the images do not prove input or scrolling behavior.

The enlarged office capture still has a visible layout defect: at 125% UI scale, role/person labels crowd and clip against the lower edges of the role rooms. This repeats the enlarged-label concern recorded in `experience-visual-recheck.md`. It is sufficient to stop the release sequence before packaging and the resource soak. No 9/10 score or acceptance claim is made.

Other visible limitations retained from the previous review: the invalid-repository guidance is duplicated; the approval action path becomes a dense wrapped block; and long project paths are visually truncated in the single-line field. The first two are visible in the invalid-project and approval PNGs. Native scrolling, keyboard/mouse input, and editability of clipped path text were not exercised.

## Capture evidence

All twelve PNGs below were opened and inspected. SHA-256 values are included so the reviewed files can be identified exactly.

| Capture | SHA-256 |
| --- | --- |
| `1280-800-first-run.png` | `48169d762feef01d5a56123804b3a677529efe4246500280c667700a2e28f546` |
| `1280-800-returning-task.png` | `97a574ec3b0096ca933402b22e2da74527d74d73ed847808f0367008c3758eed` |
| `1280-800-invalid-project.png` | `7fb805f803dc7cd9fe1457567b131d61f3d22c7f8294db7eea11f6f7508a4c7a` |
| `1280-800-new-task.png` | `efaa590e966669e3ae75dd3d8c071d415adb742dfe846fe29bde414e9812a0f0` |
| `1024-768-office.png` | `961fcbc5bc703aef553a002a8ab9ed9cdd95d6e5af2adb6fd61b770a33d1a8d4` |
| `1280-800-office.png` | `496267374c4d59e2cc62335f1d252c61dd5f44f9a7e9c3612c64ab8904769e42` |
| `1500-905-office.png` | `2c3f3c99580e14cc87b7147b4d89962d4fb2253e8ef8e08111758666b3bbf03a` |
| `1280-800-enlarged-reduced-motion.png` | `035817f0f3f256c16b06a7c43c79acd9612a83934c81f4346d6cf9ab9a808509` |
| `1280-800-work.png` | `e25ff064ef5f7c28a86f23289e1580d91ffcb70f8a8e6363e844d4506097283a` |
| `1280-800-approval.png` | `b55f06f0b5681acb01502dc9d5ae1690b60592df467f657cc6d1b7592b6019f1` |
| `1280-800-disconnected.png` | `6a9bb55519a79759b8bbd04f955eafce67ad1a4b2473ceef8ef72a1bca89baed` |
| `1280-800-restored.png` | `087a4c754e187c818ff9a6c840329a941239ad5d3ef73f4e94bc13f02d1b6794` |

The fixture metadata records three occupied desks per role, five queued builders, twelve pending approvals, and restored interrupted/queued states. This is scripted fixture evidence, not a usability result, provider compatibility proof, or proof of recovery correctness. No screenshots establish native scrolling or input responsiveness. The previous 30-minute resource attempt remains interrupted and uncompleted; it is not counted. The requested 10-minute post-seed soak was not started because the enlarged-label defect blocks this sequence.
