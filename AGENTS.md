# DeskBound development

Read docs/superpowers/plans/2026-11-16-agent-office.md before implementation.

Keep the product independent of T3. Rust service and native desktop depend on protocol types, never each other's internals. Only desktop may depend on Bevy/egui. Implement the feasibility gate before expanding the UI. Measure the combined desktop/service against the hard 200,000,000-byte resident-memory budget; external workloads and GPU allocations must be separately reported.

Use self-documenting Rust names, focused functions, private modules, enums, and typed outcomes. Do not add narrative comments, TODO comments, generic helper layers, or production unwrap/expect. Colocate unit tests and place cross-boundary tests in crate tests directories. Use actual file/process behavior to validate tool execution.

The primary agent delegates to Luna. A delegated Luna worker implements its assigned code directly; it must not delegate implementation again. This rule takes precedence over the plan header within a child task. Luna workers own explicitly assigned paths. Do not edit root manifests, lockfiles, protocol contracts, or another worker's files without coordinating with the primary agent. Do not spawn further agents. Report changed files, checks actually run, limitations, and integration needs. Do not claim a scripted model proves real-provider compatibility.

Use Conventional Commits for every new commit: feat:, fix:, test:, perf:, refactor:, docs:, build:, ci:, or chore:, optionally with a focused scope. Commit messages describe the final change. Rewrite existing history only when the user explicitly requests it.
