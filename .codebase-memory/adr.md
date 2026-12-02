## PURPOSE
flummux is a tmux-like terminal multiplexer in Rust with first-class MCP support, so AI agents can drive it (open sessions and panes, type, read output) under a safe-by-default policy. Targets macOS and Linux only; configuration is TOML. Intended for public release. The agreed design baseline is docs/architecture.md; this ADR records the decisions and trade-offs behind specific implementation choices that the code itself no longer explains.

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
Client, server and (planned) MCP bridge never depend on each other; only on leaf crates. The server is a single state task that owns all state and handles one message at a time; connection, PTY reader and writer tasks talk to it over bounded channels.

## PATTERNS
- Every state change is a `Command` with an `Actor`, dispatched through `State::dispatch`, the only caller of `policy::check`.
- The state loop never awaits a send to a peer: client outboxes and pane request queues get `try_send` only. A full client outbox drops frames and forces a full redraw later; `Detached` that cannot be queued drops the client instead.
- Front ends are thin: the server composes per-client frames and sends cell diffs; the client only paints.
- Trait seams (`Screen`, `PaneSpawner`, `PaneReader`/`PaneWriter`) exist for tests and to keep third-party types confined.

## TRADEOFFS
- Wire framing (codec): each message is written as one buffer (4-byte big-endian length followed by the postcard body) with a single `write_all`, instead of two writes. Postcard encodes enum variants by index, so variant order is wire format; the handshake variants are frozen at index 0/1 so mismatched peers can always reject each other cleanly.
- PTY allocation (flummux-pty open.rs): `/dev/ptmx` is opened directly with `O_RDWR | O_NOCTTY | O_CLOEXEC` rather than through `rustix::pty::openpt`. On Linux this is what `openpt` does anyway; on macOS `openpt` goes through `posix_openpt`, which cannot set `O_CLOEXEC`, and setting it afterwards would leave a window in which another thread's fork inherits the master.
- Prefix key (keys.rs): a key after the prefix that has no binding is swallowed, as tmux does, so a mistyped binding never leaks a stray byte into the pane. `C-b ESC ESC [A` is Meta-arrow (as tmux).
- Server single-instance lock (listener.rs): `flock` rather than `fcntl` record locks. An `flock` belongs to the open file description, so even a second server inside the same process is refused; fcntl locks are per process and would let it through. The lock file is never deleted (deleting it would let another server lock a fresh inode while this one holds the old).
- Socket permissions (listener.rs): the socket is bound with the process umask's mode and then chmod'ed to 0600, rather than tightening the umask around `bind`. The brief window is harmless because the socket lives in a 0700 directory only the owner can enter, and the umask is process-wide and inherited by panes, so changing it would leak into every pane started afterwards.
- Signal handlers (listener.rs): SIGTERM/SIGINT/SIGHUP handlers are installed synchronously in `serve` before the socket is bound, not inside the spawned forwarding task, so no client can ever reach a server that a SIGTERM would still kill outright. SIGHUP is handled (and ignored) rather than set to SIG_IGN, because an ignored disposition survives exec and panes would ignore their own hang-up.
- Scrollback disabled and combining marks capped (server screen module): alacritty_terminal 0.26.0 stores every zero-width mark it is fed, so one pane could grow daemon memory without bound. The server trims each visible cell to MAX_ZEROWIDTH marks after every read (`cap_zerowidth`), and scrollback is set to 0 because history is out of the cap's reach. A dev build of alacritty_terminal is confirmed (2026-12-02) to fix the upstream issue; once a stable release with the fix is pinned, remove `AlacrittyScreen::cap_zerowidth` and `convert::cap_zerowidth` and re-enable scrollback (needed for copy mode, milestone 5).
- One-column panes: non-ASCII output is reduced to `?` in a one-column grid because alacritty_terminal indexes out of bounds when a double-width character is printed there.
- Colours in the client are written as raw SGR rather than with crossterm's colour commands, which emit nothing when the host sets NO_COLOR; a multiplexer must relay its children's colours regardless.
- split-window (state/panes.rs) splits a clone of the window's layout to learn the new pane's size, and only after the new pane's process has started does it install the clone, unzoom and move focus. A failed spawn therefore changes nothing: no layout change, no Resize queued, zoom kept. The new pane's id is predicted with `next_pane_id` because `spawn_pane` assigns that same id and uses it up only on success.
- select-pane / select-window / resize-pane / zoom-pane (state/arrange.rs, state/windows.rs): targets are resolved before anything changes, so an error (unknown window or pane, no last pane/window, missing index) leaves state, zoom and last_window untouched. Selecting the pane or window that is already active is a successful no-op: it keeps the zoom, does not touch last_* and does not mark the session dirty. Next/Previous windows step in index order (not id order), wrapping; Towards with no neighbour and Next/Previous in a one-pane window select the current pane rather than erroring, so a key binding never reports an error for a harmless move. resize-pane unzooms whenever it succeeds, even when the pane has no border on that axis and nothing moves (tmux's resize-pane unzooms the same way). zoom-pane on a one-pane window returns `zoomed: false` and changes nothing; the zoomed view is the active pane alone over the window's whole rect with no separators, and only that pane's PTY is resized to the window.

## PHILOSOPHY
- Safe by default: agents may create sessions and type only into panes they created; anything destructive needs an explicit [dangerous] config table. Shell commands an agent types are not filtered (any filter is defeatable).
- Agents may not move a human's focus: select-pane and select-window decide where a human's keystrokes go, so a pane an agent can read (or created) could capture them, including passwords. They are treated like client control (denied in safe mode, allowed only when listed under [dangerous]). split-window and new-window stay safe, but with focus: true the actor also needs select-pane / select-window permission, checked in `dispatch` before anything changes (`Command::focus_kind`).
- Nothing a client or pane does may crash or stall the server: malformed messages close one connection, full queues drop or defer, every failure is logged.
- Code is written for public release: typed errors, no unwrap outside tests, documented public items, comments that explain why rather than what, and design decisions recorded here or in docs/architecture.md rather than in code comments.
