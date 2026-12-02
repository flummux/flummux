## PURPOSE
flummux is a tmux-like terminal multiplexer in Rust with first-class MCP support, so AI agents can drive it under a safe-by-default policy. macOS and Linux; TOML config; public release. Design baseline: docs/architecture.md. This record holds the reasons behind choices the code no longer explains.

## STACK
tokio throughout (rmcp needs it); alacritty_terminal 0.26, confined to the server's `screen` module; rustix for syscalls; crossterm only in the client; postcard on the wire; toml 1.x (parse and serde features only) confined to flummux-config, with no toml type in its public API except private fields; thiserror in libraries, anyhow only in the binary.

## ARCHITECTURE
Crates and boundaries are in docs/architecture.md and architecture.toml. The server is one state task that owns all state and handles one message at a time; connection, PTY reader and writer tasks reach it over bounded channels. `unsafe` lives only in flummux-pty spawn.rs.

Config (flummux-config): `load` stats the path before opening it (opening a FIFO blocks), accepts only regular files of at most 1 MiB, and reads through `take(MAX + 1)` so a file that grows after the stat is still refused. `Config::bindings` flattens defaults, `[actions]` and `[bindings]` into `BindingSpec`s without parsing key or command names (the server does).

Command lines (server `bindings/parse.rs`): a hand-written tokenizer (whitespace, single or double quotes, no escapes; `''` is an empty word) and a `SPECS` table, one `Spec` per command. A command takes at most one flag, and a second is a `BadArgument`: flags are mutually exclusive, so conflict detection is one rule in `scan`. Combined short flags (`-hv`) are unknown. `command_for` is `None` only for `SendPrefix`. `source-file` is two-phase: dispatch queues an `Effect`, a blocking task reads the file, the state applies the result whole.

Key table (`bindings/mod.rs`): two user specs on one resolved `Key` (any spelling) are an error naming both, so aliases cannot silently win.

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
- Prefix key: an unbound key after the prefix is swallowed whole (multi-byte characters and escape sequences too), as in tmux, so no stray byte reaches the pane. A control byte abandons a pending sequence, so `C-b` always recovers. `C-b ESC ESC [A` is Meta-arrow; `C-b ESC x` is `M-x` (milestone 3; escape-time is deferred, so a lone Escape cannot be told from Meta and is not bindable).
- Keys (server `keys`): `Key { code, mods }`. Ctrl on a `Char` folds into the control character, so `Enter`, `Tab`, `BSpace`, `Space` and `C-Space` are `Char('\r')`, `Char('\t')`, `Char('\x7f')`, `Char(' ')` and `Char('\0')`, and aliases (`C-m`/`Enter`) are equal by `==`. Names, aliases and CSI `~` codes are data tables. The xterm modifier parameter m means bits m-1 (shift 1, meta 2, ctrl 4). `ESC ESC [1;5A` is `C-M-Up` (M2 swallowed it, having no such key); `ESC <multibyte char>` is a Meta key, and only `ESC ESC <char>` is still swallowed.
- Input goes to the active pane when it arrives, not the pane the client last saw, as in tmux.
- repeat-time (decoder `Repeat { until }`): judged when input arrives, by the first byte of the next key, so no timer is needed. In repeat mode the decoder keeps the raw bytes of the key being typed, so a key that is not a repeatable binding reaches the pane exactly as typed. `Clock` is owned by `State`, read once per input message.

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
- Policy (`policy.rs`): `access(kind)` is the one place a kind's class is written; `Policy` holds only per-kind overrides from the allow/request/deny lists, so `check` is override-else-class. `from_name` searches `ALL` by `Display`: one name table.
- Agents may not move a human's focus: select-pane/select-window decide where a human types, and a pane an agent can read would capture it, passwords included, so they are denied in safe mode. With focus: true, split-window and new-window also need that permission (`Command::focus_kind`).
- Known gap: when the focused pane exits (`refocus`) or the active window closes (`remove_window`), focus falls back to the last or a neighbouring pane or window without checking its owner, so a human's typing can reach an agent-owned pane (PR #3, CWE-668). The status bar will notify the human of the fallback.
- Nothing a client or pane does may crash or stall the server.
- Code is written for public release; decisions live here or in docs/architecture.md, not in comments.
