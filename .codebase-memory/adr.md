## PURPOSE
flummux is a tmux-like terminal multiplexer in Rust with first-class MCP support, so AI agents can drive it under a safe-by-default policy. macOS and Linux; TOML config; public release. Design baseline: docs/architecture.md. This record holds the reasons behind choices the code no longer explains.

## STACK
tokio throughout (rmcp needs it); alacritty_terminal 0.26, confined to the server's `screen` module; rustix for syscalls; crossterm only in the client; postcard on the wire; toml 1.x only in flummux-config; thiserror in libraries, anyhow only in the binary.

## ARCHITECTURE
Crates and boundaries are in docs/architecture.md and architecture.toml. The server is one state task that owns all state and handles one message at a time; connection, PTY reader and writer tasks reach it over bounded channels. `unsafe` lives only in flummux-pty spawn.rs.

## MILESTONE 3 (config)
- flummux-config owns shape (TOML, defaults, deny_unknown_fields); the server owns vocabulary (keys, command lines, kinds, styles), so a leaf crate holds no second copy of it.
- `load` stats before opening (a FIFO blocks open), takes regular files up to 1 MiB, reads through `take(MAX+1)`.
- Command lines: hand-written tokenizer, `SPECS` table, one flag per command, `-hv` unknown. Two user specs on one resolved Key (`C-m`/`Enter`) are an error naming both. Ctrl on a Char folds to the control byte. `C-b ESC x` is `M-x`; a lone Escape is not bindable (no escape-time).
- Setting an action variant replaces its default keys: a binding that silently kept the old one would surprise. The prefix is a binding (send-prefix), as tmux.
- repeat-time: judged when the next input arrives, by its first byte, so no timer; a non-repeat key goes to the pane as typed. Clock lives in State for manual-clock tests. Lone Escape inside the window is held to the next key.
- One `[agents]` table: lists override per-kind defaults, `access(kind)` is the one class table. Warn on dangerous grants (user's choice: allowing is legitimate but must be visible; `warning=false` silences). Requests are denied until a prompt exists.
- Agents never run source-file: reload can rewrite policy, so an agent that edits a file and reloads would grant itself anything.
- Reload: dispatch queues an Effect, a blocking task reads, the state applies whole (a slow disk cannot stall state; a bad file changes nothing). Declarative: the file over defaults, not accumulated, so the file is the truth; decoders reset so no stale prefix fires.
- Shutdown: tokio's runtime waits for a started `spawn_blocking`, so a reload read hung on a FIFO swapped in between stat and open would stop the server exiting. Accepted: winning that race needs write access to the config path, which already controls the config.
- Known gap: an agent with a shell in its own pane can edit the config (adding grants, `warning = false`) and wait for the human's next reload. Agents share the user's uid, so no file-level defence exists. The reload logs the warning.
- Deferred: root-table bindings and escape-time (every byte needs decoding), history-limit (scrollback off), unbuilt-feature options.

## PATTERNS
- Every state change is a `Command` with an `Actor` through `State::dispatch`, the only caller of `policy::check`.
- The state loop never awaits a peer: outboxes and pane queues get `try_send`. A full outbox drops frames and forces a full redraw; an unqueueable `Detached` drops the client; an unqueueable resize is deferred.
- Commands resolve every target before changing anything, so an error changes nothing.
- Trait seams (`Screen`, `PaneSpawner`, `PaneReader`/`PaneWriter`, `Clock`) exist for tests and to confine third-party types.

## TRADEOFFS
Wire and process
- Framing: length prefix and postcard body go out in one `write_all`. Postcard encodes variants by index, so variant order is wire format; handshake variants are frozen at 0/1 so mismatched peers can always reject each other.
- PTY open: `/dev/ptmx` directly with `O_CLOEXEC`, not `rustix::pty::openpt`, whose macOS path (`posix_openpt`) cannot set it; setting it afterwards lets a concurrent fork inherit the master.
- Instance lock: `flock`, not `fcntl` (per open file description, so even a second server in-process is refused). The lock file is never deleted, or another server could lock a fresh inode.
- Socket mode: chmod 0600 after `bind` rather than changing the umask, which is process-wide and inherited by panes; the gap is harmless inside the 0700 directory.
- Signals: handlers installed before the socket is bound, so no client reaches a server a signal would kill. SIGHUP is handled, not SIG_IGN, since an ignored disposition survives exec into panes.

Terminal
- alacritty_terminal 0.26.0 keeps every zero-width mark, so cells are capped at MAX_ZEROWIDTH after each read and scrollback is 0. A dev build fixes it (confirmed 2026-12-02): once a fixed release is pinned, remove both `cap_zerowidth` and re-enable scrollback (needed for copy mode).
- One-column panes print non-ASCII as `?`: alacritty panics on a wide char there.
- Client colours are raw SGR: crossterm's colour commands obey NO_COLOR, and a multiplexer must relay its children's colours.

Input
- Prefix key: an unbound key after the prefix is swallowed whole (multi-byte characters and escape sequences too), as in tmux, so no stray byte reaches the pane. A control byte abandons a pending sequence, so `C-b` always recovers. `C-b ESC ESC [A` is Meta-arrow.
- Input goes to the active pane when it arrives, not the pane the client last saw, as in tmux.

Layout and windows
- Splits store a proportion, not a cell count, so a layout clamped by a small window regains its shape. A resize that cannot move a border records nothing. Removing a pane may re-flow clamped ancestors rather than give all space to the sibling; accepted (PR #3), as fixing it discards proportions.
- Known gap: a window never goes below its layout minimum and is clipped to the client, so on a small client the active pane can be off-screen yet receive input. Planned: a viewport that pans to the cursor, as tmux does.
- split-window lays out a clone and installs it only after the new process starts, so a failed spawn changes nothing; `next_pane_id` predicts the id `spawn_pane` uses up only on success.
- Harmless moves (already active, no neighbour, one-pane Next/Previous) are no-ops, not errors, so bindings never report them. resize-pane unzooms on success even if nothing moves, as tmux.
- A pane's size and emulator change when its `Resize` is queued; the PTY applies it after earlier writes. No writer ack: it would add a message path to close a gap of one queue of writes. A deferred resize is retried each render, and `is_animating` keeps ticks coming until it lands.

Rendering
- `PaneView` carries the pulse's inputs, not a style, so the pulse fades to each border cell's own colour.

## PHILOSOPHY
- Safe by default: agents create sessions and type only into panes they created; dangerous kinds need `[agents] allow`. Typed shell commands are not filtered (any filter is defeatable).
- Agents may not move a human's focus: select-pane/select-window decide where a human types, and a pane an agent can read would capture it, passwords included, so they are denied in safe mode. With focus: true, split-window and new-window also need that permission (`Command::focus_kind`).
- Known gap: when the focused pane exits (`refocus`) or the active window closes (`remove_window`), focus falls back to the last or a neighbouring pane or window without checking its owner, so a human's typing can reach an agent-owned pane (PR #3, CWE-668). The status bar will notify the human of the fallback.
- Nothing a client or pane does may crash or stall the server.
- Code is written for public release; decisions live here or in docs/architecture.md, not in comments.
