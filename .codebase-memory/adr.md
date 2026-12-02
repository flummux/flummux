## PURPOSE
flummux is a tmux-like terminal multiplexer in Rust with first-class MCP support, so AI agents can drive it (open sessions and panes, type, read output) under a safe-by-default policy. macOS and Linux only; configuration is TOML; intended for public release. The design baseline is docs/architecture.md. This record holds the reasons behind implementation choices that the code itself no longer explains.

## STACK
- Rust stable (pinned in rust-toolchain.toml), tokio throughout (rmcp requires it).
- alacritty_terminal 0.26 for terminal emulation, confined to the server's `screen` module.
- rustix for safe syscalls (PTYs, termios, flock, setsid); crossterm only in the client.
- postcard for the wire encoding; thiserror in libraries, anyhow only in the `flummux` binary.
- Gate: rustfmt, clippy pedantic -D warnings, tests, rustdoc, jscpd duplication, cargo-deny, cargo-machete, cargo-archcheck (architecture.toml).

## ARCHITECTURE
One binary, one server daemon per socket name, all roles talking over a Unix socket.
- flummux-protocol: message types, framing, handshake, socket paths. Leaf crate.
- flummux-pty: PTY allocation and spawning. The only crate allowed `unsafe` (two blocks in spawn.rs).
- flummux-server: state actor, command dispatch and policy, panes, screens, rendering.
- flummux-client: raw-mode TUI that paints server frames.
- flummux (bin): CLI and composition root; auto-starts the server.
Client, server and (planned) MCP bridge depend only on leaf crates, never on each other. The server is a single state task that owns all state and handles one message at a time; connection, PTY reader and writer tasks talk to it over bounded channels.

## PATTERNS
- Every state change is a `Command` with an `Actor`, dispatched through `State::dispatch`, the only caller of `policy::check`.
- The state loop never awaits a send to a peer: client outboxes and pane request queues get `try_send` only. A full client outbox drops frames and forces a full redraw later; a `Detached` that cannot be queued drops the client instead; a pane resize that cannot be queued is deferred and retried.
- Front ends are thin: the server composes per-client frames and sends cell diffs; the client only paints.
- Trait seams (`Screen`, `PaneSpawner`, `PaneReader`/`PaneWriter`) exist for tests and to keep third-party types confined.
- Commands resolve every target before changing anything, so an error leaves state, zoom and last_* untouched.

## TRADEOFFS
Wire and process
- Framing (codec): each message is one buffer (4-byte big-endian length, then the postcard body) written with a single `write_all`. Postcard encodes enum variants by index, so variant order is wire format; the handshake variants are frozen at index 0/1 so mismatched peers can always reject each other cleanly.
- PTY allocation (flummux-pty open.rs): `/dev/ptmx` is opened directly with `O_RDWR | O_NOCTTY | O_CLOEXEC` rather than through `rustix::pty::openpt`. On macOS `openpt` goes through `posix_openpt`, which cannot set `O_CLOEXEC`; setting it afterwards leaves a window in which another thread's fork inherits the master.
- Single-instance lock (listener.rs): `flock`, not `fcntl` record locks. An `flock` belongs to the open file description, so even a second server in the same process is refused. The lock file is never deleted, since that would let another server lock a fresh inode while this one holds the old.
- Socket permissions (listener.rs): bound with the process umask, then chmod'ed to 0600, rather than tightening the umask around `bind`. The window is harmless inside the 0700 socket directory, and the umask is process-wide and inherited by panes.
- Signals (listener.rs): SIGTERM/SIGINT/SIGHUP handlers are installed synchronously before the socket is bound, so no client can reach a server that a signal would still kill outright. SIGHUP is handled and ignored rather than set to SIG_IGN, because an ignored disposition survives exec and panes would ignore their own hang-up.

Terminal emulation and painting
- Scrollback disabled and combining marks capped (screen module): alacritty_terminal 0.26.0 stores every zero-width mark it is fed, so one pane could grow daemon memory without bound. Each visible cell is trimmed to MAX_ZEROWIDTH marks after every read, and scrollback is 0 because history is out of the cap's reach. A dev build of alacritty_terminal fixes the upstream issue (confirmed 2026-12-02); once a stable release with the fix is pinned, remove both `cap_zerowidth` functions and re-enable scrollback (copy mode, milestone 5, needs it).
- One-column panes: non-ASCII output is reduced to `?`, because alacritty_terminal indexes out of bounds when a double-width character is printed in a one-column grid.
- Client colours are raw SGR rather than crossterm's colour commands, which emit nothing when the host sets NO_COLOR; a multiplexer must relay its children's colours regardless.

Input
- Prefix key (keys.rs): a key after the prefix that has no binding is swallowed whole, as in tmux, including multi-byte characters and escape sequences, so a mistyped binding never leaks a stray byte into the pane. A control byte inside a pending sequence abandons it and is handled as fresh input, so `C-b` always recovers. `C-b ESC ESC [A` is Meta-arrow (as tmux).

Layout and windows
- Split proportions (layout): a split stores its border as a proportion of the size it was set at, not a cell count, so a layout clamped by a small window returns to its shape when the window grows. A resize that cannot move the border therefore records nothing. Removing a pane can re-flow clamped ancestor borders instead of giving all the space to the sibling as tmux does; accepted (PR #3 review), since recording the clamped positions would discard the proportions.
- split-window (state/panes.rs) splits a clone of the layout to learn the new pane's size and installs it, unzooms and moves focus only after the new pane's process starts, so a failed spawn changes nothing. The new id is predicted with `next_pane_id`, which `spawn_pane` uses up only on success.
- Harmless moves succeed: selecting the pane or window already active, Towards with no neighbour, and Next/Previous in a one-pane window are no-ops rather than errors, so a key binding never reports an error for them. Next/Previous windows step in index order, wrapping. resize-pane unzooms on success even when nothing moves, as tmux does.
- Deferred pane resizes (state/sizing.rs, state/events.rs): a resize that finds the pane's queue full is retried at each render, and while one is pending `is_animating` keeps the tick timer running, so the retry does not wait for unrelated input or output. Chosen over a queue-drained notification from the pane writer, which would add a message path for a rare case.

Rendering
- Highlight pulse (render): `PaneView` carries the pulse's inputs (options and age), not a resolved style, because the pulse fades towards each border cell's own colour (green next to the active pane, default elsewhere).

## PHILOSOPHY
- Safe by default: agents may create sessions and type only into panes they created; anything destructive needs an explicit [dangerous] config table. Shell commands an agent types are not filtered (any filter is defeatable).
- Agents may not move a human's focus: select-pane and select-window decide where a human's keystrokes go, so a pane an agent can read (or created) could capture them, including passwords. They are treated like client control (denied in safe mode, allowed only under [dangerous]). split-window and new-window stay safe, but with focus: true the actor also needs select-pane / select-window permission, checked in `dispatch` before anything changes (`Command::focus_kind`).
- Known gap in the focus rule: when the focused pane exits, `refocus` (state/panes.rs) falls back to the last active pane or a neighbour without checking its owner, so a human's next keystrokes can reach an agent-owned pane they did not choose. Left as is for now (raised in PR #3 review, CWE-668); when the status bar is implemented it will notify the human of this fallback so they do not type into the new pane unaware.
- Nothing a client or pane does may crash or stall the server: malformed messages close one connection, full queues drop or defer, every failure is logged.
- Code is written for public release: typed errors, no unwrap outside tests, documented public items, comments that explain why rather than what, and design decisions recorded here or in docs/architecture.md rather than in code comments.
