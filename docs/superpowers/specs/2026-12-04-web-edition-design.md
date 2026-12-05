# DeskBound web edition design

Status: draft for review, 2026-12-04. Requirements source for the web edition. The native plan in [2026-11-16-agent-office.md](../plans/2026-11-16-agent-office.md) remains the source for the desktop edition, which is kept.

## Goal

Run DeskBound as a self-hosted web application alongside the native desktop: a Next.js interface in the browser, the existing Rust service in a container, settings and history in an external PostgreSQL database, secrets encrypted at rest, files on server storage or Alibaba Cloud OSS, and agents that can run on any supported coding runtime with any compatible model provider. A non-engineer should be able to follow what the agent team is doing and make the decisions asked of them without learning Git vocabulary.

## Decisions recorded

| Topic | Decision |
|---|---|
| Native desktop | Kept. Both editions share the service and protocol. |
| Files, images, video | Stored on the server's disk or in OSS (a setting), private, with metadata in PostgreSQL. |
| Providers | Any runtime with any compatible model endpoint, configured in the database. |
| Hosting | Alibaba Cloud, Malaysia (Kuala Lumpur, `ap-southeast-3`). |
| Redis | Not in this phase. |

## Non-goals

- Multi-tenant SaaS. One deployment serves one team on one trusted host.
- Horizontal scaling of the coordinating service. It stays single-instance; agent execution scales out through runners instead (see [Scaling agents](#scaling-agents)).
- Replacing the Rust service, the protocol, or the MCP server.
- Video transcoding or media editing.
- Redis in code. See [Redis](#redis).

## Architecture

```
browser ──HTTPS── reverse proxy ──┬── web (Next.js, Node)
   │                              │        │ server-side RPC with service credential
   │                              └── /ws ─┴── service (deskbound-service, Rust)
   │                                             │              │             │
   └──presigned PUT/GET── Alibaba OSS ◄──────────┘   external PostgreSQL   volume /data
                                                                         (repositories, worktrees,
                                                                          runtime homes)

native desktop (Bevy) ── loopback RPC/WS ── deskbound-service ── SQLite (unchanged)
```

Boundaries carried over from `AGENTS.md`:

- The service, the native desktop, and the web app depend only on the protocol, never on each other's internals.
- The web app is a new consumer of the existing JSON protocol (`/rpc`, `/ws`). It never touches the database or OSS credentials.
- The service is the only process that runs Git, verification commands, and provider runtimes, and the only writer to the database and file storage.

## Configuration

Web edition `.env` contains exactly two values:

| Variable | Purpose |
|---|---|
| `DATABASE_URL` | PostgreSQL connection string, `sslmode=require` outside local development |
| `DESKBOUND_ENCRYPTION_KEY` | 32 random bytes, base64. Master key for secret fields |

Everything else is stored in the database and edited through the UI: runtimes, model endpoints, agent profiles, MCP server definitions, storage settings (server disk or OSS), repositories, users, and UI preferences.

`DESKBOUND_TOKEN` is removed from the web edition. The service's internal admin credential is generated on first start and stored encrypted in the database. Ports and the data directory use fixed container defaults (`/data`, service port `4379`, web port `3000`).

The native desktop keeps its current configuration: private application data outside the checkout, a `0600` token, and SQLite.

## Persistence

The service currently uses SQLite through `rusqlite` in eleven modules, with a dedicated blocking worker (`persistence/worker.rs`) and hand-written migrations (`persistence/migrations.rs`). Because the native desktop is kept, the service supports both backends.

1. Introduce one connection-level storage interface inside the service, `persistence::Database`, with SQLite and PostgreSQL arms. Modules keep their SQL but call only `Database`; they never name a backend, and the few dialect-specific statements branch on the connection's dialect. New tables for settings, secrets, users, sessions, and objects use the same interface. (A domain-level interface was considered and deferred: SQL spans 87 call sites in eight modules, and rewriting them all in one phase adds risk without changing behavior.)
2. SQLite implementation: the current code moved behind the interface. Used by the native desktop.
3. PostgreSQL implementation with `tokio-postgres` and a small pool. Keep the single-writer discipline: one write connection owned by the persistence worker, a pool for reads. Used by the web edition.
4. The backend is chosen at startup: `DATABASE_URL` present selects PostgreSQL; otherwise `--data-dir` selects SQLite.
5. Migrations are kept as two numbered sets with identical logical schema and a shared contract test that runs the acceptance journeys against both.
6. The instance lock is `fs2` for SQLite (unchanged) and a PostgreSQL session advisory lock (`pg_try_advisory_lock`) for PostgreSQL. A second service against the same database fails startup with the existing occupied-instance signal.

Worktrees, repositories, and runtime homes stay on disk. The database never stores working-tree content.

## Secrets

- Application-level envelope encryption: AES-256-GCM, random 96-bit nonce per value, stored as `(key_version, nonce, ciphertext)`. The key never leaves the service process and is never sent to the database.
- Only secret fields are encrypted: provider API keys and auth files, OSS access keys, MCP tokens and environment values, the service admin credential, the session signing key. Non-secret settings stay as plain JSON (`jsonb` in PostgreSQL) so they remain queryable.
- Secrets are write-only through the protocol: the UI can set or replace a secret and sees only `configured`, a last-four hint, and the update time.
- Rotation: a new key becomes version N+1; a service command re-encrypts all rows; the old key is then removed. Losing the key makes secrets unrecoverable by design, and the UI and README say so.
- Native desktop: the same encrypted fields in SQLite, with the key in a `0600` file in the private application data directory, matching the existing token. This protects against copied databases, not against a compromised user account; OS keychain storage is a later improvement.

## Providers and models

### Current state

`AgentConfiguration` has `runtime: RuntimeKind` (`Simulated`, `Codex`) and a free-text `model`. The only real adapter launches `codex app-server` with DeskBound's MCP server injected through `-c` overrides, and it reads credentials from the operator's `CODEX_HOME` or `~/.codex`.

### Design: separate the runtime from the model endpoint

A coding agent needs two things that vary independently:

- A **runtime**: the agent harness that reads and edits files, runs commands, and calls DeskBound's MCP tools. Examples: Codex CLI, Claude Code, Qwen Code.
- A **model endpoint**: who serves the tokens. Examples: OpenAI, Anthropic, DeepSeek, Alibaba Cloud Model Studio (Qwen), any OpenAI-compatible gateway.

Database entities:

| Entity | Fields |
|---|---|
| `runtime` | kind (`codex`, `claude_code`, `qwen_code`, `simulated`), executable path, version detected at startup, supported endpoint protocols |
| `model_endpoint` | display name, protocol (`openai_responses`, `openai_chat`, `anthropic_messages`), base URL, encrypted API key, extra headers (encrypted), enabled |
| `model` | endpoint, model id, display name, capabilities (tools, vision, context window, reasoning effort levels), source (`discovered` or `manual`), last seen |
| `agent_profile` | name, role, runtime, model, instructions, skills, permissions (existing `AgentConfiguration` fields plus `runtime_id` and `model_id`) |

Protocol change: `RuntimeKind` gains `ClaudeCode` and `QwenCode`, and `AgentConfiguration` gains `model_endpoint_id`. Existing profiles migrate to a default endpoint that reproduces today's behavior. This is a protocol contract change and needs owner sign-off.

### Model discovery

No model list is hard-coded. When an endpoint is saved, the service calls its model-list endpoint where one exists (`GET /v1/models` on OpenAI-compatible and Anthropic APIs) and stores the results as `discovered`. Users can add a model id manually when an endpoint has no list or hides models. Capabilities come from the list response where provided and otherwise from the user's entry.

### Compatibility is tested, not assumed

Each runtime adapter declares which endpoint protocols it can drive. The UI only offers compatible runtime/model pairs. Saving a pairing runs a **connection test**: a short real task in a disposable worktree that must call DeskBound's `read_task` MCP tool and edit one file. The pairing is marked verified with the runtime version and date; a runtime upgrade marks it unverified again. A scripted run does not count as verification.

Candidate pairings to verify first (vendor support for these routes changes, so the connection test is the authority):

| Runtime | Endpoint route | Typical models |
|---|---|---|
| Codex CLI | OpenAI (Responses) | OpenAI GPT and Codex models |
| Codex CLI | OpenAI-compatible custom provider (base URL override) | DeepSeek, Qwen via Model Studio |
| Claude Code | Anthropic Messages | Claude Opus, Sonnet, Haiku |
| Claude Code | Anthropic-compatible endpoint (`ANTHROPIC_BASE_URL`) | DeepSeek, Qwen where the vendor offers an Anthropic-compatible API |
| Qwen Code | OpenAI-compatible | Qwen via Model Studio, DeepSeek |

### Launching

At launch the adapter builds a per-task runtime home under `/data/runtime/<task>` (or the desktop's private application data), writes only the selected endpoint's configuration and decrypted credential with `0600` permissions, points the runtime at it (`CODEX_HOME`, `CLAUDE_CONFIG_DIR`, or equivalent environment), injects DeskBound's MCP server and task token, disables the runtime's own subagents so delegation goes through DeskBound's scheduler, and deletes the home when the task ends. The web edition never falls back to the operator's own runtime login. The native desktop keeps that fallback as an option, because a local user may want their existing Codex or Claude login.

Each adapter is one module under `providers/` that implements the same launch, stream, approval, and cancellation interface as the Codex adapter. Adding a runtime does not touch the scheduler or the protocol beyond its `RuntimeKind` value.

### Data residency

Prompts and code leave the deployment region for whichever model endpoint is selected (for example Model Studio's international endpoint, DeepSeek, Anthropic, or OpenAI). The Settings screen shows the endpoint's host next to each model so the team chooses knowingly.

## Object storage

All files, images, and video are stored through one storage interface with two backends, chosen in Settings:

| Backend | Where files live | Good for | Limits |
|---|---|---|---|
| `server` | `/data/objects` on the server's cloud disk | Stage 1–2 (one server), lowest setup, no extra service | Disk must be sized and expanded by hand; uploads and video downloads pass through the server's bandwidth; files are not reachable from remote runners; backups are disk snapshots |
| `oss` | Alibaba Cloud OSS bucket | Stage 3+ (several runners), large or growing video libraries | Needs a bucket and RAM credentials |

Both backends use the same `objects` table, key scheme, size limits, access checks, and short-lived signed links, so the UI and agents do not know which one is active. A service command copies every object from one backend to the other and switches over, so a team can start on server storage and move to OSS when it adds runners or the disk fills.

With the `server` backend, the service itself serves uploads and downloads under `/files/` using the same signed-link rules (time-limited, single object, `Content-Disposition: attachment` for non-media), streams files without loading them into memory, and accepts resumable chunked uploads for video. Thumbnails and video poster frames are not generated on this backend in phase 6; the UI shows a file icon instead.

The rest of this section describes the `oss` backend. DeskBound uses OSS's S3-compatible API so the same code also works with S3 and MinIO.

### Bucket setup

- One private bucket in `ap-southeast-3` with Block Public Access on. No public-read ACL or bucket policy.
- Server-side encryption on (OSS-managed, or KMS if the team wants key control).
- Versioning on, so accidental overwrites and deletes are recoverable.
- CORS allows only the application origin, methods `PUT` and `GET`, for direct browser upload and download.
- A RAM user or role scoped to this bucket and prefix only. Its access key is stored encrypted in the database.
- The service uses the internal endpoint (`oss-ap-southeast-3-internal.aliyuncs.com`) from ECS in the same region, avoiding public traffic charges. Browsers use the public endpoint through presigned URLs.

### Object keys and metadata

- Keys are generated, never user-supplied: `<prefix>/<kind>/<yyyy>/<mm>/<uuid>`. Original file names live only in the database.
- `objects` table: id, key, kind (`attachment`, `image`, `video`, `report`, `diff`, `verification_log`), MIME type, size, SHA-256, original name, uploader, task or thread id, created time, deleted time.

### Upload

1. The browser asks the service for an upload, stating name, size, and type.
2. The service checks the kind's allowlist and size limit (configurable, for example images 20 MB, documents 50 MB, video 2 GB) and returns a presigned `PUT` URL valid for 10 minutes with the content type and length fixed. Files over 100 MB use presigned multipart upload so video can resume after a dropped connection.
3. The browser uploads straight to OSS. File bytes never pass through the web or service containers.
4. The browser confirms; the service checks the object with `HEAD` (size, type), records the SHA-256 the browser computed, and only then attaches it to the message or task. Unconfirmed uploads are removed by lifecycle rule.

Service-generated files (reports, diffs, verification output) are uploaded by the service after a task finishes, with the same key scheme and table.

### Download and preview

- Presigned `GET` URLs valid for 5 minutes, issued per request after an access check.
- Non-media files are served with `Content-Disposition: attachment` so uploaded HTML or SVG can never run on the application origin.
- Images use OSS image processing for thumbnails; videos use OSS video snapshot for a poster frame. Previews come from the OSS domain, not the application domain.

### Agents and files

Agents never receive OSS credentials or URLs. When a task needs an attachment, the service downloads it into the task's worktree under an `attachments/` folder excluded from Git, and lists it in the task context. Images are passed to the model only when the selected model reports vision capability; otherwise the agent gets the file name and a note.

### Lifecycle

- Abort incomplete multipart uploads after 7 days.
- Move verification logs and reports to Infrequent Access after 30 days.
- Deletion in the UI is a soft delete (`deleted_at`); a lifecycle rule removes noncurrent versions after 30 days.
- Retention periods are settings, not constants.

The native desktop keeps files on local disk in this phase; OSS can be enabled for it later through the same settings.

## Authentication and sessions (web edition)

- Users table: email, password hash (Argon2id), role (`owner`, `member`), created time.
- First run: when no owner exists, the web app shows a one-time setup page protected by a setup code printed to the service log at startup. Creating the owner consumes the code.
- Sessions: an HTTP-only, `Secure`, `SameSite=Lax` cookie containing an opaque session id, stored hashed in PostgreSQL with expiry.
- The browser never holds the service credential. Next.js server components and route handlers call `/rpc` with it.
- Live updates: browsers cannot set an `Authorization` header on WebSocket upgrades, and Next.js route handlers cannot proxy WebSockets. The service gains cookie-based session authentication on `/ws` only, validating the cookie against PostgreSQL and mapping the user to a scoped principal. The reverse proxy routes `/ws` straight to the service on the same origin.
- Existing bearer-token auth remains for `/rpc` server-to-server calls, `/mcp` agent calls, and the native desktop.

## Web interface (Next.js)

Stack: Next.js (App Router, TypeScript), server-side data loading through the service RPC, a client WebSocket hook for live snapshots. Protocol types are mirrored in TypeScript in one `protocol.ts` module, checked by a contract test against JSON samples that a new protocol test emits from the Rust types (no such fixtures exist today). A code generator is adopted only if hand mirroring drifts.

| Screen | Replaces (desktop) | Purpose |
|---|---|---|
| Team | office scene, activity | Who is working on what, in plain language |
| Conversation | conversation, task workspace | Chat-style feed per task, composer with file, image, and video attachments |
| Changes | changes | What changed, whether it was tested, add to project |
| Delivery | delivery | Plan approval and multi-step delivery progress |
| Projects | project | Connect and choose repositories on the server |
| Settings | configuration, preferences | Runtimes, model endpoints and models, agent profiles, MCP servers, storage, users |

The office scene is rebuilt as a lightweight 2D canvas on the Team screen, or as a card grid first if the canvas is slow to build. It is decoration over the same data, not a source of state.

### Humane interface principles

1. **Agents are teammates.** Each agent has a name, avatar, and one-line plain-language status ("Luna is fixing a failing test"), derived from task state and the latest message.
2. **Conversation first, detail on demand.** The default view is the feed. Diffs, output pages, IDs, revisions, and raw errors live behind "Details".
3. **Decisions are questions.** Approvals render as cards: "Luna wants to run `cargo test`. Allow?" with Allow / Deny and a short reason.
4. **Empty states and errors say what to do next.** Every empty state names the next action; every error names what happened, whether work was lost, and what to try.
5. **First-run guidance.** Setup → connect a repository → add a model provider (with the connection test) → watch a sample task.
6. **Choosing a model is simple.** Pick a provider and a model from a list grouped by provider, with plain hints ("fast and cheap", "best for hard changes", "can read images") taken from capabilities and user notes. Base URLs and protocols live under Advanced.
7. **Plain wording.** All UI text lives in one message catalog, so wording is reviewed in one place and translations (for example Malay or Simplified Chinese) need no code changes.

| Current desktop wording | Web edition |
|---|---|
| Accept exact candidate | Looks good, use these changes |
| Apply accepted candidate | Add to my project |
| Cancel whole tree / Cancel planner only | Stop everything / Stop planning, keep finished work |
| Evidence: absent | Not tested yet |
| No builder revisions have been integrated yet. | Nobody has finished their part yet. |
| ID · change to create a new identity | (moved under Advanced) |

Accessibility: keyboard navigation for every action, visible focus, WCAG AA contrast, live regions for status changes, no information by color alone, captions or transcripts allowed for uploaded video.

## Memory budget

The 200,000,000-byte rule in `AGENTS.md` stays as written for the native edition. The web edition adds separate budgets because it has different processes. Proposed:

| Edition / process | Budget (resident memory) | Basis |
|---|---|---|
| Native: desktop + service combined | 200 MB, unchanged | Existing hard rule. A one-off reading on 2026-12-04 showed about 135 MB with the simulated team (service about 9 MB, desktop about 126 MB); formal measurement still uses `scripts/measure_combined.py`. |
| Web: service alone | 100 MB under the connected workload | The service is small today; the database pool, OSS client, and encryption add little. A hard ceiling keeps it honest. |
| Web: Next.js server | 256 MB, reported separately | Typical for a Node standalone server; not combined with the service because it is a different runtime. |
| Agent runtimes and toolchains | Reported separately, no budget | Already required by `AGENTS.md`. Each Codex, Claude Code, or Qwen Code process plus builds (for example `cargo`) can use hundreds of MB to several GB. |
| Browser tab | Out of scope | Varies by browser. |

### Server sizing

Models run at the provider, so an agent's memory on the server is its runtime process plus whatever builds and tests it runs. Planning estimates, to be replaced by measurements:

| Part | Typical resident memory | Notes |
|---|---|---|
| Fixed overhead: OS, service, Next.js, proxy | about 0.5–1 GB | Once per server |
| Runtime: Codex CLI | about 50–200 MB | Native binary |
| Runtime: Claude Code or Qwen Code | about 200–500 MB | Node.js based |
| Builds and tests run by the agent | about 0.5–3 GB at peak | Project-dependent; Rust compile/link and Next.js builds are the heaviest. Peaks last only while building |

A light agent (small project, mostly reading and editing) needs about 0.5 GB; a heavy one can peak at 2–3 GB. Each agent works in its own worktree, so concurrent agents build separate copies of the project and their peaks add up.

Controls that let more agents share a server, each a setting in the database:

- **Build parallelism per task**, for example `CARGO_BUILD_JOBS=2` injected into the runtime environment. Lowers peak memory at some cost in build time.
- **Shared compilation cache** (`sccache`) across worktrees, so repeated builds of the same dependencies are not recompiled.
- **Concurrent build limit** in the scheduler, separate from the number of active agents: agents may plan and edit in parallel while heavy commands queue.
- **Per-task memory limit** through a cgroup on the runtime's process group, so a runaway build fails that task with a clear message instead of exhausting the server.

Starting size: ECS with 2 vCPU and 4 GB. Phase 8 measures peak resident memory per process (runtime, build tools, service, Next.js) with two and three agents working on a real team repository, and the instance is resized from those numbers. ECS instances can be resized with a restart.

## Scaling agents

The team expects the number of agents to keep growing. One server scales only so far: a large ECS instance (for example 16 vCPU / 64 GB) holds roughly 15–30 agents depending on build weight, and all of them fail together if it fails. The design therefore separates coordinating agents from running them.

### Coordinator and runners

- **Coordinator**: the existing service. Owns the database, scheduling, approvals, MCP endpoint, protocol, and the repository of record. Stays single-instance.
- **Runner**: the same `deskbound-service` binary started in runner mode. Owns worktrees, runtime homes, provider runtime processes, and verification commands on its own machine. Holds no database credentials and no encryption key.

A runner connects out to the coordinator over authenticated WebSocket with a runner credential, reports its capacity (free memory, CPU, installed runtimes and toolchains, active tasks), receives task assignments with the decrypted credentials for that task only, streams events back, and returns candidates as Git commits pushed to the coordinator's repository. Agents' MCP calls go to the coordinator's `/mcp` endpoint as today.

### Scheduling

- Each task declares a size class (`light`, `standard`, `heavy`) from its agent profile, which sets its expected memory and build parallelism.
- The coordinator assigns a task to the runner with enough free capacity and the required runtime; otherwise the task stays queued and the Team screen shows "Waiting for a free machine".
- The queue lives in PostgreSQL (`SELECT … FOR UPDATE SKIP LOCKED`), which handles hundreds of concurrent agents without Redis.
- A runner that stops reporting is marked lost; its running tasks become interrupted and can be resumed from their last checkpoint on another runner, using the existing restart-interruption behavior.

### Repository of record

Today the service applies candidates to a local repository by fast-forward. With remote runners, the coordinator holds a bare mirror of each project; runners clone from it and push candidate branches back; inspection, verification, and the explicit fast-forward still happen on the coordinator. Projects with a hosted remote (GitHub, GitLab, Codeup) sync the mirror from that remote.

### Growth path

| Stage | Agents (rough) | Setup |
|---|---|---|
| 1 | up to about 5 | One ECS server; the runner runs inside the coordinator process |
| 2 | about 5–30 | Resize the server; same layout |
| 3 | more than about 30, or reliability needed | Coordinator on a small server; several runner servers added and removed as demand changes, with an Alibaba Cloud Auto Scaling group |
| 4 | bursty or very large | Runners as short-lived containers on Elastic Container Instance, one per task, paid per second |

Stage 1 ships first, but the runner interface exists from the start: the in-process runner implements the same assignment, event, and candidate interface as a remote one, so stage 3 adds a transport rather than a redesign.

### Redis at scale

Still not needed for the queue. It becomes useful at stage 3 or later if event fan-out from many runners to many browser sessions shows up as coordinator load in measurements; then it carries pub/sub only.

This adds budget rules to the project constraints and needs owner approval before `AGENTS.md` changes.

## Containers

`docker-compose.yml` with:

- `service`: multi-stage build of `deskbound-service`. Runtime image contains `git`, `procps`, the selected runtimes (Codex CLI, Claude Code, Qwen Code; each optional at build time), and the toolchains agents build with (Rust by default). Runs as a non-root user. Volume `/data`.
- `web`: Next.js standalone output on Node LTS, non-root.
- `proxy`: Caddy with automatic TLS, routing `/ws` to `service` and everything else to `web`. Only the proxy publishes ports.
- `postgres` and `minio`: local development only; production uses the external database and the configured storage backend.
- `redis`: present as a commented-out service. See [Redis](#redis).

Linux readiness: the service has only run on macOS. It invokes `/bin/ps -axo pid=,ppid=,lstart=,stat=,comm=`, `/bin/kill`, `ps -p … -o command=`, and `/usr/bin/tail -f`. All exist in Debian `procps` and `coreutils`, but output formats (notably `lstart`) must be verified by a Linux container test before deployment.

## Hosting: Alibaba Cloud, Malaysia

- Region: Malaysia (Kuala Lumpur), `ap-southeast-3`. No ICP filing is required outside mainland China.
- Compute: one ECS instance (see sizing above) with a cloud disk for `/data` and scheduled snapshots.
- Database: ApsaraDB RDS for PostgreSQL in the same region and VPC, TLS required, automated backups. Confirm the instance class is offered in `ap-southeast-3` when ordering; if not, use the nearest region with a VPC peering link or run PostgreSQL on a second ECS instance.
- Storage: server storage on the ECS cloud disk at first, with snapshots; an OSS bucket in `ap-southeast-3`, accessed over the internal endpoint, once runners are added or the disk is no longer enough.
- Network: security group allows only 443 (and 80 for certificate issuance) to the proxy; RDS reachable only from the VPC. First deployment stays private over Tailscale until the security checklist is reviewed.
- Models: Model Studio (Qwen) is served from its international endpoint rather than from Malaysia; latency from Kuala Lumpur to Singapore is low. Other providers are reached over the internet.

## Redis

Not used in this phase. The service is single-instance and fans out live changes through an in-process broadcast channel; sessions and settings fit in PostgreSQL. Redis is introduced when one of these occurs, and only for that job:

| Trigger | Redis role |
|---|---|
| More than one `web` replica | Shared session cache and rate limiting |
| More than one service worker | Pub/sub for events, job queue for agent runs |
| Measured slow hot reads | Read cache, for example thread history |

On Alibaba Cloud this would be ApsaraDB for Redis (Tair) in the same VPC.

## Security

Running the service on a network host exposes a process that executes Git, shell verification commands, and coding agents. Requirements:

- Only the proxy is reachable; `service`, `web`, the database, and the OSS internal endpoint are on private networks.
- TLS everywhere, including to PostgreSQL.
- Login rate limiting and lockout; CSRF protection on state-changing web routes (SameSite cookie plus origin check).
- Agent workloads run as a non-root user confined to `/data`; the container has no Docker socket and no host mounts beyond `/data`.
- Secret values are never logged, returned through the protocol, written to reports, or placed in URLs.
- Uploaded files are never served from the application origin.
- An audit log of user decisions (approvals, applies, cancellations, secret changes, file deletions) is kept in the database.

## Delivery phases

Each phase ends with the existing acceptance journeys passing on the native desktop and, from phase 1, on PostgreSQL.

1. **Storage interface and PostgreSQL.** Extract the interface, keep SQLite, add PostgreSQL with the advisory lock. `gate_a_journey` and `delivery_journey` pass on both backends.
2. **Secrets and settings in the database.** Encrypted fields, write-only secret protocol, key rotation. Test: a secret round-trips, never appears in snapshot JSON or logs, and rotation re-encrypts all rows.
3. **Runtime and model endpoint split.** Protocol change, endpoint and model tables, model discovery, per-task runtime homes, connection test. Codex adapter migrated first; Claude Code and Qwen Code adapters added next, each verified by a real connection test.
4. **Containers.** Service image, Linux `ps`/`kill` verification, compose file with local PostgreSQL and MinIO. `check_connected.py` passes inside compose.
5. **Auth and web skeleton.** Users, setup flow, sessions, `/ws` cookie auth, Next.js Team screen showing a live snapshot.
6. **Object storage.** Storage interface, `server` backend first, then `oss` with presigned upload and download, multipart video, lifecycle rules; metadata table, attachments delivered to agents, backend-to-backend copy.
7. **Screens.** Conversation, Changes, Delivery, Projects, Settings with the message catalog and humane wording.
8. **Deployment.** Alibaba Cloud Malaysia: ECS, RDS, storage backend, proxy, TLS, private access, security checklist review, memory measurements against the budgets above.
9. **Remote runners.** Runner mode, runner credentials, capacity-based scheduling, bare-mirror repositories, lost-runner recovery, Auto Scaling group. Test: a task survives its runner being stopped mid-run and completes on another runner.

Phase 3 introduces the in-process runner interface so phase 9 adds only the remote transport.

## Open questions

1. Approve the memory budget table and the resulting `AGENTS.md` change.
2. Approve the protocol change (`RuntimeKind` additions, `model_endpoint_id`).
3. Which runtimes must the first service image include: Codex, Claude Code, Qwen Code, or all three?
4. Default upload size limits and retention periods for files, images, and video.
5. Should the native desktop also get OSS storage later, or stay local-only?
6. Expected agent count in 6 and 12 months, to decide when stage 3 runners are needed.
