# Provider runtime spike

Date: 2026-11-25. Scope: local CLI help/version observations and official docs. No model turn was launched; no auth/global configuration was read or changed.

## Finding

**First direct-runtime candidate: Codex app-server.** The installed `codex` CLI is 0.170.0 and exposes `app-server` as experimental. Its intended protocol is JSON-RPC over stdio with an `initialize` handshake and typed notifications/requests, matching DeskBound's need for structured turns, approvals and cancellation more directly than parsing CLI output. This is a candidate, not yet validated against the pinned binary: only `codex --help` and `codex --version` were observed. Official protocol reference: [Codex app-server](https://developers.openai.com/codex/app-server/).

Recommended next step is a no-model process launch of `codex app-server` followed only by the documented initialize handshake, with stdout/stderr captured separately. Confirm the installed version's exact method/event schemas before implementing an adapter. Do not send a turn during this probe.

## Observed local facts

- `codex-cli 0.170.0`: `codex app-server` is marked experimental; CLI supports per-invocation `-C`, `--worktree`, `-c key=value`, sandbox and approval flags. CLI also exposes `exec`, but that is noninteractive rather than a persistent structured event stream.
- `Claude Code 2.1.330`: help supports `--input-format stream-json` and `--output-format stream-json` in print mode, optional partial messages, and bidirectional streaming input. It supports per-invocation `--mcp-config` and `--strict-mcp-config`; permission modes include `manual`, `acceptEdits`, `auto`, and `bypassPermissions`. `--forward-subagent-text` only forwards selected subagent text/thinking blocks in stream-json mode; it does not establish complete native child lifecycle/transcript visibility.
- `OpenCode v2.3.2`: CLI offers `serve` (HTTP API), `acp` (Agent Client Protocol), sessions and MCP commands. Local help alone does not establish whether ACP or HTTP API is the stronger direct adapter.

## Interface and lifecycle evidence

Codex app-server is the preferred investigation target because its documented protocol provides structured JSON-RPC control and event notifications. JSON-RPC framing is one JSON message per line on stdio (verify current docs/schema at implementation); reserve stdout for protocol and capture stderr for diagnostics. The documented initialization is a protocol handshake rather than a model request, but this spike did not execute it, so no compatibility claim is made.

Claude stream-json uses newline-delimited JSON messages. It can accept streamed input and emit streaming events, including partial message events when enabled. It can be driven without an API turn only at process startup; any actual prompt may incur model usage. Process termination is a hard-stop fallback; graceful cancellation semantics need a live, controlled test. Official docs: [Claude Code CLI reference](https://docs.anthropic.com/en/docs/claude-code/cli-reference), [streaming output](https://docs.anthropic.com/en/docs/claude-code/monitoring-usage).

OpenCode documents an ACP server and an HTTP API. Its MCP configuration is location/project/global oriented, with runtime experimental add/remove routes scoped by location. Avoid mutation of shared configuration; prefer a private per-run config/server location or a unique local MCP server name. Official docs: [ACP](https://opencode.ai/docs/cli/acp/), [API](https://opencode.ai/docs/api/), [MCP servers](https://opencode.ai/docs/mcp-servers/).

## MCP registration, permissions, and visibility

Codex CLI help supports per-invocation config overrides and profiles, but this does not itself prove that app-server accepts a session-scoped MCP registration. Inspect the version-matched app-server schema for MCP startup/configuration and per-thread support. If registration is process-wide, use a private runtime config/home per DeskBound session; never mutate shared user config. Proposed DeskBound MCP endpoint should use a unique short-lived credential bound to project/thread/run/worktree, with authorization checked on every tool call.

Claude's `--mcp-config` plus `--strict-mcp-config` provides an explicit per-invocation configuration route: generate a private config file for each child process and remove/revoke its credential when the process scope ends. Built-in tool permissions are configurable, but role prompts are not a sandbox. Enforce workspace access through runtime permissions/sandbox and OS/process boundaries; keep DeskBound delegated tools independently authorized.

OpenCode's MCP config can be project/global, while its API documents experimental runtime add/remove at a location. Location is not necessarily equivalent to a session; confirm isolation behavior before using one server process for concurrent DeskBound sessions. ACP permissions require protocol-level permission handling; validate exposed grant/request events in a live handshake.

No CLI evidence found here proves that any runtime allows interception of native delegation before child execution or exposes complete subagent lifecycle and transcripts. Disable autonomous native spawning for strict three-per-role capacity until interception is proven. Harness-managed child sessions remain the reliable visibility path; label any runtime-reported child with limited visibility.

## Recovery and next integration steps

1. Pin Codex CLI 0.170.0 in the adapter capability record and launch `codex app-server` with isolated cwd/config and piped stdio.
2. Perform initialize only; validate JSON-RPC framing, server capabilities and protocol version against the official schema. Keep stderr separate and enforce handshake timeout/process cleanup.
3. Verify session start, event sequence, approval request/response, cancel, close, and restart/reconciliation using a controlled test environment before any paid turn. Record which operations are supported versus process-kill fallbacks.
4. Verify MCP registration scope with two simultaneous isolated sessions and credentials. Prove one cannot call the other's scoped tools or read its thread.
5. Verify native child discovery/control; until proven, report it unsupported and route delegation through DeskBound-managed child sessions.
6. Compare against Claude stream-json and OpenCode ACP only if Codex's app-server lacks required controls. Keep adapter capabilities explicit; do not infer support from CLI flags.

Recovery rule: after a crash or uncertain turn outcome, reconcile process/session state before retrying. Never replay a turn merely because the client missed a completion event. Persist native session/turn IDs, last event sequence/cursor if available, and mark unreconciled runs as requiring recovery.

## Limitations

An initialize-only handshake was subsequently executed by the primary agent with `python3 scripts/probe_codex.py --output docs/research/codex-initialize.json`. Codex CLI 0.170.0 returned a successful JSONL response; the process was terminated cleanly without starting a thread or model turn. The observed user agent identifies this installed binary as T3 Code/0.170.0; this is local runtime identification, not a connection to a T3 server. Exact sanitized response is recorded in `codex-initialize.json`. No live provider turn was performed. Versioned schema details and all cancellation/recovery conclusions remain to be confirmed against the installed runtime. Official web pages can evolve; freeze the exact schema/docs revision alongside the adapter implementation. This report makes no claim of real-provider compatibility.

## Primary verification update

The initialization transport has been exercised against the installed binary. Earlier paragraphs describing the handshake as pending reflect the original research scope; the successful initialize result supersedes that specific limitation. Session creation, scoped MCP registration, approvals, cancellation, and recovery remain unverified.

## Live connection evidence

The primary agent subsequently ran one controlled live Codex turn through the Rust service. Its session-specific DeskBound MCP registration initially failed because the native approval policy rejected MCP calls. The adapter now explicitly approves only its own scoped DeskBound MCP namespace; DeskBound still authorizes every operation and human approval remains separate for requested actions. Native subagent features are disabled in that runtime process.

The corrected test requires both a completed provider turn and exactly one audited DeskBound read_task call. It passed. See measurements/live-provider-mcp.json and scripts/check_live_provider.py. This proves the initial live callback connection; native resume, rollback, every approval mode, and all cancellation/recovery scenarios remain unverified. Earlier zero-turn observations above describe the initial spike only.
