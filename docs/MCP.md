# Fathom MCP server and phone steering (M5)

Crate: `crates/fathom-mcp` (rmcp 3.15.0, official Rust MCP SDK, Apache-2.0).

## Status
Compiled, clippy-clean and unit/integration-tested on Linux against a mock backend, and `cargo check --target x86_64-pc-windows-msvc` passes. **Not yet run on the Windows PC and not yet wired to the real agent.** Integration is one `impl Backend` (in `src/backend.rs`) over `fathom-core` in the app crate; the `Action` JSON is passed through untouched so it cannot drift from core.

## Tools
`fathom_observe`, `fathom_act`, `fathom_task`, `fathom_status`, `fathom_stop`, `fathom_resume`. Risky actions return `needs_approval`; MCP callers cannot approve.

## Connect Claude
After integration the app exposes the server over stdio. Until then, protocol check with the mock:
`claude mcp add fathom-mock -- cargo run -q -p fathom-mcp --example stdio_mock`
Claude skill file for callers: `crates/fathom-mcp/skill/SKILL.md` (copy to `~/.claude/skills/use-fathom/`).

## Phone steering
`fathom_mcp::phone::start(backend, addr)` serves a page on the LAN. Off unless the app calls it. Pair with an 8-digit one-time code (5 min, locked after 5 wrong tries), then an HttpOnly SameSite=Strict token; POSTs need `X-Fathom: 1`. Plain HTTP: trusted home network only. Cannot approve risky actions.
