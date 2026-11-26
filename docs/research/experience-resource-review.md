# Wave 3C resource review

## Current release-gate run, 2026-11-27

The final five-minute resource command completed against the already-built release binaries in the primary checkout (`/Users/moose/Desktop/Productivity/DeskBound`). Raw output: `artifacts/experience-resources-final-chat-5min.json`. The binary SHA-256 values match both the refreshed package report (`artifacts/experience-package.json`) and the native chat-header capture report (`artifacts/experience-chat-header-native/report.json`), whose capture run passed:

- Desktop: `bcbe281885b13fd531223a5013516bf58e91a316816f2620edcc82d6de4d4f55`
- Service: `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`

Command:

```sh
python3 scripts/check_experience_resources.py --bin-dir target/release --seconds 300 --messages 10000 --interval 0.5 --output artifacts/experience-resources-final-chat-5min.json
```

The run reports `release_acceptance: true`, no release-gate reasons, and no mixed-workload failures. It took 420.134 seconds wall time and sampled for 419.504 seconds (840 paired samples at 0.5-second intervals). The 10,000-message seed completed at 6.108 seconds; 413.396 seconds of paired sampling followed seed completion, exceeding the requested five-minute post-seed interval. The service retained 20,015 messages after seeding and 20,833 after the mixed workload. The run recorded 415 history queries and 416 scripted fixture messages.

| Measurement | Result |
| --- | ---: |
| Combined paired desktop + service RSS peak | 154,763,264 bytes |
| Hard cap | 200,000,000 bytes |
| Desktop individual sampled peak | 144,769,024 bytes |
| Service individual sampled peak | 9,994,240 bytes |
| Sum of individual peaks | 154,763,264 bytes |
| Post-warmup peak growth indicator | 17,006,592 bytes |
| Retained messages after seed / after soak | 20,015 / 20,833 |
| Mixed history queries / fixture messages | 415 / 416 |
| Actual file/process verifications | 7 passed; each exit 0 |
| External process peak RSS | 14,843,904 bytes, reported separately |
| Attribution gaps | 0 reported |
| GPU bytes attributed / subtracted | unavailable / 0 |

Each of the seven verifications wrote and read `resource-verification.txt` in the assigned temporary worktree, exited 0, emitted 1,048,577 bytes, and returned a 65,536-byte output page. Every created-file SHA-256 was `20b151ed2a35d968b8d29966d36d75171bd2620cbb8c52688035f83faea22fc`. Scheduler fixtures occupied 12 simulated slots (three per role) and kept five builder tasks queued. The workload used zero provider model turns. Owned desktop, service, sampler, and workload stopped successfully; temporary benchmark data is handled by the script's disposable temporary directory.

## Interpretation and limits

The sampled paired RSS peak passed the 200,000,000-byte app-process cap. External tool/workload processes are reported separately and excluded from that cap. GPU allocations are unavailable as a separate measurement; no GPU bytes were subtracted. On macOS unified memory, GPU/driver allocations attributed by the OS may still appear in process RSS. The post-warmup growth value is a sampled peak-minus-warmup-median indicator, not a leak diagnosis. Sampling can miss between-interval spikes, shared pages may be double-counted, process startup before the first paired sample is excluded, and brief or reparented descendants can escape attribution.

RPC timings are RPC latency, not native input or UI latency. This soak uses scripted fixtures, not real provider turns, and proves neither real-provider compatibility nor native input responsiveness or five-user usability. The native capture report proves the same packaged binary hashes were used for the passing capture, but it includes no UI input automation. Packaging remains unsigned and unnotarized as recorded in the package report.

The first requested resource attempt remains preserved at `artifacts/experience-resources-pinned-chat-5min.json`; it failed during metadata verification before sampling because a 65,536-byte page reported `total_bytes: 0`. It is a failed diagnostic, not a measurement. The prior successful retry and earlier runs below are historical and are not current-binary results.

## Previous release-gate run (historical)

The preceding run used source revision `35faff677c5026a7ef45c360f81c7f376d1a0dba`, before the current source revision. It recorded 419.509 seconds total, including 413.025 seconds after seed completion, with 840 paired samples. The database held 20,015 messages after seeding and 20,827 after the mixed workload.

| Measurement | Result |
| --- | ---: |
| Combined paired desktop + service RSS peak | 150,044,672 bytes |
| Hard cap | 200,000,000 bytes |
| Desktop individual sampled peak | 141,164,544 bytes |
| Service individual sampled peak | 9,961,472 bytes |
| Sum of individual peaks (not paired) | 151,126,016 bytes |
| Post-warmup peak growth indicator | 5,062,656 bytes |
| Retained messages after seed / after soak | 20,015 / 20,827 |
| Mixed history queries / fixture messages | 413 / 413 |
| Actual file/process verifications | 7 passed; each exit 0 |
| External process peak RSS | 14,745,600 bytes, reported separately |
| Attribution gaps | 0 reported |
| GPU bytes attributed / subtracted | unavailable / 0 |

The previous run's desktop and service hashes were `5f0a4b55559f1b797190d2c43207400fcea43638fb165c31123c834d53a61e1b` and `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`.

## Earlier 10-minute run (historical)

The 10-minute run used source revision `079575d76df32195ae35b757c87bcc791f1eb3f4`, before the integrated chat redesign. It is not a measurement of the current source revision.

Command:

```sh
python3 scripts/check_experience_resources.py --bin-dir target/release --seconds 600 --messages 10000 --interval 0.5 --output artifacts/experience-resources-10min.json
```

It reported `release_acceptance: true` and no gate reasons. It recorded 1,440 paired samples over 719.505 seconds, including 703.254 seconds after the 10,000-message seed completed; wall time was 720.856 seconds. Retained history was 20,033 messages after seeding and 21,421 after the mixed workload.

| Measurement | Result |
| --- | ---: |
| Combined paired desktop + service RSS peak | 146,112,512 bytes |
| Hard cap | 200,000,000 bytes |
| Desktop individual sampled peak | 139,067,392 bytes |
| Service individual sampled peak | 9,650,176 bytes |
| Sum of individual peaks (not paired) | 148,717,568 bytes |
| Post-warmup peak growth indicator | 868,352 bytes |
| Mixed history queries / fixture messages | 709 / 710 |
| Actual file/process verifications | 12 passed; each exit 0 |
| External process peak RSS | 15,613,952 bytes, reported separately |
| Attribution gaps | 0 reported |
| GPU bytes attributed / subtracted | unavailable / 0 |

The earlier run's desktop and service hashes were `e612a398630b0c14a9a390f8101cababd86663601e7312f2fb01e636ca6b87b2` and `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`. Its prior 30-minute run was interrupted and remains uncompleted; the earlier 10-second smoke was historical only.
