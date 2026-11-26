# Wave 3C resource review

## Current release-gate run, 2026-11-26

Primary checkout: `/Users/moose/Desktop/Productivity/DeskBound`, source revision `3be6db955d5d70aec487d79d3632cac716e95f3f`.

Release build completed before capture and measurement:

```sh
cargo build --release -p deskbound-desktop
```

The package was refreshed from those release binaries:

```sh
python3 scripts/package_macos.py --no-build --force --output artifacts/DeskBound-experience.app --report artifacts/experience-package.json
```

Packaging succeeded. The app bundle was not Developer ID signed or notarized; bundle signature verification fails. The package report records this limitation.

The first requested resource run stopped before sampling because a verification response returned a 65,536-byte page while its `total_bytes` field was 0. Its report, `artifacts/experience-resources-pinned-chat-5min.json`, records `release_acceptance: false`, the failure, and successful cleanup. It is retained as a failed diagnostic, not a measurement.

The same command was repeated to obtain a complete run:

```sh
python3 scripts/check_experience_resources.py --bin-dir target/release --seconds 300 --messages 10000 --interval 0.5 --output artifacts/experience-resources-pinned-chat-5min-retry.json
```

The retry reports `release_acceptance: true` with no gate reasons. It sampled 420.189 seconds total, including 410.603 seconds after the 10,000-message seed completed at 8.907 seconds. The run took 420.189 seconds wall time. It recorded 840 paired samples and retained 20,019 messages after seeding and 20,827 after the mixed workload.

| Measurement | Result |
| --- | ---: |
| Combined paired desktop + service RSS peak | 147,898,368 bytes |
| Hard cap | 200,000,000 bytes |
| Desktop individual sampled peak | 138,936,320 bytes |
| Service individual sampled peak | 9,715,712 bytes |
| Sum of individual peaks (not paired) | 148,652,032 bytes |
| Post-warmup peak growth indicator | 8,994,816 bytes |
| Retained messages after seed / after soak | 20,019 / 20,827 |
| Mixed history queries / fixture messages | 413 / 413 |
| Actual file/process verifications | 7 passed; each exit 0 |
| External process peak RSS | 14,909,440 bytes, reported separately |
| Attribution gaps | 0 reported |
| GPU bytes attributed / subtracted | unavailable / 0 |

Each verification created and read `resource-verification.txt` in the assigned worktree, exited 0, emitted 1,048,577 bytes, and returned a 65,536-byte output page. Created-file SHA-256: `20b151ed2a35d968b8d29966d36d75171bd2620cbb8c52688035f83faea22fc`. Scheduler fixture state was 12 active simulated slots (three per role) and five queued builders. The run made zero provider model turns. Mixed-workload and sampler failures were empty. Cleanup confirms the owned desktop, service, sampler, and workload stopped.

Binary SHA-256 values, also recorded in the package report, are desktop `665b06312a6c8de7dd425e534354658044ce59cb04dadbfe2947b9cbd7f4df51` and service `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`.

## Interpretation and limits

The paired sampled RSS peak passed the 200,000,000-byte cap. The post-warmup growth figure is a sampled peak-minus-baseline indicator, not a leak diagnosis. External provider, tool, and workload processes are reported separately and excluded from the app-process cap. GPU allocations are unattributed; no GPU bytes are subtracted. Sampling can miss spikes between intervals, paired RSS sums may double-count shared pages, and startup before the first paired sample is excluded. Some short-lived or reparented descendants may escape attribution. RPC timings are RPC latency, not native input or UI latency.

The soak uses scripted fixtures, not real provider turns, and establishes no real-provider compatibility, native input responsiveness, or five-user usability result. Resource acceptance is independent of the visual review in [experience-chat-review.md](experience-chat-review.md): the 125% work capture still clips the reply composer.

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
