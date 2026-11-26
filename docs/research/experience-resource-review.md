# Wave3C resource review

This harness is prepared for build `afa1efc`. It uses only the owned service and desktop release binaries, a disposable Git fixture, temporary service data and token, authenticated RPC, and the existing paired RSS/external-process sampler. It removes its temporary directory and terminates only the desktop and service processes it starts.

## Reproduction

The short smoke check validates harness setup only. It is not release acceptance:

```sh
python3 scripts/check_experience_resources.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --seconds 10 --messages 100 --smoke
```

Run the release measurement after other native and workflow verification has stopped:

```sh
python3 scripts/check_experience_resources.py --bin-dir /Users/moose/Desktop/Productivity/DeskBound/target/release --seconds 1800 --messages 10000 --interval 0.5 --output artifacts/experience-resources.json
```

The runner creates a disposable Git repository and a tester task, then asks the service to run a verification command at the task’s recorded immutable Git HEAD. The command creates and reads a real file in its assigned worktree and emits at least one 64 KiB output page, which is read back through the service. The runner seeds recorded conversation history through authenticated `SendMessage` RPC. Every seed and streaming fixture is explicitly labeled `SCRIPTED RESOURCE FIXTURE`; none is represented as provider output. The desktop starts with `--work --select-task`. During sampling, one background workload alternates paged history queries with additional scripted messages.

The sampler records paired desktop and service RSS every 0.5 seconds, sampled peak and per-process peaks, external descendants, attribution gaps, binary SHA-256 identities, and the external workload peak. Its resident-memory gate is 200,000,000 bytes combined. External service children remain separately reported and excluded from the combined app RSS gate. GPU allocation accounting is unavailable; no GPU bytes are subtracted.

## Results

Release measurement status: **not run**. Only the explicitly short smoke path is authorized before other verification finishes. The smoke run is harness evidence, not release acceptance:

- Smoke paired RSS peak: 139,116,544 bytes over 20 samples (9.502 sampled seconds)
- Scripted messages retained in SQLite: 201 before and 223 after the sample window
- Actual verification: exit 0 at candidate `bd8674550644577f48fec2c829ab4f23f9514cb0`; created/read a file and returned a 65,536-byte output page
- Owned desktop/service process cleanup: both stopped
- Smoke target binary SHA-256: desktop `15a097e5872d61904697b67f0cd4002d720c0dc066cb236ad4d9b4f2abf1f893`; service `f60c7ebee5321e8756049c2ea2f082a2747d1e47d9155d068a77c9d4671e8458`. These are smoke targets, not confirmed as build `afa1efc`.

Populate the release section below from the JSON emitted by the 30-minute command; do not report a scripted fixture as real-provider compatibility evidence.

- Build SHA: `afa1efc` (requested target; binary hashes are captured by the run)
- Actual sampled duration, sample count, interval: pending
- Retained scripted message count before measurement: pending
- Paired sampled peak / 200,000,000-byte limit: pending
- Sampled peak growth: pending
- External descendants and peak sampled RSS: pending
- Actual verification candidate revision, exit, file hash, and 64 KiB output page: pending
- Failures, sampling gaps, and cleanup status: pending

RPC latency may be derived from the recorded fixture RPC samples. It is RPC latency only, never native input or UI latency. Native UI latency and the five-user study remain unverified. The run does not prove real-provider compatibility. GPU allocation accounting remains unavailable.
