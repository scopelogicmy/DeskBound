# Wave 3C resource review

## Current release-gate run, 2026-11-26

Primary checkout: `/Users/moose/Desktop/Productivity/DeskBound`, source revision `079575d76df32195ae35b757c87bcc791f1eb3f4`.

Cargo check and release build completed before measurement:

- `cargo check -p deskbound-desktop` — passed in 1.51 seconds; log `artifacts/experience-room-padding-check.log`.
- `cargo build --release -p deskbound-desktop` — passed in 47.31 seconds; log `artifacts/experience-room-padding-build.log`.

The packaged app was refreshed from those binaries:

```sh
python3 scripts/package_macos.py --no-build --force --output artifacts/DeskBound-experience.app --report artifacts/experience-package.json
```

The package report records executable desktop and service binaries with SHA-256 values `e612a398630b0c14a9a390f8101cababd86663601e7312f2fb01e636ca6b87b2` and `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`. Packaging succeeded; no Developer ID signature or notarization was performed. The package report notes that bundle code-signature verification fails and Gatekeeper distribution checks would reject this unsigned bundle.

Resource command:

```sh
python3 scripts/check_experience_resources.py --bin-dir target/release --seconds 600 --messages 10000 --interval 0.5 --output artifacts/experience-resources-10min.json
```

The runner reports `release_acceptance: true` and no gate reasons. It recorded 1,440 paired samples spanning 719.505 seconds, including 703.254 sampled seconds after the 10,000-message seed completed. Actual elapsed runtime was 720.856 seconds. The database held 20,033 messages after seeding and 21,421 after the mixed workload, exceeding the 10,000-message minimum. The sampled retained page contained 80 messages at the end-of-sampling query; full retained count comes from the database count.

| Measurement | Result |
| --- | ---: |
| Combined paired desktop + service RSS peak | 146,112,512 bytes |
| Hard cap | 200,000,000 bytes |
| Desktop individual sampled peak | 139,067,392 bytes |
| Service individual sampled peak | 9,650,176 bytes |
| Sum of individual peaks (not paired) | 148,717,568 bytes |
| Post-warmup peak growth indicator | 868,352 bytes |
| Retained messages after seed / after soak | 20,033 / 21,421 |
| Mixed history queries / fixture messages | 709 / 710 |
| Actual file/process verifications | 12 passed; each exit 0 |
| External process peak RSS | 15,613,952 bytes, reported separately |
| Attribution gaps | 0 reported |
| GPU bytes attributed / subtracted | unavailable / 0 |

The 12 service verification runs created and read `resource-verification.txt` in the assigned worktree, exited 0, emitted 1,048,577 bytes each, and returned one 65,536-byte output page each. Created-file SHA-256: `20b151ed2a35d968b8d29966d36d75171bd2620cbb8c52688035f83faea22fc`. Scheduler fixture state remained 12 active simulated execution slots (three per role) and five queued builders. The run made zero provider model turns. Mixed-workload and sampler failures were empty. Cleanup confirms the owned desktop, service, sampler, and workload thread stopped.

Binary SHA-256 values match the capture/package above: desktop `e612a398630b0c14a9a390f8101cababd86663601e7312f2fb01e636ca6b87b2`; service `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`.

## Interpretation and limits

The paired sampled RSS peak passed the 200,000,000-byte cap. The post-warmup growth figure is a sampled peak-minus-baseline indicator, not a leak diagnosis. External provider/tool/workload processes are reported separately and excluded from the app-process cap. GPU allocations are unattributed; no GPU bytes are subtracted. Sampling can miss spikes between intervals, paired RSS sums may double-count shared pages, and startup before the first paired sample is excluded. Some short-lived or reparented descendants may escape attribution. RPC timings are RPC latency, not native input or UI latency.

The soak uses scripted resource fixtures, not real provider turns, and establishes no real-provider compatibility, native input responsiveness, or five-user usability result. Its memory gate passes independently of the visual review: the 125% native capture in `experience-room-padding-native` is black, so that visual state remains unverified; normal office screenshots show a crowded five-person queue aisle. Do not interpret this resource pass as visual acceptance.

The earlier interrupted 30-minute run remains uncompleted and is not counted. The previous 10-second smoke remains historical only.
