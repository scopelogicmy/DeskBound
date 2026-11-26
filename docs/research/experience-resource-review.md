# Wave3C resource review

The harness measures the owned DeskBound desktop and service release binaries against the 200,000,000-byte combined sampled RSS limit. It uses a disposable Git fixture, temporary service data and credentials, authenticated RPC, and the paired RSS/external-process sampler. It terminates only the desktop and service processes it starts.

## Reproduction

The short smoke validates harness behavior only and never passes release acceptance:

```sh
python3 scripts/check_experience_resources.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --seconds 10 --messages 100 --smoke
```

Run the release measurement after native UI refinements are frozen and other verification has stopped:

```sh
python3 scripts/check_experience_resources.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --seconds 1800 --messages 10000 --interval 0.5 --output artifacts/experience-resources.json
```

The runner starts the service and desktop, then starts the paired sampler before tool verification and history seeding. It records paired RSS during desktop initialization, tool activity, history seeding, and the mixed workload. For a 10,000-message load, it reserves up to 50 seconds of additional sampling for the serialized RPC seeding phase. Warmup growth is reported as the post-warmup sampled peak minus the median from the first three seconds; this is a growth indicator, not a leak diagnosis.

The fixture creates 12 scheduler-assigned simulated execution slots: three each for planner, builder, reviewer, and tester, including the initial tester. It also creates five queued builders and verifies actual role occupancy and queue counts through service snapshots. These assignments make no provider model turns and do not use native approval paths. The main thread seeds labeled `SCRIPTED RESOURCE FIXTURE` history through authenticated RPC while a background worker continues bounded history queries and fixture messages.

The service runs a deterministic verification that creates and reads a file in the assigned worktree, remains alive for about two seconds, and emits over 1 MiB. The runner checks the created file's SHA-256 and reads exactly one 64 KiB output page. During a longer soak it repeats verification about once per minute. The runner enforces a 10,000-message maximum, a five-task builder queue, 64 KiB output pages, bounded RPC timeouts, and cleanup of the sampler, workload thread, verification processes, and owned app processes on errors.

The sampler records paired desktop and service RSS every 0.5 seconds by default, per-process peaks, external descendants and their sampled peak RSS, attribution gaps, binary SHA-256 identities, and sampling limitations. External descendants are separately reported and excluded from the combined app RSS gate. GPU allocations cannot be separately measured; no GPU bytes are subtracted.

## Results

Release measurement status: **not run**. Only the requested short smoke was run; the smoke is harness evidence, not release acceptance.

- Smoke duration: 10.110 seconds elapsed; 20 paired samples spanning 9.501 sampled seconds at 0.5-second intervals.
- Paired sampled RSS peak: 131,956,736 bytes against the 200,000,000-byte limit.
- Post-warmup sampled peak change: -2,473,984 bytes from the first-three-second median baseline (129,630,208 bytes).
- Retained messages for the initial tester: 221 after sampling; 100 were requested through the seed RPC loop.
- Scheduler counts: 12 running simulated slots (3 per role), 5 queued builders, and zero provider model turns.
- Mixed workload: 10 history queries and 10 fixture messages; no workload failures.
- Service verification: two successful runs, each exit 0 with 1,048,577 total output bytes and a 65,536-byte page. Created-file SHA-256: `20b151ed2a35d9688b9d29966d36d75171bd2620cbb8c52688035f83faea22fc`.
- External workload: one observed descendant, peaking at 14,712,832 sampled bytes, reported separately from the app RSS total.
- Binary SHA-256: desktop `fe1a4284866d466aa98cfa00e649c2bf02d4cad3b3f2ce92b75ed4d173fd6d4c`; service `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`.
- Cleanup: owned desktop, service, sampler, and workload thread all stopped.
- Release acceptance: **false**; no release gate was requested by the smoke run.

The release gate is a request until all evidence passes: paired sampled RSS within budget, actual sampled duration meeting the request, retained message count meeting the request, expected scheduler occupancy, and no workload or harness errors. A short smoke can never set release acceptance true.

The paired measurement does not cover process initialization before the first paired sample. Sampled peaks can miss spikes between samples, and summing RSS can double-count shared pages. External provider, tool, and workload processes are reported separately and excluded from the app RSS gate; short-lived or reparented processes may escape attribution. macOS unified-memory and GPU accounting remains approximate, and GPU bytes are not subtracted. RPC latency is RPC latency only, not native input or UI latency. Native UI latency, the five-user study, and real-provider compatibility remain unverified. Scripted fixtures do not establish compatibility with a real provider.
