# flummux

A tmux-like terminal multiplexer in Rust with first-class MCP support. It is
intended for public release, so code is written to that standard.

- Design: [`docs/architecture.md`](docs/architecture.md). Read it before
  changing structure. Deviations are design decisions: raise them with the
  user, don't make them silently.
- Platforms: macOS and Linux only. Config: TOML.

## Quality rules

These are rules, not suggestions. The automated ones are enforced. The manual
ones are checked in review.

### Enforced automatically

| Rule | Enforced by |
|---|---|
| Code is formatted with rustfmt (`rustfmt.toml`) | CI |
| Formatting, clippy (pedantic, `-D warnings`), tests, rustdoc warnings, **code duplication**, supply chain, unused deps all pass | CI (`.github/workflows/ci.yml`) |
| `unsafe` appears only in `crates/flummux-pty/src/spawn.rs` and `foreground.rs`; every other crate root has `#![forbid(unsafe_code)]` | `scripts/check-unsafe-confinement.sh`, run by CI |
| The workspace compiles with the declared `rust-version` (`Cargo.toml`) | CI's `msrv` job (Linux; runs on every pull request, not a required check) |
| Nothing is merged into `main` unless CI's `gate` job passes on Linux | Required status check on `main` (`gate (ubuntu-latest)`) |

**Code duplication** is checked by jscpd (`.jscpd.json`). It rejects exact
copies, copies with renamed identifiers, and functions whose syntax trees are
at least 90% similar. If it reports a clone, extract the shared logic (a
function, a generic, a trait, or a macro as a last resort). Never get around it
by tweaking code until the detector stops matching, by raising thresholds or by
adding ignores without the user's explicit approval.

**Architecture boundaries.** The TUI client, the MCP bridge and the server are
independent: each depends only on shared crates (`flummux-protocol`,
`flummux-config`, and `flummux-types`, which the protocol re-exports) and
crates of its own (the server's `flummux-pty` and `flummux-term`), and only
the `flummux` binary knows about all of them. If a change needs one of them to
call another, move the shared logic down into a leaf crate or send it over the
protocol. Third-party crates stay confined to the crate that wraps them, and
every crate inherits the workspace lints. CI does not check them; they are
checked in review. Adding a crate or a dependency between crates is a design
decision: raise it, don't make it silently.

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
- Never write to stdout except in the client's renderer, the MCP stdio
  transport and the command line's command output (`flummux <command>`,
  written as it is by `crates/flummux/src/command.rs`). In `flummux mcp`,
  stdout is the protocol wire. Log with `tracing` to stderr or a file.

**Architecture**
- Every state change goes through the `Command` dispatch with an `Actor`.
  Policy checks for commands live only there. Whether a process may use the
  command line at all is the exception: `State::authorize_command_line` asks
  the policy before a request is parsed. No front end (keybinding, CLI, MCP)
  changes state directly.
- No `vte` type appears outside `flummux-term`, and no `flummux-term` type
  outside the server's `screen` module.
- A new `unsafe` block, or `unsafe` anywhere outside
  `crates/flummux-pty/src/spawn.rs` or `foreground.rs`, needs the user's
  approval. Every
  `unsafe` block has a `// SAFETY:` comment.
- Changing the wire protocol means bumping the protocol version and keeping the
  handshake able to reject mismatched peers cleanly.

**Tests**
- Every bug fix comes with a regression test that fails without the fix.
- Every `Command` has tests, including a policy test for the agent actor that
  pins its default in `[agents]`: a safe kind is allowed by default, a
  dangerous kind is denied by default and allowed when listed in `allow`, and
  a confirm-only kind (`source-file`) is denied and can never be allowed.
- Tests are deterministic: no sleeps for synchronisation, no dependence on the
  host's shell config or terminal.

**Size and clarity**
- Functions stay under 80 lines (clippy `too_many_lines`). Split large modules
  rather than growing them.
- Every public item has a doc comment (`missing_docs`), and doc comments
  stay true when the code changes.
- No comments that narrate what the code does: if it is hard to follow,
  refactor it (name a constant, extract a function). A comment that records
  why a choice was made belongs in the commit message; a hack it would
  justify gets fixed instead. Comments that explain a constraint the code
  must keep (an ordering, a platform quirk, a `SAFETY` argument) stay.

**Dependencies**
- Don't add a dependency for something a few lines of code can do. When you add
  one, say why in the commit message. Licenses must be in the `deny.toml`
  allowlist.

## Commands

CI (`.github/workflows/ci.yml`) runs every automated check on Linux only;
macOS has no CI run. Run them locally, on a Mac too, before opening a pull
request:

```sh
cargo fmt --all --check
scripts/check-unsafe-confinement.sh
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo clippy -p flummux --all-targets --no-default-features -- -D warnings
cargo build -p flummux --no-default-features
cargo test -p flummux --no-default-features
scripts/check-mcp-feature.sh
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
npx --yes jscpd@5.4.3 --no-tips --exit-code 1
cargo deny check
cargo machete
cargo test -p <crate>       # fast inner loop
```

Required tools: stable Rust (`rust-toolchain.toml` selects the stable channel
and pins no version; `rust-version` in `Cargo.toml` is the oldest supported),
`cargo-deny`, `cargo-machete`, Node.js (for `npx jscpd`).
