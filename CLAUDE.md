# flummux

A tmux-like terminal multiplexer in Rust with first-class MCP support. It is
intended for public release, so code is written to that standard.

- Design: [`docs/architecture.md`](docs/architecture.md). Read it before
  changing structure. Deviations are design decisions: raise them with the
  user, don't make them silently.
- Decision record: the codebase-memory ADR (`manage_adr`, project `flummux`)
  holds the reasons behind implementation choices that the code no longer
  explains. Read it before reworking something that looks odd; record new
  choices there, not in code comments. A git pre-commit hook exports it to
  `.codebase-memory/adr.md`.
- Platforms: macOS and Linux only. Config: TOML.

## Quality rules

These are rules, not suggestions. The automated ones are enforced. The manual
ones are checked in review.

### Enforced automatically

| Rule | Enforced by |
|---|---|
| Every edited `.rs` file is formatted with rustfmt | Claude PostToolUse hook (`.claude/hooks/rustfmt-on-edit.sh`) |
| Crates depend only on what `architecture.toml` allows; confined third-party crates stay in their crate/module; every crate inherits the workspace lints | `cargo archcheck`: Claude PostToolUse hook on manifest/`architecture.toml`/`.rs` edits (`.claude/hooks/archcheck-on-edit.sh`), and the gate |
| Formatting, clippy (pedantic, `-D warnings`), tests, rustdoc warnings, **code duplication**, supply chain, unused deps all pass | The gate: `.claude/scripts/check.sh` |
| `unsafe` appears only in `crates/flummux-pty/src/spawn.rs`; every other crate root has `#![forbid(unsafe_code)]` | The gate's "unsafe confinement" step |
| Nothing is merged or pushed unless the gate passes | Claude PreToolUse hook (`.claude/hooks/merge-gate.sh`). CI runs the same checks except `archcheck`. |

**Code duplication** is checked by jscpd (`.jscpd.json`). It rejects exact
copies, copies with renamed identifiers, and functions whose syntax trees are
at least 90% similar. If it reports a clone, extract the shared logic (a
function, a generic, a trait, or a macro as a last resort). Never get around it
by tweaking code until the detector stops matching, by raising thresholds or by
adding ignores without the user's explicit approval.

**Architecture boundaries** live in `architecture.toml`, checked by
`cargo archcheck` (a separate tool, source in
`~/Programming/cargo-archcheck`). The TUI client, the MCP bridge and the
server are independent: each depends only on shared leaf crates
(`flummux-protocol`, `flummux-config`), and only the `flummux` binary knows
about all of them. If the check fails, fix the code: move shared logic down
into a leaf crate or send it over the protocol. Never widen an `allow` list, add a crate, or
un-confine a dependency in `architecture.toml` without the user's explicit
approval. When creating a planned crate, add it to the workspace `members` and
remove its `planned = true`.

**No suppressing failures.** Do not add `#[allow(...)]`, raise lint
thresholds, mark tests `#[ignore]`, or use `--no-verify` to get a change
through. If a lint is genuinely wrong for a specific site, use
`#[expect(lint, reason = "...")]` with a real reason. A bare `allow` without a
reason is itself a lint error.

### Manual rules

**Errors and panics**
- No `unwrap()` outside tests. `expect()` only for invariants that are truly
  impossible to violate, with a message saying why.
- Library crates define typed errors with `thiserror`. Only the `flummux`
  binary crate uses `anyhow`.
- A client misbehaving, a PTY dying or a malformed message must never crash the
  server. Handle it and log it.

**I/O**
- Never write to stdout except in the client's renderer and the MCP stdio
  transport. In `flummux mcp`, stdout is the protocol wire. Log with `tracing`
  to stderr or a file.

**Architecture**
- Every state change goes through the `Command` dispatch with an `Actor`.
  Policy checks live only there. No front end (keybinding, CLI, MCP) changes
  state directly.
- No `alacritty_terminal` type appears outside the `Screen` wrapper module.
- A new `unsafe` block, or `unsafe` anywhere outside
  `crates/flummux-pty/src/spawn.rs`, needs the user's approval. Every
  `unsafe` block has a `// SAFETY:` comment.
- Changing the wire protocol means bumping the protocol version and keeping the
  handshake able to reject mismatched peers cleanly.

**Tests**
- Every bug fix comes with a regression test that fails without the fix.
- Every `Command` has tests, including a policy test for the agent actor: it is
  allowed in safe mode, or denied in safe mode and allowed only under
  `[dangerous]`.
- Tests are deterministic: no sleeps for synchronisation, no dependence on the
  host's shell config or terminal.

**Size and clarity**
- Functions stay under 80 lines (clippy `too_many_lines`). Split large modules
  rather than growing them.
- Every public item has a doc comment (`missing_docs`), and doc comments
  stay true when the code changes.
- No comments that narrate what the code does: if it is hard to follow,
  refactor it (name a constant, extract a function). A comment that records
  why a choice was made belongs in the ADR; a hack it would justify gets
  fixed instead. Comments that explain a constraint the code must keep (an
  ordering, a platform quirk, a `SAFETY` argument) stay.

**Dependencies**
- Don't add a dependency for something a few lines of code can do. When you add
  one, say why in the commit message. Licenses must be in the `deny.toml`
  allowlist.

## Commands

```sh
.claude/scripts/check.sh    # the full gate: run before declaring work done
cargo archcheck             # architecture boundaries only
cargo test -p <crate>       # fast inner loop
```

Required tools: stable Rust (pinned in `rust-toolchain.toml`),
`cargo-archcheck`, `cargo-deny`, `cargo-machete`, `jq`, Node.js (for
`npx jscpd`). For the ADR export, `codebase-memory-mcp` and, once per clone,
`git config core.hooksPath .githooks`.
