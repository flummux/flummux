# flummux architecture

Status: agreed baseline (2026-12-01). Changes to anything in this document are
design decisions and should be discussed before implementation.

## Goals

flummux is a terminal multiplexer written in Rust. It runs inside any terminal
emulator, as tmux does, and has first-class MCP support so that AI agents can
drive it: open sessions, windows and panes, type into panes, and read their
output.

1. **tmux-like daily use.** Sessions survive detach/reattach; windows, split
   panes, a prefix key, copy mode and a status bar. tmux muscle memory should
   mostly carry over. It does not need to be a 1:1 clone.
2. **First-class MCP.** Agents are real clients of the multiplexer, subject to a
   policy that is safe by default.
3. **Publishable quality.** The code is intended for public release. See
   [`AGENTS.md`](../AGENTS.md) for the enforced quality rules.

### Non-goals

- Being a terminal emulator.
- Windows support. Only macOS and Linux are targeted.
- Reading `.tmux.conf`. Configuration is TOML.
- Filtering the shell commands an agent types into a pane (see [Safety](#safety)).

## Processes

All roles are one binary, `flummux`, talking to one server over one Unix
socket protocol.

```
                    ┌──────────────────────────────┐
 flummux (TUI) ───► │                              │
 flummux <cmd> ───► │   flummux server (daemon)    │ ──► PTYs ──► shells
 flummux mcp   ───► │  sessions/windows/panes,     │
   ▲                │  VT state, layouts, policy   │
   └─ agent (stdio) └──────────────────────────────┘
```

| Role | Lifetime | Responsibility |
|---|---|---|
| **Server** | Long-lived daemon, auto-started on first use | Owns the PTYs, each pane's terminal state, the layouts and policy enforcement. |
| **TUI client** | While attached | Raw-mode terminal I/O. Sends input to the server and draws the frames it receives. |
| **CLI command** (`flummux split-window -h`, …) | One request | Scripting, like tmux commands. Runs as the human who owns the socket. |
| **MCP bridge** (`flummux mcp`) | While the agent is connected | Speaks MCP over stdio to the agent and the flummux protocol to the server. |

The socket lives in a per-user runtime directory (`$XDG_RUNTIME_DIR` or
`$TMPDIR`) with `0700` permissions. Access to the socket is the authentication
boundary, the same model tmux uses. A named-socket option (like `tmux -L`)
allows several independent servers.

## The command layer

Everything that changes multiplexer state is a `Command`, dispatched through a
**single** entry point in the server. That covers keybindings, CLI commands,
config-driven actions and MCP tools.

Every command carries an **actor**:

```rust
enum Actor {
    Human { client: ClientId },
    Agent { id: AgentId, origin_pane: Option<PaneId> },
}
```

Consequences:

- **Policy is enforced in exactly one place.** No front end can skip the check.
  It restricts only the `Agent` actor: key bindings and the command line
  dispatch as `Human`, MCP tools as `Agent`.
- **MCP tools are thin.** A tool is a schema plus a mapping to a `Command`. The
  tool layer depends only on the command layer, never on the transport. This
  keeps a future non-stdio transport possible without designing for it now.
- **Parity.** Anything a human can do, an agent can do if policy allows, and
  the reverse.
- **Attribution.** Agent-originated changes can be shown in the UI (for
  example by marking panes an agent created or is typing into) and logged.

## Workspace layout

| Crate | Responsibility |
|---|---|
| `flummux-protocol` | IPC message types, version handshake, framing. Small and stable. |
| `flummux-server` | Session/window/pane model, layout tree, PTY management, terminal state, command dispatch, policy. |
| `flummux-client` | TUI client: raw mode, input decoding, rendering frames to the host terminal. |
| `flummux-mcp` | MCP tool definitions mapped onto `Command`s, using the official `rmcp` SDK. |
| `flummux-config` | Finding, reading and deserialising the TOML file (serde + `toml`); defaults, the shape of every table, and the action-to-command table that flattens both binding layers into key/command-string specs. It does not know what a key name or command line means: the server owns that vocabulary and resolves the config into its settings. |
| `flummux-pty` | PTY allocation and spawning a pane's child on it. The only crate allowed `unsafe`, in three blocks (see below). |
| `flummux-term` | The terminal emulator: parses a pane's output with `vte`'s parser into a screen of protocol cells with scrollback, reflow on resize and synchronized updates. |
| `flummux` (bin) | CLI entry point that selects the role. |

Dependency direction:

```
                 flummux (bin: composition root)
               /        |          \
   flummux-client  flummux-server  flummux-mcp     ← independent of each other
               \        |          /
   flummux-protocol  flummux-config  flummux-pty    ← leaves

   flummux-server ──► flummux-term ──► flummux-protocol   (the server's emulator)
```

The client and MCP bridge depend only on `flummux-protocol`. The server also
depends on `flummux-config`, `flummux-pty` and `flummux-term`. `flummux-term`
depends only on `flummux-protocol`, whose cell types it uses. The front ends
never call into the server's code or each other's: they talk to the server
over the socket. These rules, plus the confinement of `vte` and
`unicode-width` to `flummux-term` and of `rmcp` and `crossterm` to their
crates, are checked in review.

## Key technical decisions

### Terminal emulation: `flummux-term` behind our own trait

Each pane's PTY output is parsed into a screen grid with scrollback by
`flummux-term`, our own emulator. It drives `vte`'s low-level parser, so it
owns the meaning of every sequence. Every count is clamped to the screen
before any work, so one sequence costs O(screen area): REP in insert mode,
for one, writes about two screens of cells. ED 3 and RIS, which drop the
history, cost O(history). The server
wraps it in an internal `Screen` trait: **no `vte` type appears outside
`flummux-term`, and no `flummux-term` type outside the server's `screen`
module**. The renderer, copy mode and the MCP "read pane" tool all go through
`Screen`.

`flummux-term` replaced `alacritty_terminal`. Golden files, written from
alacritty before it was removed, pin the behaviour they shared; the places
where `flummux-term` deliberately differs are tested directly.

**Known limitation.** The bound is per sequence, not per read. Most
sequences that touch the whole screen (erases, DECALN, scrolls) share one
blank row across the rows they clear, so they cost O(rows), but REP writes
every cell it repeats. One read of hostile output can then cost
O(area × sequences in the read), and it runs in the single state task. A
64 KiB read of `ESC[H ESC[65535b` repeated takes about 0.1 s at 80×24, 0.7 s
at 200×60 and 4 s at 500×200 (release build; 5.3 s with a wide character),
so a very large pane can stall the server for seconds. The planned fix is a
per-feed work budget: `flummux-term` stops a feed once it has written a
budget of cells and keeps the rest (vte 0.15's `advance_until_terminated`
allows this), the server feeds each pane's backlog in turns with its other
work, and a pane's reader stops reading while it has a backlog.

**Scrollback memory.** A cell is 24 bytes: its combining marks sit behind a
thin pointer that is null when there are none; a cell that has marks also
allocates 16 bytes plus 4 per mark. History lines keep their cells
only up to the last non-blank one (a cell equal to `Cell::default()` with no
wrap end), and empty lines share one row. Reflow pads lines back to the width
while it runs, so a resize briefly holds every line at full width. Measured
with a counting allocator, 24-row panes, bytes per line of history:

| Pane | Before | After |
|---|---|---|
| `Cell` size | 40 B | 24 B |
| 80 columns, 2000 lines, full-width lines | 3,309 B (6.63 MB) | 2,015 B (4.03 MB) |
| 80 columns, 2000 lines, 40-character lines | 3,309 B (6.63 MB) | 1,055 B (2.11 MB) |
| 200 columns, 1000000 lines, full-width lines | 8,095 B (about 8.1 GB) | 4,888 B (about 4.9 GB) |
| 200 columns, 1000000 lines, 40-character lines | 8,095 B (about 8.1 GB) | 1,048 B (about 1.05 GB) |

### PTYs: the `unsafe` exception

`unsafe` is forbidden in every crate except `flummux-pty`, and there it is
confined to three small blocks: two in `src/spawn.rs` and one in
`src/foreground.rs`.

1. A pane's child must be a session leader with its PTY as the controlling
   terminal, so that job control, `SIGHUP` on close and `SIGWINCH` on resize
   work. That has to happen in the child between `fork` and `exec`, which on
   stable Rust needs a `pre_exec` hook, and registering one is `unsafe`. The
   hook makes two raw, async-signal-safe syscalls (`setsid` and `TIOCSCTTY`).
2. Registering the PTY master with tokio's reactor. Tokio deprecated the
   checked `AsyncFd::new` as unsound without I/O safety, and its replacement,
   `AsyncFd::register`, is `unsafe`: the descriptor must stay open and
   unchanged for the `AsyncFd`'s life. An `OwnedFd` owned by the `AsyncFd`
   meets that.
3. Naming the foreground process of a PTY, on macOS alone: `proc_name(3)` is
   the only call that names an arbitrary pid there, and it is a C function. The
   block hands it a live, writable stack buffer and its length. Linux reads
   `/proc/<pid>/comm` with `std::fs`.

Everything else (opening the PTY, `termios`, sizes) uses `rustix`'s safe
wrappers. The quality gate checks the confinement: every other crate root has
`#![forbid(unsafe_code)]`, and the word `unsafe` appears nowhere else in
`flummux-pty`.

### Rendering: the server composes, the client paints

Attached clients can have different sizes. For each client, the server lays out
that client's view (panes, borders, status bar) into a cell grid and sends only
the cells that changed since the last frame. The client turns those cells into
escape sequences for the host terminal with `crossterm`. Clients stay thin and
hold no layout logic.

Round-trip tests in the `flummux` crate check the two halves together: they feed output to a pane's emulator, paint every frame the server would send, feed the painted bytes to a second emulator and compare the screens cell by cell and the cursor. The server's `LonePane` and the client's `FramePainter` exist only for them, take and give only bytes and protocol types, and reach no server or client state.

The client paints on a dedicated thread that is the only writer to the host
terminal. The loop that forwards input hands it two slots: the unpainted
frame, into which newer frames are folded so it never holds more than one
screen of cells, and the latest host modes. A terminal that stops reading
never holds up input or a detach, and the client's pending output stays
bounded however long the stall lasts. One path is left as it is: after a stop
signal, if the terminal never reads again, the paint thread stays blocked in
its write and cannot be joined; the client restores the terminal's termios
state and exits, and the thread ends with the process.

### Concurrency: tokio, with an actor owning the state

`rmcp` requires `tokio`, and we use it throughout.

- One task owns all multiplexer state (sessions, windows, panes, layouts) and
  handles messages one at a time. This state needs no locks.
- Each PTY reader and each client connection is a separate task that sends
  messages to the state task.
- Blocking work (PTY syscalls if needed) runs off the async runtime.

This rules out a whole class of deadlock and race bugs.

### MCP transport: stdio bridge

Agent hosts launch `flummux mcp` as a subprocess (`{"command": "flummux",
"args": ["mcp"]}`). The bridge connects to the server over the Unix socket.

- Supported by every MCP client.
- No network port. The socket's file permissions are the access control.
- One bridge per agent gives each agent its own identity.
- An agent running inside a flummux pane inherits `FLUMMUX_PANE`, so tools such
  as "split the pane I'm in" need no setup.

**Constraint:** in the bridge, stdout carries only MCP messages. Logging goes to
stderr or a file. This is enforced by lint (see `AGENTS.md`).

## Safety

Agents can do two different kinds of thing, and they are governed separately.

### 1. Multiplexer actions

Examples are splitting a pane, opening a window, resizing, killing a pane or
killing a session.

- **Safe by default:** non-destructive actions are allowed to agents.
- **Dangerous actions** (client control such as detaching, and moving a
  human's focus by selecting a pane or window) are denied until the user lists
  them in `[agents] allow`. Moving focus redirects a human's keystrokes, so it
  is treated like controlling a client.
- The kinds are `new-session`, `split-window`, `new-window`, `resize-pane`,
  `zoom-pane`, `scroll-pane` and `break-pane` (safe), and `attach-client`,
  `detach-client`, `resize-client`, `select-pane`, `select-window`,
  `kill-pane` and `display-message` (dangerous). `break-pane` that moves focus
  also needs `select-window`. Text on a human's screen could pass for
  flummux's own, so `display-message` is dangerous. `if-pane-command` has no
  kind: the branch that runs is checked.
- The CLI (`flummux <command line>`) dispatches as the human who owns the
  socket, whatever pane it names, so it is not subject to `[agents]`. Every
  pane has `FLUMMUX` and `FLUMMUX_PANE` in its environment, so a shell in a
  pane, an agent's shell tool included, can run `flummux kill-pane` or name
  another pane through `FLUMMUX_PANE`. `[agents]` governs the MCP bridge; what
  an agent's shell may run is the agent's own permission system's job. See
  [what the policy does not cover](configuration.md#what-the-policy-does-not-cover).
- Allowing a dangerous action produces a warning whenever the config is
  loaded, unless `warning = false`. `request` asks for the user's confirmation,
  which is denied until the prompt exists. `deny` refuses a kind outright.
- Agents may never run `source-file` unconfirmed, because a reload can change
  this policy. It is denied by default, `request` is accepted and `allow` is a
  config error.

### 2. Typing into panes

This is a separate permission, `input` in `[agents]`:

- `"own-panes"`: only into panes the agent created itself (the default)
- `"confirm"`: own panes, and others after the user confirms
- `"any"`: unrestricted (produces the warning)

flummux does **not** try to filter the *shell commands* an agent types.
Aliases, scripts, `eval` or typing one character at a time defeat any such
filter, so a deny-list would give a false sense of security. Command-level
safety is the job of the agent's own permission system.

The config shape is one table; see [configuration.md](configuration.md) for
the full reference:

```toml
[agents]
allow = ["select-pane"]            # dangerous kinds here trigger the warning
request = []                       # needs the user's confirmation
deny = []                          # refused, even kinds agents have by default
input = "own-panes"                # "own-panes" | "confirm" | "any"
warning = true                     # warn when agents are granted dangerous actions
```

## Milestones

1. **Server, a single pane, attach and detach (done).** Proves the PTY
   handling, terminal state, protocol and rendering work end to end.
2. **Windows, splits, layout tree, prefix key, tmux-style default keybindings
   (done).**
3. **TOML config (done):** keybindings, options, policy sections.
   - **3.2, tmux parity (done):** `if-pane-command` and `send-keys`,
     `[root-bindings]`, `escape-time`, the mouse, focus events, scrollback
     with `history-limit` and the wheel, `kill-pane`, `break-pane`,
     `display-message` and the reload result, tmux's short command names, and
     the first slice of the CLI (`flummux <command line>`, used by the Neovim
     plugin in `contrib/nvim`).
   - **3.3, flummux-term (done):** our own terminal emulator in place of
     `alacritty_terminal`, with synchronized updates (mode 2026) held for at
     most 150 ms, coalesced rendering under heavy output, and each client
     frame painted as one synchronized update.
4. **CLI commands and the MCP bridge**, with policy enforcement and attribution
   of MCP agents. The CLI already runs any parseable command line except
   `detach-client` and `send-prefix` as the human who owns the socket
   (milestone 3.2); this milestone adds scripting-oriented commands and the
   agent path.
5. **Copy mode, status bar, scrollback search, `choose-tree` and `join-pane`,
   polish.**

Each milestone gets its own detailed plan before implementation starts.
