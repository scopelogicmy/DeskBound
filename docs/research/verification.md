# Verification record

The original feasibility results below are historical. Current execution status is tracked in `../superpowers/plans/2026-11-25-luna-feature-completion.md`. The full product has not passed release acceptance.

Executed on 2026-11-25 inside the DeskBound repository.

- `cargo fmt --all --check`: passed.
- `cargo clippy --workspace --all-targets -- -D warnings`: passed.
- `cargo test --workspace`: passed two tests. The integration test creates a disposable Git project, executes two parallel builders in separate worktrees, observes a real failed test, repairs it, and verifies the integrated result. The fixture's two independent tests pass after integration.
- `python3 scripts/check_boundaries.py`: passed. A temporary protocol-to-Bevy dependency was correctly rejected, then the original manifest was restored.
- `cargo build --release -p deskbound-desktop -p deskbound-acceptance -j 4`: passed.
- Release coding simulation: passed, with 25 real tool operations. Structured summary is retained in `measurements/coding-simulation.json`; full local artifacts are under `artifacts/coding-final` and `artifacts/coding-final-stream.jsonl`.
- Codex initialize-only stdio handshake: passed, zero model turns. Sanitized response is retained in `codex-initialize.json`.
- Native release memory: failed the 100 MB gate. The final measured desktop-only process peak was 131,956,736 bytes. No service was running. Reports and allocation summary are retained in `measurements`.

At the original feasibility checkpoint, service/MCP integration, live provider sessions, scheduling, persistence, and interactive native verification were still pending. Later connected coding scenarios and a server-audited live MCP callback have passed. Complete recovery, provider lifecycle, graphical acceptance, and release benchmarking remain open.

## Budget revision

The user authorized a 200 MB desktop/service memory cap after these original measurements. The 100 MB failures above remain historical results. A new desktop-only measurement is recorded separately; this does not establish combined service or full workload acceptance.

The revised-budget release run completed successfully at 127,107,072 bytes peak desktop RSS. The measurement command exited 0 under the 200,000,000-byte gate. See `measurements/native-budget-200.json`. The same binary was used; this is a budget revision and a new run, not evidence of a memory optimization.
