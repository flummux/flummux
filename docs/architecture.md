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
2. **First-class MCP.** Agents are real clients of the multiplexer. A
   policy limits what they do through flummux's tools; it is a precaution, not a
   sandbox.
3. **Publishable quality.** The code is intended for public release. See
   [`AGENTS.md`](../AGENTS.md) for the enforced quality rules.

### Non-goals

- Being a terminal emulator.
- Windows support. Only macOS and Linux are targeted.
- Reading `.tmux.conf`. Configuration is TOML.
- Filtering the shell commands an agent types into a pane (see
  [Safety](#safety)).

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
| **CLI command** (`flummux split-window -h`, …) | One request | Scripting, like tmux commands. Runs as the human who owns the socket, and is refused to an agent's processes unless `[agents] command-line` allows them. Writes what the command outputs to stdout, as it is, and its error to stderr. |
| **MCP bridge** (`flummux mcp`) | While the agent is connected | Speaks MCP over stdio to the agent and the flummux protocol to the server, starting the server if needed. It offers one tool for each action an agent can take (splitting, creating, selecting, resizing, zooming, scrolling, breaking, joining, laying out, swapping, rotating, killing, respawning, highlighting and renaming panes, windows and sessions, showing a message, asking the person a question, waiting for it again and taking it back, saying what it is doing, detaching clients, setting a session's options, stopping the server and sourcing a file), plus `send-keys`, `capture-pane`, `wait-for-output`, the three listings and the paste buffer tools (`set-buffer`, `paste-buffer`, `delete-buffer` and `list-buffers`). Built only with the `mcp` feature, on by default. |

The socket lives in a per-user runtime directory (`$XDG_RUNTIME_DIR` or
`$TMPDIR`) with `0700` permissions. Access to the socket is the authentication
boundary, the same model tmux uses. A named-socket option (like `tmux -L`)
allows several independent servers.
The first client that finds no server starts one; a lock file next to the
socket makes sure only one of several racing starts serves.
One function of the binary, `Server::choose`, decides which server a command
uses: the one `-L` names, else the one `$FLUMMUX` names, else `default`. Only a
server named by `-L` or by default can be started. So a client run in a pane
without `-L` uses the pane's server and starts none: if that one is gone, the
client fails. Attaching is refused when the chosen server is the one `$FLUMMUX`
names, as it could draw a session inside itself. The server exits
once its last session has ended and no client is connected, or when
`kill-server` or a SIGTERM stops it, and a client that connected just as it
decided to exit, whose `Hello` is dropped unanswered, connects again, starting
a new server if it may. It tries five connections at most, as the next server
may be exiting too.
A server has 5 s to answer the `Hello`, the same time it gives a client to send
one. After that the client gives up with an error that names the socket. It has
sent no request by then, and it neither connects again nor starts a server: the
silent one still holds the name.
A stopping server closes its listener first and frees its name (the socket and
the lock) last, up to 2 s later. A server started in between finds the lock held
and exits with success, so the client that started it starts another, at most one
every 100 ms, until one answers or 5 s have passed since the first. A server
seen to fail is reported at once, and an error that ends it once its log is open
is logged there.
A client that starts a server holds the other end of a pipe that is that
server's stdin, and closes it once it is connected to any server, or by ending.
A server started so checks the pipe when it has the lock, before it listens, and
exits with success if it is closed. So one that lost a race and gets the lock
only once the winner has gone does not serve: nobody would come. While it serves
it watches the pipe. Once that closes, the server accepts every connection made
until then, one of which may be the starter's with its `Hello` still to come,
and exits if it has no session and no client and none of those connections
becomes one. So a client killed while it starts a server leaves none behind. A
server started by hand watches nothing, and runs on while it is empty.

Before it starts a server, the client loads the configuration as the server
will, so that an error in the file, or what the file warns about, reaches the
user's terminal: a server has none. The server then loads it again for itself.
Both, and `source-file`, use the server crate's `ConfigLoader`, which holds
where to look, the home directory, `$SHELL` and the environment that the
formats of the config may name. The binary fills it in once in
each process, from `-f` and that process's environment, and the server keeps its
own for later reloads. The server is started without the client's `FLUMMUX` and
`FLUMMUX_PANE`, because they name a pane of another server.

The TUI client reads keys from its stdin and draws on its stdout, so attaching
is refused when either is not a terminal, before a server is started or
connected to. tmux checks only its input and draws on that terminal whatever
its stdout is; flummux draws on stdout, so attaching with it redirected would
take over the keyboard and show nothing. A client whose input ends ends too, as
one whose terminal hung up: it could never be typed at again.

## The command layer

Everything that changes multiplexer state is a `Command`, dispatched through a
**single** entry point in the server. That covers keybindings, CLI commands,
config-driven actions and MCP tools.

Reads are commands too: listing sessions, windows, panes and paste buffers and
capturing a pane go through the same entry point, so the policy that governs what an agent
may read lives in the same place.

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
  dispatch as `Human`, MCP tools as `Agent`. One question comes before any
  `Command`: whether the process behind a command line may use it at all,
  which `State::authorize_command_line` asks the same policy module (see
  the CLI under [Safety](#1-multiplexer-actions)). `Command::checks` lists everything
  the policy is asked about a command: its own kind, and whatever else it does
  (moving focus, unzooming a window, touching a paste buffer, ending a session,
  adding a pane). It names every command, so a new one does not compile until
  it says which checks it needs.
- **MCP tools are thin.** A tool is a schema plus a mapping to a typed agent
  request, which the server turns into a `Command`. The tool layer depends only
  on those request types, never on the transport. This keeps a future
  non-stdio transport possible without designing for it now.
  The time range of a highlight and of a wait, and the default time beside
  each, are constants of `flummux-protocol`. The server checks the ranges. A
  front end checks them earlier for a better error: a tool names its own
  argument, in seconds, and a key binding with a bad value fails when the
  configuration is loaded.
- **Parity is a goal, not yet a fact.** Anything a human can do, an agent
  should be able to do if policy allows, and the reverse. What `[agents]`
  denies or asks about is policy, not a gap. Two kinds of command are not gaps
  either: one that serves a person's own keys or screen (`attach`,
  `send-prefix`, `switch-client -T`, `display-panes`, `next-agent`,
  `choose-tree`), and one whose answer an agent gets from a listing
  (`has-session`, `if-pane-command`). These differences remain.

  Only an agent can:
  - get back the id of the pane or window that `split-window`, `new-window` or
    `break-pane` creates: a person's commands print nothing;
  - show a message on every client of a session: a person's `display-message`
    reaches one client;
  - wait for a pane's output (`wait-for-output`);
  - report what it is doing (`report-state`), for the pane it runs in;
  - list which agent created a pane or wrote a paste buffer, and whether the
    server named the buffer.

  Only a person can:
  - use copy mode (`copy-mode`, `send-keys -X`);
  - move a client to another session (`switch-client -t`);
  - detach one client (`detach-client`): an agent's `detach-client` detaches
    every client of a session;
  - move a pane into a new window of another session (`break-pane -s`): an
    agent's `break-pane` keeps the pane's session;
  - choose the index a new window gets (`new-window -t SESSION:INDEX`);
  - use a session if it exists and create it if not, in one step (`new -A`);
  - go back to the window used before (`last-window`): an agent's listing does
    not say which it was;
  - apply a window's last preset layout again (`select-layout` with no name);
  - use formats in `display-message` and in a start directory (`-c`);
  - read the directory a pane is in (`pane_current_path`), which an agent's
    `list-panes` does not give;
  - paste as they are the control characters that a paste makes visible
    (`paste-buffer -S`): an agent's paste always makes them visible, and
    `send-keys` types them;
  - read a session's user options, which an agent can set but not read,
    whether a window is highlighted (`window_highlight_flag`), when a
    session was last used (`session_activity`) and which agent runs in a pane
    and in what state (`pane_agent`, `pane_agent_state`, `pane_agent_since`,
    `window_agent_state`): an agent's listing does not say;
  - read what agents did (`list-agent-activity`).
- **Attribution.** Agent-originated changes are shown and logged. A pane an
  agent created keeps a `pane-highlight-colour` border, a pane an agent types
  into pulses for 3 s, and every agent command is logged with the agent,
  kind, target and verdict. A highlight someone asks for
  (`highlight-pane`) is drawn in `highlight-pane-colour` on a timer of its own,
  under the activity pulse and in place of the steady mark on the pane's own
  border. On a border cell two panes share, a request shows only where no
  other pane's mark would be drawn: marks meet as they would without any
  request (the later pane wins), and of two requests the later pane wins. So
  a request never hides typing or another pane's mark, and may itself
  be partly hidden next to a marked pane.
- **History.** The server also keeps what agents did in memory
  (`state/agent_history.rs`): each command and how it went, a command that needs
  a confirmation as one entry that is updated, how a question ended, a command
  line refused to an agent or to a process that may be one, and agents coming
  and going. A state report that was simply allowed is left out: agents send
  them all the time, and they would push out the rest. The log stays the lasting
  record. An entry holds the agent's id, label and origin pane, kinds, ids and
  the server's own words, never what an agent typed, wrote or asked, nor what a
  person answered: a failure is kept without its error, since errors quote. The
  same event in a row is one entry with a count. A refusal the server can match
  to no agent is kept under none. An agent has at most 200 entries, those of no
  known agent have 200 between them, and all have 2,000. When those are full,
  the oldest entry of an agent that has left or of no known agent goes, else the
  oldest of the agent with the most, so a busy agent does not push out a quiet
  one.
  `list-agent-activity` shows it, oldest first, by agent or only what was
  refused, after a line that counts what was dropped. The state makes a row of
  each entry, a time and a finished text, so the history's own types stay in the
  state. `choose-tree -A` shows it too, for the agents of one pane and newest
  first. For that view the history counts its changes, which tells the view when
  it is stale, and each entry has a serial number, the count when it was last
  recorded, by which the view keeps its place. The listing's local times are
  written off the state task (a time zone lookup can read files), and the reply
  waits in the pending registry until the text is back. The
  command's kind is `agent.activity`. No agent tool has it, and nothing clears or
  changes the history.

A client's key table is state too. Which table its next key is looked up in (the
prefix table after the prefix, a table declared under `[key-tables]`, or the
root table between keys) is switched by `switch-client -T`, a `Command` of kind
`client.switch`, so a binding in a branch of an `if-pane-command` can switch it
as a key can. A client's read is therefore decoded one action at a time, in
`state/events/input.rs`, which holds the path from the bytes read to the command
run; `state/aim.rs` turns a binding into what it does, for a key, a command line
and a `choose-tree` template alike: a command to run, several to run in order, a
question to ask the person, or nothing. That conversion names every binding, so
one that is left out does not compile, and a caller that cannot ask reports an
error. The target of a binding (its `-t`, or the `-s` of `detach-client`), what
it prints and the client a command line runs it for are decided the same way,
since a binding left out of those would act on the wrong thing or show nothing,
without an error. The target is decided for each variant of a group with a type
of its own too, such as the paste buffer commands.
The server asks
`State::taker` what takes the client's keys now (`Taker`: the pane, a dead pane
a key closes, the pane numbers, a box, or nobody in the pause after a question
went by itself), decodes one action, acts on it, then decodes the next. So
whatever a key changes (a table, a box or the numbers, copy mode, the focus)
holds for the next key, however the client's input is split into reads: the key
after `C-b r` in one read is read in the table `r` entered, and the keys after
`C-b s` reach the tree it opened. A run of typing for a live pane is one action
however long, as nothing it does changes what takes the next key, so a read
costs time in proportion to its size. The decoder dispatches nothing. Copy
mode's tables, `copy-mode` and `copy-mode-vi`, are built in. While a client's
active pane is in copy mode, `State::base_table` makes the one `mode-keys` picks
the decoder's **base table** (the root table while a prompt, a tree, a warning's
box or the pane numbers are shown, since they take keys before any binding; a
`choose-tree` tree is a box, and its keys-only decoding makes every key typed
without the prefix a root key for it, so it comes before the copy table of the
pane under it), which takes the place of the root table: every byte is decoded,
a key it does not bind is dropped rather than typed, the prefix still wins, and
a repeat window falls back to it (a one-shot table does not: its unbound key
does nothing). The base is set before each action is decoded. A new base takes
effect only between sequences, so every byte is read in the table its sequence
began in. A key begun in the old base ends there. A start bracket begun under
the root table, whose bytes were forwarded as they came, keeps the root table
until it completes, when the pane has it whole (typed, then pasted), or a byte
breaks it off; that byte is the first read in the new base. A bracket held
because its `ESC`, or its `ESC [`, was a key, or because its first part was
swallowed, has reached nothing, so it goes whole to the pane as a paste or, once
given back, is decoded as if typed then, in the base in force and in the state
each byte leaves, and can no longer complete. If a box or the pane numbers go
away while such bytes are held, the bytes held by then are not given back, since
they were not typed for what comes after. A reload or a switch of key table
leaves such bytes held until the deadline they had. A switch to a table other
than the root waits for them, since they were typed before it: once a byte does
not carry the bracket on, or `escape-time` has passed, they are decoded as if it
had not come, and then the client enters the table, where the bytes typed since
the switch are read, held or not. If the bracket completes instead, all of it
goes to the pane and the paste ends the table. A bracket whose bytes were read
as keys of a copy table is over when that key ends. The cost: copy mode entered
from the command line while the client's latest input is the forwarded start of
a bracket, most often a lone Escape, leaves the bytes that carry that bracket on
to the program.

`switch-client -t` moves the client to another session instead of switching its
key table: it dispatches the `AttachClient` that choosing another session
in `choose-tree` does, of kind `client.attach`, both built by
`Command::show_session`. The command always dispatches it, so naming the session
the client shows already is a use of that session, as in tmux, but
`State::attach_client` then draws nothing again and leaves pane numbers up.
A choice in a tree goes through `State::move_to_session`, which leaves the step
out for the session shown: the key that made the choice is a use already. A read
stops after the command too, since the new session's pane may be in copy mode.
Through `State::attach_client` the client leaves the old session by
`State::client_left`, which ends a `destroy-unattached` session it was the last
client of.

A command line has no client of its own, so one that acts on a client takes the
client used most recently of those attached to the session it looks in:
`State::latest_client_of`, the one rule for every such command, except that
`detach-client` without `-s` falls back to the client used last in any session,
as in tmux. It reads the stamp (`ClientEntry::touched`) that
`window-size = "latest"` and the confirmation prompt read, so the three agree on
which client was used last. A client may have moved, and its session may have
been renamed, since it attached, so the server sends the session's name with a
requested detach (`DetachReason::Requested`, protocol 16) for the client to
print as it exits. The client keeps no session name.

Each session keeps the wall-clock second it was last used in
(`Session::activity`), which the format variable `session_activity` shows. It
starts as the time the session was created, and `state/activity.rs` alone
updates it: when a client attaches, and for whatever a client's decoder decodes
(`State::note_input`), before that is acted on, so a key that moves the client
counts for the session it was typed in. As in tmux, this includes the focus
reports and pointer motion that do not make a client the one used last, and
leaves out all but the mouse while a prompt, a confirmation or a question has
the keys (`Taker::asks`). Marking input is no `Command`: like
`ClientEntry::touched`, it records that input came. `State::usage`, the order a
bare attach picks from, is separate, and follows creating and attaching alone.

## Workspace layout

| Crate | Responsibility |
|---|---|
| `flummux-types` | The types that several crates share: what a screen is made of (cells, colours, the cursor, sizes) and how panes are arranged (split axis, direction, preset layout). Depends on no other workspace crate. |
| `flummux-protocol` | IPC message types, version handshake, framing, where a server's socket is and the format of `$FLUMMUX`. Re-exports `flummux-types`. Small and stable. |
| `flummux-server` | Session/window/pane model, layout tree, PTY management, terminal state, command dispatch, policy. Each command's help text is part of its entry in the command-line parser's table. |
| `flummux-client` | TUI client: raw mode, forwarding input to the server undecoded but for the terminal's answers to its own colour query, rendering frames to the host terminal. |
| `flummux-mcp` | The MCP bridge, built on the official `rmcp` SDK. Each tool is a schema plus a mapping to a typed agent request that the server runs as a `Command`. |
| `flummux-config` | Reading and deserialising the TOML file (serde + `toml`). It is told where to look: one file, or a list whose first existing file is used, alone. It also holds the defaults, the shape of every table, and the action-to-command table that flattens both binding layers, and the `[key-tables]`, into key/command-string specs. It does not know what a key name or command line means: the server owns that vocabulary and resolves the config into its settings. |
| `flummux-pty` | PTY allocation and spawning a pane's child on it. The only crate allowed `unsafe`, in eight blocks (see below). |
| `flummux-term` | The terminal emulator: parses a pane's output with `vte`'s parser into a screen of the shared cells with scrollback, reflow on resize and synchronized updates. |
| `flummux` (bin) | CLI entry point that selects the role, and the ordered list of places a config file is looked for. It reads what loading the config needs from the environment, the erase character of the terminal it attaches, and the variables that a session takes from its clients. It lays out the help of every command. |

Dependency direction:

```
                 flummux (bin: composition root)
               /        |          \
   flummux-client  flummux-server  flummux-mcp     ← independent of each other
               \        |          /
   flummux-protocol  flummux-config  flummux-pty

   flummux-server ──► flummux-term ──► flummux-types    (the server's emulator)
   flummux-protocol ──► flummux-types                   (re-exports it)

   leaves: flummux-types, flummux-config, flummux-pty
```

The client and MCP bridge depend only on `flummux-protocol`. The server also
depends on `flummux-config`, `flummux-pty` and `flummux-term`. `flummux-term`
depends only on `flummux-types`, whose cell types it uses. `flummux-protocol`
depends only on `flummux-types` and re-exports it, so the server and the front
ends name the shared types through the protocol. The front ends never call
into the server's code or each other's: they talk to the server over the
socket. The front ends here are the client and the MCP bridge. The binary, as
the composition root, also reads two things from the server crate without a
running server: the config check before it starts one, and the table of
commands with their help. These rules, plus the confinement of `vte` and
`unicode-width` to `flummux-term` and of `rmcp` and `crossterm` to their
crates, are checked in review: CI does not check them, and a reviewer reads
each crate's `Cargo.toml` against them.

`fuzz/` is a `cargo fuzz` package outside the workspace, with its own
lockfile, so `cargo deny` does not cover it. Each target
calls the `fuzz` module of its subject crate, which is test support and not
supported API, and which `cargo test` also runs over the committed seeds. The
input reader and the seed runner that the targets share are the `fuzz` module
of `flummux-types`. The emulator target sits on `flummux-term` itself because
its invariants live below the public API.

### The `mcp` feature

The binary's `mcp` feature is on by default. It gates everything the bridge
needs and nothing else: the dependency on `flummux-mcp` (and so on `rmcp`), the
code in the binary that runs it, and what that code alone needs. Without it
`flummux mcp` still parses and fails with a message saying the build has no
MCP support.

Outside the feature are the `Actor::Agent` path, `[agents]`, attribution and
the agent wire messages. They live in the server and the protocol, so the
config and the wire format are the same in both builds, and a server built
without the feature still serves a bridge from a full build. End-to-end tests
that drive the bridge are compiled only with the feature. CI checks both
builds, and that the one without the feature lists no `rmcp`.

## Key technical decisions

### Terminal emulation: `flummux-term` behind our own trait

Each pane's PTY output is parsed into a screen grid with scrollback by
`flummux-term`, our own emulator. It drives `vte`'s low-level parser, so it
owns the meaning of every sequence. Every count is clamped to the screen
before any work, so one sequence costs O(screen area): REP in insert mode,
for one, writes about two screens of cells. ED 3, which drops the history,
costs O(history). The server
wraps it in an internal `Screen` trait: **no `vte` type appears outside
`flummux-term`, and no `flummux-term` type outside the server's `screen`
module**. The renderer and `capture-pane` (from the command line or an agent)
go through `Screen`, and so does copy mode, through `Screen::freeze`: a frozen
copy of the history and screen (`FrozenLines`, wrapping `flummux-term`'s
`Scrollback`) whose rows are shared with the terminal through `Arc` until the
terminal writes to one. Copy mode's own logic, in the server's `copy` module,
sees only `FrozenLines` and the shared cells. Positions in it are lines of the
copy, so a selection stays on its text whatever the pane prints, evicts or
clears, and a resize does not reflow it.

`flummux-term` replaced `alacritty_terminal`. Golden files, written from
alacritty before it was removed, pin the behaviour they shared; the places
where `flummux-term` deliberately differs are tested directly.

A row left by wrapping is joined to the next one: they become one line when
the pane widens, and copy mode reads across them with no line end. The join ends
when the next row is scrolled away, and, as in tmux, when it is deleted or when
one sequence clears all of it (EL, ED, ECH, DCH or DECCOLM), so what a program
then draws there, such as a shell's prompt, never joins the output above.
Overwriting the row, or erasing part of it, keeps the join.

The join also ends when rows scroll up inside a region and the next row, below
the region, stays where it is: a line feed on the region's bottom row, SU or DL.
The blank row that comes between them is then a line of its own. tmux ends the
join there only for DL. After a line feed or SU it keeps the blank row when the
pane widens, but joins it to the line above in copy mode, and joins text drawn
on it later. A line that itself wraps on the region's bottom row goes on on the
row that scrolls in, and stays joined.

A character printed in the last column leaves the cursor past it, as in tmux:
the next one goes to the next row, and clearing to the end (ED 0, EL 0),
erasing, inserting or deleting characters there leaves the row as it is, so the
corner of a box as wide as the pane stays. A tab there does nothing, and a tab
back (CBT) starts from the last column and cancels the wrap. A backspace (BS) or
a cursor left (CUB) steps back from past the column, so one step lands on the
last character. With wrap mode off the cursor is on the last character instead,
so clearing, erasing, inserting and deleting act on it, and BS and CUB step left
from it.

Clearing and editing there differ from tmux in three cases. A cursor restored to
that place, by DECRC or by leaving the alternate screen, is past the column
again, so its row is kept where tmux erases the last character; if the pane was
widened in between, what is right of that character is cleared or moved, as in
tmux. The wrap mode in force at the erase decides, not the one when the row was
printed. And with wrap mode off, a wide character in the last column is erased
whole, where tmux keeps it. In the last two, EL 0 can remove a character that
tmux keeps, which is a known defect:
[#347](https://github.com/flummux/flummux/issues/347). The first two hold for BS
and CUB as well: after a restore that puts the cursor past the last column
again, at the same width or in a pane narrowed in between, or when wrap mode was
switched on after the row was printed, one step lands on the last character,
where tmux lands on the one before it. When wrap mode was switched off after the
row was printed, it is the other way round.

The cursor report (DSR 6) takes the cursor to be on the last column and gives
that column, where tmux takes it to be past it.

Moving the cursor up or down by a count (CUU, CUD, CNL, CPL and VPR) stops at a
scroll margin, as in tmux: up at the top margin when it starts there or below,
down at the bottom margin when it starts there or above, and otherwise at the
screen's edge. So a program run above a row that another one reserved, as apt
does for its progress bar, does not reach that row with these moves. CUP and VPA
still can, unless origin mode is on: they then count from the top margin and
stop at the bottom one. Origin mode does not change where the moves by a count
stop. tmux ignores VPR, which here moves as CUD does.

**Characters that share a cell.** An emoji made of several characters takes one
cell and its spacer, two columns, as in tmux 3.8a. The first character is the
cell's own and the others are its marks, at most 16 of them. A character
printed joins the cell just before the cursor in these cases:

- A zero-width character always joins. U+FE0F, which asks for the emoji form,
  makes the cell two columns wide; any other leaves the width as it is.
- A regional indicator joins a cell that holds exactly one, and makes a flag of
  two columns.
- A skin tone joins an emoji that takes one, and the cell is then two columns
  wide.
- Any other character that is not ASCII joins a cell that ends in a zero-width
  joiner (U+200D). The cell takes the columns of the wider of the two.

`joined_width` in `flummux-term` is the one place this rule is written. Which
emoji take a skin tone comes from the tables of `unicode-width`. The rule
differs from tmux's where tmux leaves an emoji split, draws over a part of it or
loses text:

- tmux joins a skin tone to a list of 72 characters, which lacks the raised
  fist and the runner among others, and also joins an emoji printed after a
  tone. Here every character that Unicode lets a tone modify takes one, and only
  a tone after it. tmux also stops at 32 bytes, which splits the longest emoji.
- A wide character joined to a narrow one makes the cell two columns wide. tmux
  keeps one column, and the next character covers half of the emoji.
- In insert mode, a cell that gets wider moves the rest of the row by one more
  column. tmux writes over the character there.
- Nothing gets wider in the last column, nor in a pane one column wide, because
  the row has no column for the second half; tmux leaves the half off the
  screen. U+FE0F is left out there, and any other character that needs the
  column is printed as one of its own, on the next row when wrapping is on.

A pane can be one column wide, where a wide character does not fit. As in tmux
the character is kept, in the history too, and is whole again when the pane
widens: the emulator stores it as a cell with no second half after it, which
exists at no other width. The server's `screen` module draws that cell as `?`
wherever rows are copied out for display, so no frame holds half a character.
Copy mode entered at one column shows `?` until it ends, even if the pane widens.
Captures, copies and searches read the stored character. The alternate screen
is cut, not reflowed, so there only a wide character in the first column is kept.

Lines go into history when they scroll off the top of the primary screen, or of
a scroll region on it, by a line feed or SU, when a resize leaves no room for
them, and when the screen is cleared as described below. Lines that a program
deletes there (DL) are gone, as in tmux: a program that scrolls its own display
by deleting its top lines pushes no output out of the history.

A line that leaves a region below the top row goes above the rows that stay on
top, such as a header, as in tmux. A long line may leave a row at a time. It is
one line in history once all of it is there. Until then the part in history ends
where it is, where tmux joins it to the header. It ends there for good if, before
the rest follows, the pane gets taller or changes its width, the program changes
the rest (even only its colours), clears the whole screen at once or with ED 1 at
least the whole top row, or another row goes into history first. A line of
history that went on on the top row ends as well when a line from the region
comes between.

When a pane gets narrower, the rows that wrapping adds take the blank rows
under the cursor first, and only then do the top rows go into history. tmux
moves them into history at once. A shell that draws its prompt again after a
resize can clear only what is on the screen, so half of a wrapped prompt left
in history would come back as a stale line when the pane grows.

When the pane gets wider again, the lines that narrowing moved into history come
back first and then those blank rows, so the screen is as it was. Rows under
the cursor do not hold back text that was in history at the wider width: it can
go back there when the pane gets narrower still, even with some left. Older lines
come down only for rows that are free after that, as in tmux. A line that
scrolls off in between uses up one of the blank rows, since the wider pane would
have had room for it. Rows that the program frees while the pane is narrow are
not used for the lines that narrowing moved into history. Widening takes a blank
row only to keep the cursor's line on the screen or, while the pane is still
narrower than it was, to bring down the text that was at the top left of the
wider screen.

When there are no blank rows left to take, the rows above the cursor's line go
into history. If that is still not enough, rows are cut from the bottom of the
screen, as when a pane gets shorter, so that the cursor's own line stays: its
start goes into history only when no row under the cursor is left, or when it was
there at the wider width. The text cut is gone. tmux keeps it, moves the cursor's
line into history and leaves the cursor at the top left, on other text; a shell
then draws its prompt there and half of the old one stays behind.

A change of width moves the cursor that DECSC saved with its character, so DECRC
comes back to the same text. tmux keeps the saved row and column, which hold
other text once lines above have wrapped or rejoined. A saved cursor whose
character is no longer on the screen goes to the top left. One saved past the end
of a full row is on the column after it when the pane gets wider, as in tmux. One
saved just right of the last column of a narrower pane, after a character or on
blank space, is past the end of that row: the next character goes to the next
row, where tmux puts it in the last column. A saved cursor never changes where
lines go. The alternate screen is cut, not reflowed, so there a saved cursor
keeps its row and stops at the last column; only the rule for a wider pane is
the same. With nothing saved, DECRC goes to the top left after any resize.

A full reset (RIS, `ESC c`), which `reset` sends and stray binary output may
hold, keeps the history, as in tmux; only ED 3 drops it. On the alternate
screen it returns to the primary one, as in xterm, where tmux stays: `reset`
must get a person out of the screen of a program that died there.

RIS, and on the primary screen ED 2 and ED 0 from the top left, first move that
screen's rows into history, down to the last row that shows something. Rows
below it that hold only spaces are left out, where tmux keeps them, so they
never push older lines out of a full history. Blank rows above it move with the
rest. Whatever is in history after any of them stays there: a pane that grows
brings back only lines that left the screen since.

ED 0 from the top left counts because `ESC [ H ESC [ J` is how the
`tmux-256color` and `screen-256color` terminal types clear, so Ctrl-L keeps the
screen in history whatever `default-terminal` is, as in tmux. It counts only
when CUP or HVP put the cursor there and no cell was written since; a combining
mark added to a cell does not count as one. zsh sends ED 0 each time it draws
its prompt again, after every resize for one, and reaches the top row by a
carriage return or a relative move; tmux takes that for a clear too and adds a
copy of the prompt to the history each time. The cost is that a program that
reaches the top left that way and then sends ED 0 loses its screen here, where
tmux keeps it.

**OSC strings.** vte keeps an OSC string in a buffer inline in its parser,
with its `std` feature off so that the buffer cannot grow without bound. The
bound is 64 KiB, so each pane holds 64 KiB for it. A smaller one would make
OSC 52 useless: at 1 KiB it carries at most 765 bytes of clipboard text, at
64 KiB 49,149. A string that fills the buffer may have been cut, so it never
reaches the clipboard, and titles keep their own 1,024-byte bound. A
program's clipboard is decoded in `flummux-term` (base64 by hand) and taken by
the server after each feed; a query for the clipboard is never answered. The
notifications a program asks for (OSC 9, 99 and 777) are read in `flummux-term`
too (`notification.rs`), whatever the options say, and taken after each feed. At
most 8 wait to be taken, and later ones are dropped. An OSC 99 can come in parts,
so a pane holds one unfinished notification: at most 1,024 bytes of title and
1,024 of text, an id of 256 bytes, and 3 base64 digits for each of the first two.
Another unfinished one replaces it, and a reset or a respawn drops it. A
query for the foreground or background (`OSC 10 ; ?`, `OSC 11 ; ?`) is answered
with the colours of a client's terminal, below, and ended as the query was;
setting either is ignored, as are OSC 4 and 12.

**Bounded work per read.** Bounding one sequence was not enough. Most
sequences that touch the whole screen (erases, DECALN, scrolls) share one
blank row across the rows they clear, so they cost O(rows), but REP writes
every cell it repeats, so one read of hostile output cost
O(area × sequences in the read) in the single state task. A 64 KiB read of
`a` followed by `ESC[H ESC[65535b` repeated took about 0.11 s at 80×24,
0.7 s at 200×60 and 3.9 s at 500×200 (release build).

The unit of work is cells written. Every write is charged, not REP alone,
and a reset (RIS) is charged one screen, because the cost of a cell varies
by about 50 times: from 0.2 ns for the sequences that share a blank row (ED,
DECALN, SD, IL) to 11 ns for REP, and SU and DL by 65535 took up to 0.76 s
per read at 500×200 and RIS 0.1 s. Charging the writes bounds all of them
with one rule. Sequences that write no cells (TBC, HTS, `?47`, DSR, ED 3)
cost at most 1 ms per read and are not charged.

`Terminal::feed_within(bytes, budget)` takes steps until the cells written
in the call reach `budget`, then stops and returns how many bytes it
consumed. A step is one escape sequence, or a run of up to 1 KiB of text
and the C0 controls within it, up to the next ESC, cut at a character
boundary. The parser keeps its place, so a stop inside a sequence or a
character is resumed by the next call with the rest of the input. The
server's budget is one constant, `FEED_BUDGET`, 65,536 cells. A turn can
overshoot it by one step, so the longest turn is the budget plus one step.
A sequence is clamped to the screen, but a run can hold up to 1,024 line
feeds, each of which may scroll a row.

The server keeps what a turn did not take as the pane's backlog and feeds
it in turns between its other work, as set out under Concurrency below. A
pane's reader is gated: it does not read again until its last read has been
fed in full, so a pane's backlog is at most one read, and the kernel's PTY
buffer pushes back on the program for the rest.

Measured in a release build (best of three; the issue's input at 65,536
cells per turn):

| Per 64 KiB read | 80×24 | 200×60 | 500×200 |
|---|---|---|---|
| One feed, before | 115 ms | 714 ms | 3,889 ms |
| Longest turn, after | 0.7 ms | 0.8 ms | 1.5 ms |
| Turns per read | 171 | 993 | 2,980 |
| All turns together | 116 ms | 716 ms | 3,990 ms |

The total work is about the same (3% more at 500×200). It is cut into
turns, and the server does its other work between them, so expensive output
holds up other panes, keystrokes and commands for at most a turn at a time,
while its own pane takes as many turns as it needs.

The reader gate costs throughput when reads are small, because each read now
waits a round trip through the state task. A simulation at 200×60 with
80-column lines, the real emulator and no PTY system calls, gave 61 → 40 MB/s
with 1 KiB reads, 62 → 52 MB/s with 4 KiB reads and 62 → 61 MB/s with 64 KiB
reads: about 7 µs per gated round trip. macOS PTYs buffer 1,024 bytes, so
reads there are about 1 KiB. This is a simulation, not a measurement of a
live pane. If the trade is revisited, allowing one more read in flight is
the option.

**Scrollback memory.** A cell is 24 bytes: its marks (the characters in it
after its first) sit behind a thin pointer that is null when there are none; a
cell that has marks also allocates 16 bytes plus 4 per mark.
History lines keep their cells only up to the last non-blank one (a blank cell equals `Cell::default()` and
carries no end: no wrap and no wide-character padding), and empty lines share
one row. Reflow pads lines back to the width
while it runs, so a resize briefly holds every line at full width. Measured
with a counting allocator, 24-row panes, bytes per line of history:

| Case | Before | After |
|---|---|---|
| `Cell` size | 40 B | 24 B |
| 80 columns, 2000 lines, full-width lines | 3,309 B (6.63 MB) | 2,015 B (4.03 MB) |
| 80 columns, 2000 lines, 40-character lines | 3,309 B (6.63 MB) | 1,055 B (2.11 MB) |
| 200 columns, 1000000 lines, full-width lines | 8,095 B (about 8.1 GB) | 4,888 B (about 4.9 GB) |
| 200 columns, 1000000 lines, 40-character lines | 8,095 B (about 8.1 GB) | 1,048 B (about 1.05 GB) |

**Resizing.** A command that changes a size records it at once, in the
session and in its windows' layouts. It does not touch the panes. At the start
of every render, `render_pass` calls `settle_sizes`, which fits each pane to
its layout: the PTY's size and the emulator's change together, so they never
disagree. A burst of `Resize` messages or border-drag steps handled in one
batch therefore reflows each pane once, to its final size, and the program is
told that size once. Output that arrives before that render is fed at the size
its program was last told, because the program wrote it for that size.

A session's size follows its attached clients by `window-size`, per
dimension: the smallest of them (the default), the largest, the one typed
into or attached last, or none (`manual`). With no client attached it keeps
its size. A session created detached, whose client sends no size, starts at
`default-size`, as does every
new session under `manual`. A reload that changes `window-size` refits every
session at once.

`settle_sizes` fits only each session's active window. The panes of a hidden
window keep their size, program and screen alike, until the window is shown,
and are then fitted once, to the size their layout gives them by then. They
cannot be fitted earlier with only one half changed: the emulator clamps drawing
to its own size, and the alternate screen is cut or padded rather than reflowed,
so a program told a size its screen lacks would be drawn wrong. This departs
from tmux, which resizes hidden windows at once. The cost: a program in a hidden
window keeps its old size until the window is shown, and is then told the final
size once. A command that reads a pane's content or size (`capture-pane` and the
listings, from the command line or an agent) sees the applied size, which for a
pane in a hidden window is the size it was last given: at spawn, or when its
window was last on show.

Measured on an Apple M2, release build, best of three, each batch ending with
the render that the event loop runs. Panes are 200 columns wide, "short" lines
are 20 characters and "full" lines are 200:

| Cost of one batch | 10k short | 10k full | 100k short | 100k full |
|---|---|---|---|---|
| One `Resize`, before | 28 ms | 64 ms | 406 ms | 0.87 s |
| One `Resize`, after | 28 ms | 52 ms | 387 ms | 1.24 s |
| Burst of 10 `Resize`, before | 240 ms | 425 ms | 2.12 s | 14.7 s |
| Burst of 10 `Resize`, after | 28 ms | 47 ms | 402 ms | 1.21 s |
| One drag step (two panes), before | 64 ms | 96 ms | 1.23 s | 3.24 s |
| One drag step (two panes), after | 62 ms | 66 ms | 875 ms | 2.56 s |
| Burst of 10 drag steps, before | 395 ms | 620 ms | 6.34 s | 28.3 s |
| Burst of 10 drag steps, after | 50 ms | 70 ms | 382 ms | 2.63 s |
| Burst of 10 `Resize`, 3 hidden windows, before | 833 ms | 1.57 s | 9.83 s | 67.4 s |
| Burst of 10 `Resize`, 3 hidden windows, after | 19 ms | 35 ms | 206 ms | 1.20 s |
| Then showing a hidden window, before | 0.1 ms | 0.1 ms | 0.1 ms | 0.1 ms |
| Then showing a hidden window, after | 19 ms | 36 ms | 195 ms | 0.71 s |

A burst now costs about one reflow instead of one per message. Showing a hidden
window pays that reflow once, when it is shown. The cost of a single reflow is
unchanged (#37); the spread in the single-reflow rows is run-to-run noise.

### PTYs: the `unsafe` exception

`unsafe` is forbidden in every crate except `flummux-pty`, and there it is
confined to eight small blocks: six in `src/spawn.rs` and two in
`src/foreground.rs`.

1. A pane's child must be a session leader with its PTY as the controlling
   terminal, so that job control, `SIGHUP` on close and `SIGWINCH` on resize
   work. That has to happen in the child between `fork` and `exec`, which on
   stable Rust needs a `pre_exec` hook, and registering one is `unsafe`. The
   hook first makes two raw, async-signal-safe syscalls (`setsid` and
   `TIOCSCTTY`).
2. The same hook gives signals 1 to 31, all but `SIGKILL` and `SIGSTOP`,
   their default disposition and empties the signal mask, through `libc`
   because neither std nor rustix can do it safely. A server inherits ignored
   and blocked signals from whoever started it (a script's background job
   ignores `SIGINT` and `SIGQUIT`), and every pane would inherit them in turn.
   Emptying the mask goes further than tmux, which gives each pane the
   server's own mask.
3. The same hook marks every descriptor above 2 close-on-exec, in three blocks,
   so a pane never holds a file or pipe that whoever started the server left
   open, as tmux's `closefrom` does. They are marked and not closed because std
   reports a failed `exec` over one of them. Linux uses `close_range`, or the
   numbers in `/proc/self/fd` before 5.11, and a pane does not start if both
   fail. macOS marks every number below the size of the descriptor table, which
   `proc_pidinfo` gives, because the soft limit does not bound descriptors
   opened before it was lowered. The server keeps what it inherited, as tmux's
   does, and so do the status bar's `#()` commands, where tmux closes them. The
   PTY's own descriptors stay out of those commands because they are opened
   close-on-exec.
4. Registering the PTY master with tokio's reactor. Tokio deprecated the
   checked `AsyncFd::new` as unsound without I/O safety, and its replacement,
   `AsyncFd::register`, is `unsafe`: the descriptor must stay open and
   unchanged for the `AsyncFd`'s life. An `OwnedFd` owned by the `AsyncFd`
   meets that.
5. Naming the foreground process of a PTY, or its session's leader, on macOS
   alone: `proc_name(3)` is the only call that names an arbitrary pid there, and
   it is a C function. The block hands it a live, writable stack buffer and its
   length. Linux reads `/proc/<pid>/comm` with `std::fs`.
6. Reading the working directory of a PTY's foreground process or of its
   session's leader, or the parent of any process, on macOS alone:
   `proc_pidinfo` is the only call that gives either there, with
   `PROC_PIDVNODEPATHINFO` or `PROC_PIDT_SHORTBSDINFO`. Both go through one
   block, which hands it a live, writable byte buffer the size of the
   structure it fills. The path or the pid is taken from those bytes, so
   nothing uninitialised is read. Linux reads the link `/proc/<pid>/cwd` and
   the file `/proc/<pid>/stat` with `std::fs`.

Everything else (opening the PTY, `termios`, sizes) uses `rustix`'s safe
wrappers. `scripts/check-unsafe-confinement.sh`, run by CI, checks the
confinement: every other crate root has `#![forbid(unsafe_code)]`, and the word
`unsafe` appears nowhere else in `flummux-pty`.

### A pane's terminal attributes

`flummux-pty` sets the slave's termios in the parent, right after opening it
and before the child is spawned, so neither the child nor input written early
ever meets the system's defaults. Doing it in the child's `pre_exec` hook
would grow the audited `unsafe` surface and report failures only as an opaque
spawn error. The set is the same on macOS and Linux, which otherwise differ
(`BRKINT`, `IXANY`, `IMAXBEL`, `ECHOK`, 9600 against 38400 baud) and neither of
which has `IUTF8`: cooked mode with `ICRNL IXON IUTF8`, `OPOST ONLCR` without
tab expansion, `CS8 CREAD HUPCL`, `ISIG ICANON IEXTEN ECHO ECHOE ECHOK ECHOCTL
ECHOKE`, 38400 baud and the usual control characters, with `VERASE` = DEL. The
full table is in `crates/flummux-pty/src/attrs.rs`. Only `VDSUSP` and
`VSTATUS` (macOS) and `VSWTC` (Linux) differ, because each platform lacks the
other's. The erase character equals what the server's Backspace key sends
(`flummux_pty::ERASE`), and a test pins the two together.

A pane's control characters are fixed: they do not follow the terminal a
client is attached from. On macOS the visible change is that after `^S` only
`^Q` resumes output, where the system default let any key resume it.

Instead, the erase character of the client's terminal is read as the Backspace
key. The client sends it with its size as it attaches (`HostTerminal`, since
protocol 27), and only then, so a later `stty erase` there counts from the next
attach. The decoder makes the change on a finished key (`PrefixDecoder::emit`)
and where it looks for the prefix, not on the bytes as they arrive, so pastes,
escape sequences and multi-byte characters keep theirs, as in tmux. The key is
then `BSpace`, whose byte, DEL, is the pane's erase character. DEL is Backspace
on every terminal, where tmux only passes it to the pane if the erase character
is another byte.

### The colours of a client's terminal

The client asks its terminal for its foreground and background (OSC 10 and 11)
and tells the server what it learns (`ClientMessage::HostColors`, since protocol
28), which answers panes from that. It asks with the first paint after the
server has confirmed the attachment: were the attachment refused, the client
would exit and the answer be typed into the user's shell. It asks again when the
terminal is resized more than 30 s after it last asked, as tmux does. Nothing
waits for the answer, which is why the colours are not part of `HostTerminal`: a
terminal may never give one. They are recorded without a `Command`, like the
erase character: a fact about the sender's own terminal.

Just before a pane's output is fed, its emulator is given the colours that hold
for its session, so attaching, detaching and moving a pane need not push them.
Each colour comes, on its own, from the client that connected first of those
attached that know it, as in tmux. With none, the query gets no answer. A
program in a pane created together with the session can ask before the terminal
has answered the client, and gets none either.

The answers come among what is typed, so the client takes them out before it
sends the input on (`ColorAnswers`); the server could not tell when one is due.
An answer is untrusted: only `rgb:` with two or four digits a component counts,
64 bytes of it are kept, and anything else is swallowed. One that breaks off is
swallowed up to the next control byte or byte from 0x7f up, or until 5 s pass
between two reads. An answer cut into two reads within its first five bytes
looks like the Escape key, so while an answer is awaited, until both have come
and at most 5 s after asking, such a start is held for up to 500 ms, tmux's
times. The cost is that on a terminal that never answers, a lone Escape in those
5 s comes late, and a key typed before it is let go joins it. An answer cut
within its first five bytes has that start typed if it comes after those 5 s, or
if its rest takes longer than the 500 ms; the rest is swallowed if the next read
begins with all that was missing of the five. Holding Escape for good would
close that gap.

### The environment of a client

A session's new panes have the `SSH_AUTH_SOCK`, `SSH_CONNECTION`, `DISPLAY`,
`WAYLAND_DISPLAY` and `XAUTHORITY` of the client that created the session or
attached to it last, as with tmux's `update-environment`. The client sends the
five with its request to create a session or to attach to one
(`ClientEnvironment`, since protocol 30).

Only values cross the wire, each at its name's place in a fixed list, present or
not. So no peer can name another variable, such as `PATH` or `FLUMMUX`, and the
server has nothing to check. The cost is that a new name needs a new protocol
version. A value need not be UTF-8, as a socket's path need not.

The connection holds them, recorded without a `Command` like the erase
character: a fact about the sender. `Command::NewSession` and
`Command::AttachClient`, which have passed the policy, copy them to the session.
So every way to attach follows, a client moved by `switch-client` or
`choose-tree` included: it gives the session its own variables, whoever ran the
command.

The start of a pane carries the session's variables, and a respawn reads them
afresh, so they are not kept with the pane's command. One that the client does
not have is removed from what the pane inherits from the server
(`PtyCommand::unset`), as in tmux: the server's value is that of the login that
started it, which may have ended. The cost is tmux's too: a session that a cron
job creates has no SSH agent until someone attaches.

A session that no client has given any keeps the server's values, which is not
the same as a client that has none of the five. An agent's session starts so,
because the MCP bridge sends none: some agent hosts start it with a reduced
environment, which would take `SSH_AUTH_SOCK` away from the agent's panes.
Commands in the status bar and the notification command never get a client's
variables, as they belong to the server and not to one session's client.

### Rendering: the server composes, the client paints

Attached clients can have different sizes. For each client, the server lays out
that client's view (panes, borders, status bar and, over them, its boxes and
its message line) into a cell grid and sends only the
cells that changed since the last frame. The client turns those cells into
escape sequences for the host terminal with `crossterm`. Clients stay thin and
hold no layout logic.

The window is composed at its own size, then fitted to each client. A client
smaller than the window, in either dimension, sees the part around the active
pane's cursor, by tmux's rule per axis: from the window's start while the
cursor is within the client's extent of it, at its end once the cursor is
within that of the end, else with the cursor in the middle. Its mouse events
are placed past the status bar row and moved by the offset of the last frame
it took from its outbox, not of one still waiting there, so a click lands on
the pane drawn under the pointer even while a reload moves the bar.
Each frame also records the window it shows, the session's active window
when it was composed. An event placed with a frame that shows another window
than the session's active one, because another client switched the window
while this client's frame of the new one was still waiting, cannot choose
a target. A press, the wheel, a move, and a drag or a release of a button
the client's grab does not belong to, are dropped wherever they land, the
bar's row included: hit-tested against nothing, they focus nothing, reach no
program and end the client's run of clicks. A drag of a button the grab
belongs to is dropped too and leaves the grab in place: a program misses
one motion report rather than hear a stale position, and a selection or a
border does not move. Nor does a selecting drag's edge scroll go on: an
event dropped this way, or a step of its timer that finds the frame taken
last showing another window, stops it, as the saved pointer cannot be
placed, and only a drag report that comes to the top or bottom row of the
part of the pane on show, or is beyond it, placed with a frame of the
window on show, starts it again. The release of such a button completes the
grab as usual, since it picks no target by where it lands: a program whose
pane is still on show (a `break-pane` that follows focus moved it to the new
window, say) hears it placed inside its pane as a release off the pane is,
a selecting drag copies the selection its earlier drags made, and a border
drag ends where it was. A grab whose pane the switch hid was already ended
by `end_hidden_gestures`. Before a client
takes its first frame no frame names a window, and its events are placed
with no offset and no bar against the active window. A relayout of the same
window (a split, a resize, a zoom, a layout change) by another client while
a frame waits is not caught: the event is placed with the old frame's offset
and hit-tested against the new layout. Covering it would need a layout
revision or the hit geometry kept with each frame. A
client larger than the window sees `·` in `pane-border-style`
beyond the window's edge, as tmux fills it. Messages and boxes are
drawn after the fit, in the client's own coordinates.

**Mouse gestures.** What a mouse gesture does is built into the server's mouse
module, not taken from key-table entries as tmux's `MouseDrag1Pane` and its
kin are. Each step of a gesture is a `Command` dispatched as the person at the
client (`Actor::Human`), so policy and side checks apply as for a key. A
gesture belongs to whoever took its press: a program that heard a press hears
that gesture's release, even if its pane entered copy mode meanwhile, and
never a report of a gesture copy mode took. The release is not sent when the
pane is no longer on show to that client (hidden, closed or respawned
meanwhile) or the gesture was dropped (a `choose-tree` opened, the mouse
turned off by a reload, or the client gone). Each piece of a client's gesture
state is bound to one thing and ends with it. There are four: the held button
(`Grab`), a selecting drag's edge scrolling (part of its grab), the run of
clicks that counts a double or triple click, and a double or triple click's
waiting copy. The first three are the client's uninterrupted gesture. A grab
belongs to the buttons whose presses made it, and only their releases end
it: the left button for a border drag and a selecting drag; for a
program's, each button the program heard pressed, so the grab ends when
the last of them comes up. Every press, drag and release is checked
against that one ownership test: a drag or a release acts only on a grab
its button holds, so a drag of another button moves no border or
selection, scrolls nothing and reaches no program. A border drag or a
selecting drag ignores a press of another button, and so its drags and
its release. Any other press is placed
where it lands, as with no grab, and replaces the grab, with one
exception: when the program holding the grab hears the press, because it
landed on that program's pane, still on show and not in copy mode, and its
report was encoded and taken by the pane's input queue, its button joins
the grab. So a program hears a drag or a release only of a
button whose press it heard; a press it does not hear ends its grab, and
it then hears no release of the buttons it still holds. Buttons 8 to 11 (8
and 9 are the back and forward thumb buttons) are buttons like the right
one: a press of one joins or replaces a program's grab, and selects, focuses
and pastes nothing. A sideways turn of the wheel is told to the program
under the pointer, as motion is, and touches no grab. Straight after the
prefix, or as the first key in a table entered with `switch-client -T`, the
decoder, while the option is on, swallows a sideways turn and a press of
buttons 8 to 11, because tmux
drops a mouse key that nothing binds there; in a repeat window either one ends
the window and is delivered, as in tmux. The release of a
button the grab does not belong to ends
nothing and reaches no program, which never heard its press: in the X10
and UTF-8 encodings, whose releases name no button, it would read as the
release of the button the program did hear. The host terminal's reports
always name the released button, as the client asks for the SGR form, and
the decoder drops a release that names none, so a grab is never ended by
a release of the wrong button; a press of a button that already holds the
grab means its release was lost, and starts a new gesture. A mouse step
ends them itself: a press that a grab does not ignore replaces it, a press
anywhere but in a pane
with the left button (on a border, on nothing or on the status bar) ends the
run of clicks, and so do a press a program takes and a drag that selects.
Every event that ends the gesture without a mouse step noticing calls `end_gesture`,
which ends all three: a `choose-tree` opening, which takes the
client's mouse; a respawn of the pane; a detach; a reload that turns the
mouse off; and any command after which the pane the grab or the run of
clicks is on is no longer on show to the client, so a pane hidden and shown
again between two steps does not carry the gesture on. A selecting drag,
once it has started its selection or taken hold of one, and a double or
triple click's waiting copy are bound to that selection (`SelectionRun`): the pane's stay in copy
mode, numbered by how many times the pane has entered it (`CopyRun`), and
the selection within that stay, numbered by how many times a selection was
started or dropped in it. They
act only while that selection lasts, so neither touches a copy mode left
and entered again, nor a selection that any viewer of the pane started in
its place or dropped. A viewer moving the selection's ends does not end it:
that is the same selection, as a key's copy would see it. A waiting copy is
made by the client's next press that is not the third of its click, or when
its time comes, whichever is first. A pane closed or no longer on show is
checked at every step. A drag that comes to the top or bottom row of the
part of the pane the client shows from another row, or goes beyond it (the
status bar's row included), scrolls a line at a time, each line putting the
cursor in the pointer's column as far as that line allows. A sideways move
on that row stops the scrolling, so text on it can be selected; beyond the
row it does not. A repeated report of the cell the pointer is on changes
nothing, unless it is the drag's first, on the cell pressed, which scrolls.
tmux compares the column of its copy cursor, not of the pointer, so there a
sideways move scrolls once it passes the end of the line; and under vi keys,
after a drag has come to the row, each sideways report scrolls a line and a
resting pointer none. flummux does neither, under either `mode-keys`.
When the client shows no row of the pane, because another viewer panned
its view away, the pane's own top and bottom rows are the edges: a pan
does not hide the pane, so it does not end the drag. The drag keeps the
pointer's last cell in the client's terminal, not in the pane, where it is
clamped, nor in the window, over which a small client's view moves. An event
dropped for its frame updates it too. Each step finds the edge afresh from
it and the client's current view, as a drag report does, so a view that
changes until the pointer is at no edge stops the scrolling and leaves the
drag and its selection as they are. A
selection is anchored at the pressed cell of the view the first drag sees,
as tmux's is: copy mode freezes its copy at that drag, not at the press, so
output that scrolls the pane in between moves the anchor with it, in sight
of the person before anything is copied.
A drag pressed on a selection that is already there starts none.
`CopyMode::take_hold` makes the end nearer the pressed cell the cursor and the
other the anchor, by tmux's rule, and it stays the same selection: another
viewer's drag or waiting copy bound to it goes on.
The cells drawn as selected and those that take hold come from one `Span`.
`take_hold` also counts the end's own column where it is not drawn, and a press
outside the copy as one on the nearest cell in it. It looks at the pressed cell
itself, while the right half of a wide character is drawn as its left half is.
Selected lines end in the span just past the text of the last row; a copy of
them reads the lines whole.
`CopyModeAt`, the step that
moves the copy-mode cursor to a cell and selects there, has kind
`pane.scroll`, and no agent tool or command line reaches it.

How much of the mouse a client's host terminal is asked to report is one level
for each client, off, clicks, drags or all motion (`MouseReport`), sent in
`HostModes` whenever it changes. With the `mouse` option on it is drags, or all
motion while a program on show to the client asked for that. With it off, the
default, it is what the program in the active pane of the client's session asked
for, and off while that pane is in copy mode, or while the pane numbers or a box
that takes keys are on that client's screen, as tmux asks. A report then does
one thing: it is told to the program under the pointer, if that program asked,
under the same ownership rule, so a program that heard a press hears the rest of
the gesture wherever the pointer goes. It selects no pane or window, moves no
border, scrolls and copies nothing. A client's decoder reads mouse reports from
the first time its host is asked until the client leaves, not only while it is
asked: reports sent before the host heard that it was to stop are still on their
way when a program exits, and would be typed into its shell. For the same reason
a report that has arrived only in part when a reload or `switch-client -T`
resets the decoder is held for its rest. A client whose host was never asked has its bytes forwarded as before. With the option off no report
touches the prefix, a key table or a repeat window, since tmux hands an event to
a program before it looks at its key tables.

**Boxes over the panes.** The server can draw a bordered box over one client's
panes, to show that client a message or to ask it something. The box is drawn
into that client's frame alone. It is not in the layout, has no PTY and needs
no change to the wire protocol. Its text has control, bidi and zero-width
characters replaced, and its length is bounded. Every box is a `Float`: what it
shows (`Body`), which keys it takes (`KeyRule`), whether it takes the mouse, how
big it is (`BoxSize`), its layer (`Layer`) and who hears how it ended
(`Opener`). One store per client, `Boxes`, holds them all.

- **Layers.** From bottom to top come a `choose-tree` tree, messages, an agent's
  question, warnings and a prompt (a confirmation, a rename or a search). The
  tree, question and prompt layers each show one box and queue the rest, so a
  prompt waits only behind another prompt. A box that a higher one covers keeps
  its state, such as a tree's selection, and has the keys again once the other
  goes.
- **Pause.** For 0.5 s after a prompt or a question goes, a tree under it still
  takes the keys it would otherwise act on but does nothing with them, so a key
  meant for the box above never chooses a line. A key counts as typed when its
  read arrived, so one in the read of the key that ended that box is in the
  pause. Keys do not extend it, except after a question that went by itself, as
  the next point says. Keys after the prefix, and in a table entered with
  `switch-client -T`, run their bindings. The mouse is not paused, as it never
  chooses.
- **Pause after a question goes by itself.** An agent decides when it withdraws
  a question, so the rest of an answer, Enter included, could run in the shell
  beneath. When a question that has the keys goes without the person ending it
  (its time is up, it is withdrawn, it no longer fits), nobody takes the keys
  (`Taker::Nobody`) until the person has paused for 0.5 s, everything typed
  starting the pause again. Chords and pastes are swallowed too, and a tree
  beneath gets nothing. A box that comes up meanwhile takes the keys as ever.
  The mouse works as if the question had never been there. This pause too is
  judged at the moment a read arrived, for all of the read.
- **Gap between questions.** A question holds back every key until the person
  has paused, the prefix included, so an agent that asks and withdraws again and
  again could keep them from their panes and from detaching. So once a question
  on a client's screen ends in any way but an answer, no question shows on that
  client for 5 s (`QUESTION_GAP`), whichever agent asks and however often it
  connects. After an answer the next shows at once. One that never showed starts
  no gap and changes none. The client keeps the gap through a detach
  (`Boxes::questions_from`); a new connection of the person's starts without.
- **Input order.** Keys go to the topmost box that takes any, else the pane
  numbers, else the bindings and the pane, but in the pause above to nobody
  unless a box other than a tree is up. `State::taker` alone decides this:
  decoding, the base table, the routing of actions, the pane numbers, the paste
  rule and the mouse reports asked of the host all use its answer (the last
  without the pause, which holds back keys alone, so a tree or pane numbers
  still cover the pane from the mouse in it). So a key that
  closes a warning over a tree never chooses a line that the warning hides, and
  a chord typed under a tree runs though pane numbers are up beneath it.
- **Mouse.** `State::mouse_in_box` gives a mouse event to the topmost box under
  it that takes the mouse, which a tree and a question do. A tree fills the
  window area, so it takes every event but those on the status bar's row. A
  question takes those inside its frame; the others go where they would without
  it. A drag or a release that belongs to a press made before the question
  opened goes on to whoever took the press. Neither box acts on an event while a
  warning or a prompt is over it, so no selection moves under a confirmation,
  nor with the `mouse` option off.
- **Draw order.** Panes, pane numbers, the status bar, a tree, an ordinary
  message line, a message's box, a question, a warning's box, a warning's
  message line, a prompt: each over the ones before it. So no message box hides
  a warning, wherever it is shown.
- **Position.** A box goes where its `BoxPosition` says: `[options.message]`
  or the message's own for a message, `[options.prompt]` for a prompt. Every
  position but `center` is inside the rows the status bar leaves.

**Messages.** `State::show_in_layer` is the one way to show a message, whatever
it comes from (`display-message`, a failed key, a reload's result, a bell, a
warning). A `Notice` holds its text, type, position and time, with
`[options.message]` in place of what the command left out. Its box is
transparent: keys, pastes, the cursor and copy mode are as if it were not there,
and it goes when its time runs out, or with the next key or paste typed if it
has no time. A warning is the same message in a layer of its own
(`Layer::Warning`); `State::show_notice` shows any other. Only what the config
warns about is one: no setting, command or agent request can make one. A
warning's box closes on any key, or on the key after the prefix (the prefix
alone leaves it up), and that key does nothing else: it takes down no other
message either. The cursor is hidden and pastes are bracketed and swallowed
while a warning's box is up.

A message an agent sent is marked with who sent it (`Notice::sent_by`), outside
the text the agent wrote: in the box's title, where a person's message says
`Message`, or before the text of a line. It names the agent as a confirmation
does (`State::agent_text`): the id the server gave it, then its own label. A box
too narrow for the id counts as one that does not fit. An agent's
`display_time_ms` is refused above `MAX_MESSAGE_MS`, a minute, since no key
closes a box that has a time.

Each client can show up to eight message and warning boxes in all
(`MAX_NOTICES`). `Boxes::shown` stays in paint order, oldest first within each
layer. `feed::layout` groups the measured frames by position and uses
`Shown::nth` to place the newest first in each stack, regardless of layer.
Frames touch. The top stacks grow down and the bottom stacks grow up inside
the window. The newest `center` frame is centred on the whole terminal and
older ones follow below. Closing a box closes the gap without changing any
deadline. Each dismissal key closes just the newest warning box.

Resolve a stack's height limit before the client's count limit. Dropping a
box at another position cannot free a row in the full stack and could cost
the client two boxes when losing one would do. In either case the oldest
ordinary message goes first, then the oldest warning. Admission is tentative
until the new box fits. If warnings leave an ordinary arrival no room, it
goes to the line and every earlier box stays. Only another warning can evict
a warning on arrival.

Resize and status bar changes remeasure the boxes at their original positions.
A box that no longer fits alone goes to the line for the rest of its time.
Of those that fit alone but overflow their stack, ordinary messages go away
and warnings go to the line, newest first.

The line and the bounded queue of warnings waiting for it are separate from
the eight boxes. Explicit lines, boxes that cannot fit and displaced notices
all use `move_to_the_line`. A notice takes the line if it is free or holds
an older ordinary message. A blocked ordinary message is dropped. A visible
warning keeps the line, and up to eight blocked warnings wait in `Boxes`.
A key or paste that reaches the line clears it and goes on. The newest waiting
warning then takes the free line. The `Message::warning` flag draws a warning
line over the message boxes.

**Boxes that ask.** A tree or a prompt asks: for one of its keys, for a line of
text, or for a choice from a tree. (An agent's question has rules of its own,
below.) Each client has at most eight, shown and waiting (`MAX_FLOATS`);
messages and warnings do not count. A layer shows its oldest first. Past the
bound the new box is refused, and whoever opened it is told, since none may be
dropped unanswered. One that asks for a key is answered only by one decoded key
that is one of its keys: a run of typed bytes that is exactly that key, or a
bound root key that is one. In a read without a paste it is judged key by key,
not read by read, so in one read of `y` followed by a prefix chord the `y`
answers the box and the chord then runs. The answer must come at least 0.5 s
after the box appears. A key inside that half second is swallowed and forgotten.
A key counts as typed when its read arrived, so one that arrived before the box
appeared, in the read whose earlier key uncovered it, never answers it, however
long acting on that read takes, nor once held, as a lone Escape is, until its
deadline. Every other key is swallowed too, the prefix and the key after it
included, so nothing reaches the pane beneath. While a box that takes keys is up
the host is asked to bracket pastes, and the decoder marks every byte of a
bracketed paste as pasted, however many reads it comes in. Pasted bytes never
answer or close a box, and nor does a key in a read that holds a paste, as
pasted text can carry its own end and start brackets around a `y`: a box
swallows it. A paste is judged by where it began. One begun while such a box is
up is swallowed to its end bracket, or until it goes quiet for 5 s, even if the
box closes first. One begun before the box appeared reaches the pane whole. The
mouse is not taken, as it cannot type an answer, but by a tree. A prompt that
does not fit the client at its position is centred, so that a position setting
never loses a question, and ends as "cannot show" if it does not fit there
either. Opening a prompt is not a `Command`: it is how a command's effect, or a
question from the policy, reaches a person. Closing one is a client's key,
decided where its input is acted on. Keys that come in the same read after the
key that closes a box act on what is there then, as if typed on their own; a
tree uncovered by a prompt or a question pauses first, as above. A key belongs
to what was taking keys when it began: if that box is gone before the key ends
(a resize, its time running out), the rest of the key is swallowed, and so is a
prefix typed into it, except under a tree, which lets chords pass. A prefix the
decoder holds after the action that ends a box passes to what takes the keys
next (`PrefixDecoder::hand_on`). The paste rule and the rule on a run of typed
bytes are about a whole read on purpose, since they only ever refuse: a run
answers a box that asks for a key only with no part of another key after it in
the read.

The second kind of box that asks takes a line of text: the rename prompt, opened
by `prefix ,` and `prefix $` (a `rename-window` or `rename-session` with no
name, run from a key). The copy-mode search prompt (`/`, `?`, a `send-keys -X
search-forward` or `search-backward` with no pattern, run from a key) is a
second user of the same box (`Opener::Search`), which starts empty and runs the
search as the person on Enter. A name takes no hidden character (a control, bidi
formatting or zero-width character); a search takes every character a copy's
text can hold, so a zero-width joiner typed into it is searched for, and the box
shows each hidden one as U+FFFD. It is typed into at once: it has no answer
guard, since it takes no key a person was already typing, and what reaches it
goes through a byte parser (`LineEntry`) that edits one line and ignores escape
sequences and invalid UTF-8. A character that would leave the box unable to
show is swallowed and not added. Text never closes the prompt, since the
keys after it would go to a tree under it. Enter answers it and Escape cancels
it. Keys that come in the same read after the Enter or the cancel act as the
rule above says. While the prompt is up every byte is decoded, whatever the
bindings, mouse and focus settings, so the prompt is given only whole keys,
whole characters and whole pastes however the input is split across reads, and a
lone Escape cancels it once `escape-time` has passed, as in tmux. An Escape that
cancels the prompt may still begin a paste, which then reaches the pane whole,
even when it completes after `escape-time`. The prefix and the key after it, or
a key of any table a `switch-client -T` entered, are swallowed, a paste is
swallowed whole and the mouse passes, as for every prompt. The prompt remembers
the id of the window or session it was opened for. Its answer is dispatched as
`Command::RenameWindow` or `Command::RenameSession` as the person at that
client, as a bound `rename-window NAME` is, so every rule of a rename applies
and a refusal shows in a message as a failed key's does. A command prompt in
general would need a cursor, history and completion, which this does not have,
so it is not built.

**Pane numbers.** `display-panes` is not a box: the numbers are a per-client
overlay drawn over the window's panes, before the window is fitted to the
client, so they sit over the panes they name. The client's next key goes to them
in the root table, before copy mode's table (a box that takes keys has them
first): a lone digit selects that pane through the dispatch, and any key takes
them down and does nothing else. They take one key, whole, the prefix included,
so a chord typed at them closes them with its prefix and its second key is
typed. Numbers put up again count as new ones: the rest of a key begun at the
old numbers is swallowed, as it is when a box takes another's place. A bracketed
paste is judged as for a box, by where it began, and in the same place
(`State::paste_swallowed`): one begun at the numbers takes them down and is
swallowed to its end bracket, and one begun before them reaches the pane whole
and leaves them up. tmux drops the rest of such a paste, its end bracket
included, which leaves the program inside an open paste.

`choose-tree`'s tree is the third kind of box that asks, and the one whose
opening is a `Command` (`Command::ChooseTree`, kind `client.message`). It fills
the client's screen rather than taking a position, but for the status bar's row,
as tmux's tree fills a pane and leaves its status line: the bar stays in sight
and keeps ticking, and the 12x3 minimum counts the rows the bar leaves. A
message is drawn over the tree: in a box at its position, or as a line on the
bar's row, or with the bar off on the bottom row, over the tree's bottom edge. A
prompt is drawn over both, and the tree is there again once it ends. A new tree
on a client replaces the one it has. It keeps the bound, the paste rule, the
forced bracketed paste, the close on detach or session loss and the resize
handling of every box that asks, and closes with a message when the screen is
too small for it. While it takes the keys, the client's decoder runs in
keys-only mode (what the decoder does for a tree): every byte is decoded, and
every key typed without the prefix, a bound root key or one that would be
forwarded included, is given to the tree as a key. Keys after the prefix and in
key tables run their bindings as anywhere. The wheel moves the selection a line
without wrapping, and a left press selects the line under it; neither chooses.
While a client shows a tree, every render pass builds the tree's rows, what
`list-sessions`, `list-windows` and `list-panes` would give, and compares them
with the rows that tree was last drawn from: a tree is drawn again when they
differ, whatever changed them (a command, pane output setting a title, a pane
exiting, a client leaving), or when a command ran, since a command can change
what a tree draws beyond its rows (a user option its format reads). History
sizes count only for a tree whose format reads `history_size`, the time a
session was last used only for one that reads `session_activity`, and the agents
in panes only for one that reads a variable of theirs
(`Variable::OF_AN_AGENT`), so output scrolling in a pane not on show, input in a
session or a change of an agent's state redraws no tree that shows neither that
value nor, in its preview, that pane, whatever another client's tree shows.
`pane_current_command` and `pane_current_path` are probed, not pushed, so they
are read afresh only when the tree is drawn again for another reason, which
includes output of a pane it previews. A tree
expands its line format only for the lines on screen. A choice runs as whoever
opened the tree: the person on that client, or the agent, through the policy, so
a tree never lends an agent a person's authority. Keys after the key that closes
the tree act on what is there then.

`choose-tree -A` is the same box, view, keys and drawing over other rows: only
the panes with an agent (`TreeRow::Agent`), each a root, sorted by `agent_rows`.
It always reads the agents, since its order depends on them, so a change of
state draws it again whatever its format names. The age of a state is as of the
last frame, with no timer, so an idle list costs nothing. Its lines move by
themselves, so a key could meet another line than the one the person saw: the
list keeps the nodes it was last drawn from (`Tree::drawn`), and keys and clicks
act on those. A tree without `-A` still acts on the nodes of the moment. When
the selected line goes, the one that takes its place is drawn selected, and the
list does nothing with keys for the 0.5 s a tree also makes after a prompt over
it goes (`Boxes::pause_tree`). It does not open without an agent, but stays when
the last one leaves: closing would send the next key to the pane under it.

`a` in that list shows what the agents of the selected line's pane did. The view
is a state of the tree (`Tree::activity`), not a box of its own: it has the
tree's layer, pause, size and mouse, and the list under it keeps its selection.
While it is up, keys, the wheel and the drawing are its own, and the list's rows
are not built. Opening it is no `Command`, so no policy check: like folding, it
changes only what one client's box shows, and no agent tool presses a key in a
client's box or returns what it shows. (A process that gets through to the
command line can attach a client of its own, and read the view there as it can
run `list-agent-activity`.) `ActivityView` is pure and knows only wrapped lines,
each with the serial number of its entry. At the newest entry it follows new
ones. Once scrolled, its place is the serial of the entry on the first row and
which of its rows that is, so new entries move nothing; when that entry is
counted again (it gets a new serial) or dropped, the next older one takes its
row. `d` keeps the place too, unless the newest denial is then on the first row:
the view follows, and the place is set aside for a second `d`, which brings back
what was there unless the person has scrolled. A resize that brings the newest
entry to the first row has the view follow as well. The view is drawn again when
the history has changed or something else redraws the client, not when a pane
under it prints, a command runs or time passes. The time zone is read off the
state task when the view opens (`Effect::ReadZone`), and the view is empty until
it arrives.

The tree's box holds its list and, under a divider, a preview of the selected
item: a pane's screen, a window's panes or the active panes of a session's
windows. The server composes it into the box's cells, so the client and the
protocol know nothing of it. `floating::tree::preview` shares the rows and
columns as tmux does and is pure; `previewed` in `state::tree::preview` picks
the panes and `render::preview` cuts their screens. A box under 40x21 has no
preview: the minimum is fixed, where tmux's moves with the length of the list,
and 21 rows are the box's top edge and the 20 rows from which tmux shows its
normal preview whatever that length. The setting `-N` or `v` chose stays with
the view, so it applies again once the box has grown. The preview reads each
pane's live screen (`Screen::live_row`), whatever its scroll offset, and changes
nothing: it resizes no pane, selects none and clears no flag.

A pane counts the changes to its live screen (`Pane::revision`), and a tree
remembers the counts it drew (`Tree::previewed`). A count that has moved, or a
pane that is gone, has the tree drawn again, as a change to its rows or a
command does. A tree with no preview on show remembers none, so output costs it
nothing. A pane on show that prints marks its session `printed`, not `dirty`: a
client whose tree covers the panes is sent no frame for `printed` alone, and
closing the tree has that client drawn again, with what was printed under it.

**A question's box.** `Question` holds what an agent asks and the answer so far:
a highlighted row, the options toggled and a line of text. It differs from the
boxes above in what keeps a person from answering by accident. It ignores keys
until they have paused for 0.5 s (`QuietGuard`), everything typed in the pause
starting it again, be it a prefix, part of a key or a paste, as does a box over
it going away. Enter answers only when nothing else came in its read, only when
there is something to answer, and only once every line of every option it
answers with, each after the one before, was on a frame queued for the client
(`SeenLines`). The server does not know when the terminal drew it, and a newer
frame may take the place of one the client had not taken yet. Until then Enter
highlights the first such option and scrolls on through it, a view at a time. An
option taller than the box is shown from its start when the highlight moves to
it, and when a resize wraps it again, which forgets what was seen of it. The
mouse highlights and scrolls but never answers. A paste goes into its text row,
if that was highlighted and the pause over when the paste began, and never
answers either. With options the row is not highlighted at first, and its
placeholder says to move there, since nothing typed before that is text and
Enter may then answer with an option. The footer names only keys that do
something on the highlighted row (`key_hints`), Enter only while there is an
answer, and leaves out whole those that do not fit, the least needed first
(`Need`); the box is wide enough for the longest footer of any row, so it keeps
its size as the highlight moves and options are toggled. It is the one box that
scrolls, down to a screen of 24x5. Its text is never cut: over a limit, the
question is not shown (`TooLong`). Its frame says who asks, by the id the server
gave the agent, then its own name, then the place of its pane. The name is
shortened first, since the agent chose it and could imitate a place, and a box
too narrow for the id does not fit. What flummux writes before a row is bold,
which no text of the agent's is, so that no text passes for a row.

**A question's summary.** Enter does not send an answer of several options but
shows it once more in the same box (`floating/question/summary.rs`), since what
is toggled may be out of view. The box on screen (`Shown`) holds the `Summary`:
the answer, fixed when it shows, and the question as it was left, its layout,
scroll position and what was seen of it, which Escape, `C-c` and `C-g` put back.
The question itself does not change, so whatever ends or covers it does so to
the summary too. Enter sends only once a frame with the summary's last line was
queued for the client, and scrolls towards that until then. The summary begins a
pause of its own when it shows, and again with each Enter that scrolls it, so no
Enter within 0.5 s of either sends. An Enter held down restarts the pause with
each repeat, so it sends nothing unless its first repeat comes later than 0.5 s.
A resize lays out both, and one that wraps the summary again forgets that its
end was seen. It is drawn as the question is, `Your answer:` in bold.

**Questions.** `prompt-user` is `Command::PromptUser`, which the policy judges
as `client.prompt`; it changes nothing itself. The question is held in
`Questions` (`state/pending/question.rs`) until it ends, apart from the call
that waits for it, which is one late reply (`QuestionCall`). Every way it can
end is a result (`PromptEnd`); only a request that breaks a rule, a refusal, a
cancel and a stopping server are errors. `State::ask_next_question`
runs after every message: it puts the oldest waiting question on the attached
client used most recently, if that client shows none and has no gap running, so
another client that comes into use is asked the next. A question held back by
the gap is one more waiting question, and `State::next_question_due` wakes the
server when the gap ends. The box is built then, as its title says where the
agent's pane is now, and its time counts from then, covered or not. An agent has
at most four unfinished questions, and with no client attached every waiting one
ends. `withdraw-prompt` ends the agent's own question by the id it chose, also
while the person is still asked to allow it. An id that names no question is
remembered, the last 32 of a connection, so a question that comes after its
withdrawal never shows. Such a question, one over a limit, or one over the four,
ends without the person being asked to allow it, but only once the policy did
not deny it: a denied agent gets the denial alone. A question whose confirmation
is open does not count towards the four, so they are counted again after the
`y`. The server does not tell a question still to come from one long over, so
withdrawing one long over makes the next with that id end `withdrawn`. A reload
judges the questions again as it does waits, and ends those it would refuse or
ask about.

A question whose agent's origin pane is on show on the client it would go to
ends `PromptEnd::PaneVisible` with no box, and the bridge tells the agent to ask
in its own session. `State::has_on_show` decides it, by where the pane is now:
in the active window of the client's session, and not under another pane's zoom.
It is judged when the question is asked, before any confirmation, again after
the `y`, and when a waiting question's turn comes. It comes after a withdrawal
and before the limits, since the agent's own session has none. Nothing was on
the screen, so no gap follows. A box already up is judged after every message by
the client it is on (`State::end_questions_in_view`), however the pane came into
view: it would cover the place where the agent asks. It ends the same way, but
with the gap and the pause for keys of a question that goes by itself. Going to
any other window leaves it up, and so does everything with
`close-question-in-view` off. Boxes, trees and a client smaller than the window
are left out on purpose, so that the answer does not change with them.

**A question outlives its call.** Hosts move or end calls that take minutes, so
`prompt-user` may say how long it waits (`wait_ms`), from when it reaches the
server, the time in the queue or at the permission included. When that runs out
the call alone ends, with `PromptEnd::Pending`; nothing on the screen changes.
`await-prompt` then waits for the question by its id. It is no `Command` and has
no kind: like `withdraw-prompt` it reaches only what its own connection was
allowed to ask. One call waits at a time. With none, a question lasts 30 s
(`ORPHAN_LIMIT`), so that an agent that stopped leaves no box, and is then taken
down as if withdrawn, with the prompt that asks to allow it if that is still up.
The gap follows if it had been on the screen. A question that ends meanwhile
keeps its result, an error of a reload or a refusal included, for the rest of
the same 30 s, in memory only. An agent has at most four such results, and a
fifth drops the oldest; they do not count towards the four unfinished questions,
but their ids are in use. A withdrawal drops one, and then does not remember the
id. The cancel of a `prompt-user` ends the question; that of an `await-prompt`
only starts the 30 s, since hosts cancel calls for reasons of their own and the
person may be typing. What is due in one turn is settled in the order of
`State::on_deadline`: a box's own timeout, held keys, the calls that waited long
enough, then the questions without a call. A message handled before that turn
wins, so no deadline loses an answer or an `await-prompt` that came in time. One
answer can be lost: when the host cancels an `await-prompt` while its answer is
on the way, the bridge drops the answer, and the server, which cannot see that,
counts it as given.

**An agent's state.** `report-state` is `Command::ReportState`, which names no
pane: a report is about the actor's own origin pane, so no front end can report
for another agent's, and the policy has no owner to check. The state is kept on
the pane (`Pane::agent`), not on the connection, because some hosts open a
connection for each report. A pane has an agent while a connection of an agent
started in it is there, and moving or closing the pane takes the state along.
`State::settle_agent_states` works out what is shown after every message, last,
whenever a client is removed, which can happen while a frame is drawn, and when
a key ends a box, so that a `next-agent` later in the same read passes over the
agent just answered. What it depends on (reports, questions, confirmations, what
clients show) changes in too many places for each to keep it up to date, and
working it out only when asked could not tell since when it holds, nor whether
the person saw the pane in between. An open question or confirmation is waiting,
whatever was reported. An agent that went idle is finished until the person has
seen its pane: until `State::has_on_show` holds for the client used most
recently, the rule questions use, so another attached client that shows the pane
does not count. The moment the shown state last changed is kept in whole Unix
seconds, as a session's activity is. A state is only what the agent claims.

The pane also keeps the label of the agent in it: with several, that of the one
connected longest, which has the lowest id, so a connection opened for one
report does not change it (`State::seats_changed`). The listing rows carry the
label, the state and its moment (`PaneRow::agent`) and the most urgent state of
a window's panes (`WindowRow::agent_state`, by the order of `AgentState`'s
variants: waiting, finished, working, idle, unknown), and formats read them
there. Agents do not get them: their `list-panes` would tell each agent what
every other one is doing, which nothing needs. `choose-tree -A` sorts its lines
by the same order of states.

`next-agent` has no `Command` of its own. `State::steps_to_next_agent` picks the
pane, by the moment its agent began to wait and then by pane id, and
`State::steps_to` gives the commands a choice in `choose-tree` would run, each
judged by its own kind. Nothing is remembered between two presses: the client's
active pane is the position.

**Notifications.** `State::settle_agent_states` also finds what the person is
notified of outside flummux (`state/notifications.rs`): an agent whose shown
state becomes waiting, an agent outside any pane that begins to ask, and one that
has finished. Finished comes from the report, not from the state of that name,
which exists only while the pane is hidden: a person in another application with
the agent's pane on their screen is the very one to tell. There are three ways
out, each used only if its option turns it on: a bell to every attached client,
`Notification { sequence, title, text }` to every attached client, and one run of
the configured command. The run is an `Effect` for the status bar's job runner,
with a program and arguments in place of a shell line. By default only the bell
is on. The server sends plain text and the client writes the escape sequence, the
same rule as for the clipboard: a server that wrote the bytes could write
anything to a terminal.

Under `when = "unfocused"` one client whose terminal has focus holds a
notification back. The server knows that only from a focus report, so
`ClientEntry::host_focused` has three values: focus that was not reported is
unknown. Unknown counts as focused for what panes are told, as it always did, but
holds no notification back, since a terminal that never reports would otherwise
silence them all. Terminals are asked for the reports
(`State::host_reports_focus`) while `focus-events` is on, and also once an agent
has connected, if there is a way to notify and focus decides. Asking has every
byte the client types decoded into keys and a lone Escape held, which flummux
otherwise avoids. Asking always would change the input of people without agents,
and asking only with `focus-events` would leave the default without effect for
most. So the cost falls on those who gain from it, and `focus-events` alone still
decides whether panes are told. With `allow-programs` and a sequence or a command
set, terminals are asked from attaching on: any pane may notify then, and `when`
would otherwise not hold for someone without agents.

What a program in a pane notifies of goes out the same way
(`State::pane_notifications`), if `allow-programs` is on. It is no `Command`:
like an OSC 52 it is a pane's output, with no actor, and the option is its only
policy. The title is flummux's, and the text begins with `program in` and the
window, with the program's own title after that. So output shown by `cat` cannot
pass for news of an agent, and neither argument of the command can begin with `-`
and be read as an option. It rings no bell: a program that wants one sends BEL,
which `bell-action` judges. A pane has at most 5 sent in any 60 s, by the counter
that also limits `highlight-pane` (`recent.rs`), and the rest are dropped. Only
one that was sent counts, so those held back by focus do not use up the limit.

**The server's own text.** The status bar, messages, boxes and trees are laid
out as cells by `render/text.rs`, with no emulator: programs set some of the
text (a pane's title, a `#()` command's output), but it is only shown, never
acted on, and a control character in it shows as a space. `clusters` alone
says which characters share a cell and how many columns they take, by the
emulator's own rule (`char_width` and `joined_width`, which `screen` passes
on). Measuring, laying out, wrapping and cutting all go through it, so they
cannot disagree, and a test compares the cells with those a pane shows. One
thing differs from a pane: a zero-width joiner shows as U+FFFD, as every hidden
character does, so that one text cannot pass for another. It joins nothing
there, and a joined emoji shows as its parts with U+FFFD between them.

**The status bar.** The bar is cells in the frames the server already sends,
so it needs no change to the wire protocol and the client stays thin. Each
session's bar is expanded once into a `StatusLine` (the left, each window's
entry, the separator and the right, as runs of styled text) and cached in the
state; each client lays the line out at its own width (`render::status_row`)
and draws it on its own first or last row. The line is expanded only for a
session with an attached client, and only when it may have changed: a command
ran, a status reading arrived, the config was reloaded, a window's name
changed outside a command (an automatic rename, a program's `ESC k`), a program
in a window not on show changed a title that the window list shows (looked for
only when `window-status-format` reaches `pane_title`, since programs set
titles often), an agent came to a pane, left it or changed its state (looked for
only when one of the five formats reaches a variable of `Variable::OF_AN_AGENT`,
`StatusOptions::agents`), a pane on
show printed, or the session was going to be redrawn anyway. A changed line
marks its session for redrawing. The window is fitted to the client's
*window area*, its terminal less
the bar's row (a 1-row terminal keeps its row and has no bar), and the session
is sized from its attached clients' areas under `window-size`, not their
terminals, so the session has one size and the layout never shrinks after
sizing. A message line takes the bar's row while the bar is on. With the bar at
the top, pointer positions are moved up a row before they are acted on, whether
the mouse option is on or off. Each frame's placement also keeps the columns of
each window's entry on its bar (none while a message line covers it, and none
of the columns a box covers), so with the option on a left press on one
dispatches `select-window` for it as the person at the client, and the wheel
over one `previous-window` or `next-window`; an event placed with a frame of
another window is dropped first, as anywhere. The bar's expansions share a
budget of 65,536 steps (16 times less than a listing's) and 262,144 bytes, so a
session with thousands of windows or a costly format cannot hold the state task
for long. With the defaults and 10 windows one expansion takes about 4 µs and
laying the line out at 80 columns about 3 µs; a bar that spends the whole
budget, about 5 ms (Apple M2, release build, without session options; see
[Formats](#formats) for the pattern it is of). A tick every `status-interval`
seconds, while the bar is on and a client is attached, starts the `#()`
commands; it is a deadline of the state
task, like a message's timer, and neither it nor what it reports is a
`Command`, since they change nothing a front end asked for and only redraw.
Agents see nothing of the bar. Each tick also reads the local time for the
bar's `%` conversions, off the state task (a time zone lookup can read files),
with `jiff` named only in `local_time.rs`, which also writes the times of
`list-agent-activity` and of an agent's activity in `choose-tree -A`; until the
first reading arrives the conversions expand to nothing.

Each client's outbox has an ordered queue for everything that is not a frame
(at most 64 messages; past that a message is dropped, except that a `Detached`
that does not fit drops the client, and refused host modes are sent again once
the queue drains) and one slot for its newest frame. A frame the client has not
taken when the next is ready is replaced by a full frame, because the client
never saw the frame it would be diffed against. A frame keeps its place after
the messages queued before it, and a replaced frame moves behind those queued
since. So a slow client paints the current screen next, never a backlog. The
server holds at most one frame per client waiting in the slot, besides the one
being written. A full frame is 24 bytes a cell in memory (about 240 KB at
200×50 and 2.4 MB at 500×200) and, depending on colour and script, 70–150 KB
and 0.7–1.5 MB on the wire.

**Terminal titles.** While `set-titles` is on, every render pass works out the
title of each attached client's terminal from `set-titles-string`, for the
pane the client is looking at, and queues `ServerMessage::Title` when it
differs from the last one queued for that client (protocol 11). Like host
modes, a title the client's outbox refuses is offered again on the next pass.
The server marks hidden characters and cuts the title to 1,024 bytes; the
client drops every control character again before writing it with `OSC 0`,
saving the terminal's own title before the first and restoring it when it
leaves, with xterm's title stack (`CSI 22 ; 0 t`, `CSI 23 ; 0 t`), which a
terminal without one ignores. The client holds only the latest title it has
not written.

**The cursor's style.** The shape and the blink a program asks for (DECSCUSR,
and mode 12 for the blink) are part of the cursor in every frame (protocol
19), so a client shows the active pane's. A pane in copy mode and a box that
takes text show the terminal's default cursor. That one may blink, so a blink
turned off is a style of its own, distinct from asking for nothing. The client
remembers the last style it wrote and writes only a change. It writes
`CSI 0 SP q` to go back to the default, and as it leaves if it wrote any style.
That is what tmux falls back to for a terminal whose terminfo entry has no
`Se`; flummux reads no terminfo. A full reset (RIS) and a respawn of the pane
keep the shape and end the blink, as in tmux. The shape is all that a respawn
takes from the old screen to the new.

**Skipping unchanged rows: measured 2026-12-05, not needed yet.** The
profile was taken on a release build on an Apple M2 (8 cores) under macOS,
on a host loaded by other builds, so the medians are reliable and the p99s
are upper bounds, not a baseline. Linux, whose PTY reads can be larger, was
not measured. Frame building (a snapshot once per session, then compose and
diff once per client) costs about 1 ns per cell plus 5.5 ns per cell per
client. Diff is about half of it and compose a third. Medians are 12–15 µs
(80×24), 71–86 µs (200×60) and 640–715 µs (500×200) with one client, and
42–52 µs, 255–362 µs and 2.2–2.8 ms with four.

| Case | 80×24, 1 / 4 clients | 200×60, 1 / 4 clients | 500×200, 1 / 4 clients | Rows that differ (a flag would mark) |
|---|---|---|---|---|
| Prompt, one cell changes | 15 / 45 | 77 / 269 | 640 / 2,816 | 0.5–4.2 % (the same) |
| `yes` flood, 1 KiB read | 15 / 47 | 86 / 362 | 656 / 2,273 | 0 % (all) |
| `seq` flood, 1 KiB read | 13 / 47 | 79 / 275 | 715 / 2,571 | 96–99.5 % (all) |
| vim page-down | 15 / 52 | 82 / 290 | 671 / 2,236 | 100 % (all) |
| htop-like repaint | 12 / 42 | 71 / 255 | 650 / 2,600 | 1.0–8.3 % (all) |

Render medians in µs. The last column is the share of rows that differ and,
in brackets, the share a write-and-scroll flag would mark.

Per-row dirty flags would not help the cases that cost time. They save
nearly all the work only when one row changes (a prompt, typing), where
frames are rare and already cheap. In floods, full-screen redraws and
repaints, every row is scrolled or rewritten, so a flag marks every row and
saves nothing. They are worth revisiting only if a case appears where frames
are frequent and most rows stay unchanged.

During a flood from one pane that the state task keeps up with, the server
renders once per PTY read (1 KiB on
macOS), not once per 16 ms, so frame building takes 11–84 % of the state
task's time. Pacing frames, rendering at most once per short interval while
output keeps arriving, is the change the profile points at: in the same runs,
pacing at 4 or 16 ms cut the render share to 0.1–40 %. It delays an echo by up
to the interval, so it is a separate decision, not made here.

Terminals disagree on how wide a character is: an emoji with a variation
selector, a joined emoji, a letter or line of ambiguous width. So the client
trusts the host terminal's cursor only after an ASCII character without
marks. After any other it moves the cursor to where the server has the
next cell before it prints that cell, and a character the host draws at another
width cannot shift the rest of the row or the pane beside it. The characters
that share a cell are printed in one piece, since a terminal may join only what
is printed without a break. A host that does not join them draws them wider,
over the cells to their right, until those are painted again. A host may also
join two cells that are separate in the pane, such as two lone regional
indicators side by side, even after a cursor move. A column then stays empty,
which the client cannot prevent. A move takes up to 10 bytes: a 200×60 screen
full of CJK grows from 19 to 68 kB, recorded sessions of vim, less, htop and a
shell by about 1 % or less when painted once per 1 KiB of output.

Round-trip tests in the `flummux` crate check the two halves together: they
feed output to a pane's emulator, paint every frame the server would send, feed
the painted bytes to a second emulator and compare the screens cell by cell and
the cursor. Two tests have the second emulator draw a character at another
width. One checks that only that character's columns differ, the other that at
the right edge only the end of its own row does. The server's `LonePane`
and the client's `FramePainter` exist only for them, take and give only bytes
and protocol types, and reach no server or client state.

**The host's autowrap.** The client turns the host terminal's line wrapping off
while it paints cells and on again after each paint, which tmux does not do.
Otherwise a character the host draws wider than the server counts it would wrap
at the right edge, and on the last row scroll the whole screen. The host
remembers the user's own setting: the client has it saved (`CSI ? 7 s`) before
the first cells and restored (`CSI ? 7 r`) once, on exit. After a paint it only
turns wrapping on, because VTE (GNOME Terminal) gives a saved mode back only
once and turns it off at the next restore. For the same reason the client leaves
the restore out where it cannot know that one is due: after a first paint that
was not written whole, and when it tries a failed teardown again. The host is
asked nothing.

A cell that ends in the last column and holds plain marks, such as an accent, a
Thai vowel or the letters of a decomposed Hangul syllable, is printed with
wrapping on. With wrapping off, tmux as the host leaves its cursor on the last
column and puts the marks on the character before, or drops them. The plain
marks are a list (`paint/plain_marks.rs` in the client): the nonspacing marks of
the scripts in wide use, the vowels and finals of Hangul, the tags of a flag and
a zero-width joiner that ends the cell. Terminals agree that these take no
column, so they cannot make the line wrap; only a first character that the host
draws wider can. Wrapping stays off for every other mark, since terminals
disagree on many: tmux gives a soft hyphen a column, and others give one to a
vowel sign drawn beside its letter, as in Bengali and Tamil. It also stays off
for an emoji selector, a skin tone, a flag's second half, and what follows a
zero-width joiner. tmux as the host therefore drops or misplaces parts of such a
character at the right edge: a thumb loses its skin tone, a family shows as its
first member, and a soft hyphen covers its letter.

A host that cannot save modes ignores both sequences, among them Alacritty,
WezTerm, Windows Terminal, iTerm2 before 3.7.10, the terminals of VS Code and
JetBrains, the Linux console, GNU screen, Zellij, mosh, tmux and flummux itself.
st ignores the restore and takes the save for "save cursor", which does no harm
on the alternate screen. Such a host ends with wrapping on, also for a user who
had turned it off.
So does any host after a client killed with SIGKILL between two paints, and
after a failed write where the restore is left out.

The client paints on a dedicated thread that is the only writer to the host
terminal. The loop that forwards input hands it work in slots (`Slots` in
the client's `renderer.rs`), never a queue: each slot keeps only the latest
value, and newer frames are folded into the unpainted one. The one exception is
a list of up to 8 notifications not yet written, the oldest dropped past that:
each says something else, so the latest cannot stand for the others. A terminal that stops reading
never holds up input or a detach, and the client's pending output stays
bounded however long the stall lasts. One path is left as it is: after a stop
signal or the end of the input, if the terminal never reads again, the paint thread stays blocked in
its write and cannot be joined; the client restores the terminal's termios
state and exits, and the thread ends with the process.

**The host clipboard.** Setting the clipboard of the terminal a client runs in
(`set-buffer -w`, and copy mode) is one server message,
`SetClipboard { text }`, sent only to an attached client, with at most a paste
buffer's 1 MiB of text. The server sends text, never escape sequences: the
client encodes it as OSC 52 (`ESC ] 52 ; c ; BASE64 BEL`, base64 written by
hand, no dependency) and its paint thread writes it before the next frame, so
nothing else writes the host terminal. A newer text not yet written replaces
an older one. A close the client waits for without a bound (detach, server
end) writes the text still pending after the teardown, in a write of its own,
so restoring the terminal never waits behind it. A close bounded by the
grace of a stop signal or of the end of the input never starts that write: a write cut off when the grace runs
out would leave the terminal inside an unterminated OSC 52, taking what the
shell prints next as clipboard data. Whether a close is bounded is part of the
close request itself, published in the same step, and a stop that comes after
an unbounded close makes it bounded, so a write not yet started never starts.
The paint thread encodes the whole OSC 52 first and checks that the close is
still unbounded as its last step before the write call, so a stop during the
encoding stops the copy too. A stop after that check finds the write under
way and can still cut it off, since a blocking write is never cancelled; the
copy is then lost, as is any write a stop cuts off. The `set-clipboard` option decides who may
cause one: a person's command unless it is `off`, an agent's only with the
dangerous kind `client.clipboard`, and a program in a pane, with OSC 52, only
under `on`. That last path is not a `Command`: like a title, it is a pane's
output, with no actor, and the option is its only policy. Copy mode hands its
text to `Command::copy`, which makes a new automatic buffer (or, for an
append, adds to the newest one) and sends it to the clipboard of the client
the copy was made from: the person's own, or from the command line the
client used most recently of those attached to the session.

### Layouts: tmux's presets as chains of the binary tree

The layout of a window is a binary tree of splits. `select-layout` builds
tmux's seven presets in that same tree, with no n-ary node: a row of n panes is
a right-nested chain of n-1 splits, each storing the exact cells of its first
pane against the cells it divides, so the window's current size gives tmux's
cells and a later resize scales them in proportion, as it does for any split.
The last preset applied is a field of the layout, kept through splits, swaps,
rotations and closed panes. `swap-pane` and `rotate-window` only relabel the
leaves, so they never change a rectangle. The mirrored main presets put the
main pane last in the layout order, as it is last on the screen, and the next
preset puts it first again. Changing what a border inside a chain does under
`resize-pane` (it moves against the rest of the chain, not one neighbour) is
the cost of not rewriting the tree.

### Copy-mode search: literal text on the state task, within a budget

A search in copy mode runs on the state task, over the copy mode's frozen copy
of the history, never the live terminal. It builds text from the copy in
pieces of 64 rows (the text a copy of the same cells gives: rows joined by
wrapping are joined, a wide character is one character, blanks past a line's
end are left out) and finds its pattern in them literally with `str::find`
and `str::rfind`, with smart case: a pattern with no uppercase letter is
matched against text folded to lowercase one character for one, so positions
in the text map back to cells. Plain text, not regular expressions: measured
on an Apple M2 over 50,000 lines of 80 columns with no match, `regex-lite`
(already a dependency) takes 47–64 ms for a plain word and far longer for an
alternation or a pathological pattern, and its cost per byte depends on the
pattern, so no count of bytes bounds its time on the state task. A literal
search costs a few nanoseconds per byte of text whatever the pattern, so a
count of bytes does bound it. The names stay tmux's (`search-forward` and the
rest), so a regular-expression engine can be added later behind the same
`Needle` seam.

One search command, all of its `-N` repeats together, stops building text
once it has built `SEARCH_BUDGET` = 2 MiB, so it builds at most that and one
piece more. A piece is 64 rows of the copy and, when the last of them wraps,
the rows after it that a match can run into: they are read whole until they
give 255 characters (a match is at most 256 bytes), so at most 255
characters and one row, and the characters past 255 are then cut off. A
piece costs every byte of text built for it, the cut-off bytes included, or
the cells read to build it when those are more: finding where a row's text
ends may read every cell of the row, and history keeps blank cells that are
not default ones (a coloured background), so rows of them, which build
little text, still spend the budget at the pace their cells are read. A
cell gives at most 17 characters (one and 16 marks) of at most 4
bytes each, so a row of C columns builds at most 68·C bytes and reads at
most C cells, and one command costs at most `SEARCH_BUDGET` plus 65 such
rows and 1,020 bytes (255 characters) more. A `-N` repeat starts
only while budget is left, and every piece that finds a match holds the
match's text and so costs at least a byte, so repeats never run unbudgeted.
A counted search whose budget runs out after at least one match succeeds at
the last match it reached, short of the count; one that runs out before any
match stops as described next.
Measured in a release build on an Apple M2, a search that spends the whole
budget without a match takes about 12 ms; 4 MiB took 24 ms at best, more than
one key should hold the server for, so a history of 50,000 lines of 80
columns with no match takes a search and one `n`. A
search that spends the budget stops with an error saying so, leaves the cursor
where it was and remembers where it stopped: `search-again` next, with the
cursor not moved since, goes on from there, keeping its starting point for the
wrap. Every command scans at least one piece, so repeating always makes
progress. A time bound (tmux stops after 10 s) is not deterministic or
testable; continuing by itself across turns would need a scheduler hook and
rules for the keys typed meanwhile; an index of the whole copy would cost
O(history) on every `prefix [`.

Highlighting is bounded by what shows, not by the history: a frame of a pane
in copy mode builds text for the rows on show and at most 255 characters on
either side (a match is at most 256 bytes), reading at most one row past
those characters, finds the matches in it and paints them in
`copy-mode-match-style` and the one at the cursor in
`copy-mode-current-match-style`, with the selection over them. Matches are
mapped to cells and painted in one forward walk, so a frame costs time in
proportion to the cells on show plus the matches, not their product. The
pass has a budget of its own, measured like a search's and sized from the
view, not the copy: a view of R rows and C columns may cost (R + 2)·(68·C + 1)
bytes and 510 characters (2,040 bytes) more, what its rows and a match's
reach on either side cost at most when the copy is no wider than the view, so
then it never runs out. A copy keeps the width it was frozen at, so after the
pane narrows its rows can be wider than the view; the pass then reads no
further row once it has spent the budget, so a frame costs at most the budget,
one row of the copy and 255 characters more, and the rows after are not
marked. The match a search put the cursor on is still marked: when the pass
stopped short of it, its own row and the rows it runs into are read for it,
at most two rows and 255 characters more. Each row is read once.
Measured in a release build on an Apple M2, a 500×200 view of 99,800
one-letter matches (every cell but each row's last) takes about 2 ms per
frame, against about 0.3 ms with no search; a view with fewer matches costs
less. The highlights
are composed into the frame by the server, so nothing new crosses the wire.

With no selection, `copy-selection`, `append-selection` and their variants take
the search match at the cursor: the current match, or else the one that ends
just before the cursor. It is found with the marks the view is drawn from, so
what is copied is what is highlighted. The copy runs that pass once, at the
width the copy was frozen at, where the budget never runs out, so a match on a
row a narrowed pane leaves unmarked is still copied. The rule is tmux's, with
two departures. The match can be copied until copy mode ends, because the
highlights stay that long; tmux drops them earlier. And a match partly off the
view is copied whole, because a copied hash that lacks its end is of no use;
tmux copies only the part on the view, or nothing.

Searching is a `Command` (`CopyModeSearch`, kind `pane.scroll`), also checked
as `pane.read`, since whether it finds a match tells what the history holds.

The text typed into a search belongs to whoever typed it: the remembered
search (`LastSearch`) records the agent that typed it, or none for a person.
A person may repeat any search, so `n` after an agent's search goes on with
it. An agent may repeat only a search it typed; any other repeat fails as
`no search to repeat`, as if none were remembered, before it searches. The
policy checks authorise the pane, not another actor's text, and a repeat that
ran would tell the agent, besides any error quoting the text, whether that
text occurs in a copy it can fill with output of its choosing: a one-bit
oracle that guessing can turn into the text. For the same reason an
agent's `copy-selection`, `append-selection` or variant of these takes, with
no selection, a match only of a search the agent typed, since the buffer would
hold the text; otherwise it does what it does with no match. So no reply, error
or audit line an agent gets holds search text it did not supply.

### Concurrency: tokio, with an actor owning the state

`rmcp` requires `tokio`, and we use it throughout.

- One task owns all multiplexer state (sessions, windows, panes, layouts) and
  handles messages one at a time. This state needs no locks.
- Each PTY reader and each client connection is a separate task that sends
  messages to the state task. What a client sent before it hung up is still
  read, even when writing to it fails first.
  The same holds the other way: what the server queued for a client before it
  stopped is still written when the client's next message finds the state task
  gone, and a client that finds the connection closed as it sends still reads
  what the server said before, so its exit line gives the server's reason.
- The state task never waits, with one exception on macOS: reading the directory
  a pane is in (see `pane_current_path` below). Work that can block (reading a
  configuration file, checking a directory, starting a pane's process: fork,
  `chdir`, `exec`) is queued as an effect, run on tokio's blocking pool, and its
  result comes back to the state task as a message.
- A new pane is in its window from the moment the command that creates it
  runs. Until its process prints it shows nothing, and what is typed into it
  waits in its input backlog. If its process cannot start, the pane closes as
  if its process had exited, and the clients attached to its session are
  told why: with a message or, when that ends the session, with an error
  just before they are detached.
- A start carries the directory it is to happen in, and whether it was named
  for that start (an agent's `cwd`, or the `-c` of `new-window`, `split-window`
  and `respawn-pane`) or is one the session or
  the pane remembers. Whether it can be used is found out on the blocking
  pool, just before the process starts: a remembered one that cannot be used
  gives way to the home directory and then `/`, and a named one fails the
  start. `respawn-pane -k` with a named directory has it checked as an effect
  first. The old program runs on and takes input until the result comes back,
  and is hung up only if it is good, so a bad directory stops nothing.
- Some replies come later than their request: a new pane's once its process
  has started (the line `new -P` shows on the client it attached is held the
  same way, and several clients can wait for one
  start), an agent's `source-file` once its file has been applied or has
  failed (a newer `source-file` answers it as superseded), an agent's
  wait, question or confirmation, and a `list-agent-activity` once its text
  has been written. One registry in the state
  holds them all, by connection and request id, and answers each exactly
  once: when what it waits for happens, when its pane closes, when its time
  is up, when the agent cancels it, or with `server exited` when the server
  stops (a start still held is told instead that its pane closed). When its
  connection goes it is dropped.
- An agent's wait is matched off the state task. A search can cost far more than
  the text it reads, and the agent chooses both the pattern and, in a pane of
  its own, the text. So each turn the state task only strips what the pane
  printed to plain text, keeps the latest 64 KiB for the reply and hands the
  turn's text to the wait's matcher without waiting. The matcher searches each
  piece it is handed together with the 4 KiB before it, so a match that a turn's
  end cut in two is found if it is at most that long, and a longer one that
  spans turns is not. The matcher runs each search on tokio's blocking pool, one
  at a time, and sends a match to the state task as a message. When it falls
  behind, the state task stops handing it text until it catches up, and then
  hands it the kept text to search afresh. So once output pauses the pattern has
  been searched against the latest 64 KiB, but text that left them during a
  flood may never be searched. A match that arrives after quiet, the timeout or
  the pane closing has ended the wait is ignored. The state task does bounded
  work per turn for each wait: in proportion to the bytes the turn fed, never a
  search. With 32 waits on one pane, each with a 1,024-byte pattern and 64 KiB
  already kept, a turn of 4 KiB costs about 0.6 ms more than with no wait and
  one of 64 KiB about 9 ms more (about 4.5 ns a byte for each wait, on an Apple
  M2 in a release build). One search of such a pattern over 1 KiB of text built
  to defeat it takes about 13 ms, which is why searches never run on the state
  task. Quiet and the timeout are deadlines on the server's clock, and a wait
  that ends on an exit reads its pane's foreground process group every 100 ms on
  the same clock, never per turn of output. A command that starts and ends
  between two checks is missed. A wait's text starts at an output cursor:
  each pane counts the bytes read from its PTY since it was created (the
  bytes fed, counted in the pane's `RecentOutput` in the state, plus its
  backlog), and `send-keys` and `paste-buffer` answer an agent with the
  cursor once its keys are queued (protocol 18), where it may read the pane
  outright. A wait given that cursor as
  `after` reads from it, including what the pane printed before the call:
  once an agent has been handed a cursor on a pane, `RecentOutput` keeps the
  latest 64 KiB of the bytes fed to it, and never more. Only then, so that a
  person's untouched panes keep nothing an agent with `pane.read` could read
  back, such as what a full-screen program showed or `clear` erased; and
  every cursor an agent holds has its output kept. It keeps fed bytes, since
  the backlog already holds the rest.
  Each byte that leaves the kept bytes is stripped as it leaves, so the
  oldest kept byte carries the stripper's state and a wait from any kept
  cursor strips as it would have from where keeping began or a respawn
  started the program (the same per-byte work a wait does, for kept panes
  only; where keeping began nothing earlier is known, so the stripper starts
  afresh there). No match joins two programs' output: no wait is held across
  a respawn, and the text a wait's matcher is handed afresh or caught up on
  comes in one piece per program, each searched on its own.
  A kill respawn drops the old program's backlog unfed and ends the waits on
  the pane first, each marked cut whose cursor lies in that backlog.
  Closing a pane drops its backlog too, at its next turn, and a wait ended
  by the closing is marked cut the same way.
  A process can exit before its last read is fed, when a write to its pane
  fails. A pane `remain-on-exit` keeps is then dead at once, but shows its
  dead line and ends its waits only once that read is fed, so each wait reads
  all of it; a respawn before then drops it and ends the waits as a kill
  respawn does.
  Until then, as while a kill respawn waits for the old process, the pane has
  no process to ask, so the 100 ms check cannot find that a command exited.
  A wait begun on a pane that has shown its dead line is not held: it is
  answered `exit` at once, with the text from its `after`, and its pattern is
  not searched for.
  On a live pane a check that finds the command gone ends the wait only once
  the backlog it found is fed, not what is read later, which another program
  may print without end. An exit so found ends the wait then even if the
  pane has no process to ask by that time. A pane whose backlog holds output of
  the wait's is not quiet. So neither ends a wait before the start it asked for
  is fed; the timeout may.
  At a respawn `RecentOutput` drops what precedes the old program's output, if
  that program printed, so it marks one boundary between programs and keeps two
  programs' output at most, even when more would fit in 64 KiB. A respawn that
  drops a backlog clears it, as the bytes would no longer run on.
  A wait given `after` strips all the kept bytes, from the state above, on
  the state task when it starts (at most 64 KiB, about 0.3 ms), those before
  its cursor only to keep the stripper's place in an escape sequence, and
  `Awaiting::begin` hands the text from its cursor on to its matcher just before
  the wait is held, so a match in it ends the wait though the pane prints
  nothing more.
- Pane input. What is typed into a pane (keys, pastes, `send-keys`, an agent's
  input) waits in the pane's input queue for its writer task, up to 16 MiB
  (`INPUT_BACKLOG`, the largest message); a write that would not fit is refused
  whole and the pane is reported busy. The terminal's replies to its program
  (cursor position, device attributes, mode reports, the name and version, the
  colours of a client's terminal) join the same queue, so the
  writer delivers them in order with the input queued before them, and writes
  each write whole before starting the next: a reply never lands inside one
  write, so never inside a key's bytes or a paste that arrived in one read. A
  bracketed paste the host terminal delivers over several client reads reaches
  the pane as several writes, and a reply can fall between two of them, so the
  program sees it inside the paste; replies are not held back while a paste is
  open, as in tmux. Replies count against their own 64 KiB (`REPLY_BACKLOG`), so
  typed input never crowds out a reply and replies never take typed input's
  room. A program asks a few questions and reads the answers; only one that
  keeps asking without reading its input reaches the bound, and the replies past
  it are dropped, counted in a warning logged at once, then at most every 10 s
  per pane, and once more for the rest when the pane closes. Sizes travel apart
  from the queue, so input never delays a resize, and closing the pane frees
  whatever is still queued. Replies are not commands: they come from feeding the
  pane's own output, not from a front end.
- Closing a pane closes its PTY master, which hangs up its process. If the
  process is still running `TEARDOWN_GRACE` (1 s) later, its whole process
  group gets `SIGKILL` (the process is a session leader, so its pid names the
  group), and the process is reaped so its exit status is collected.
  The limit, plainly: the group is signalled only while its leader is
  unreaped, because only then is its pid sure to still name the pane's group.
  So when the leader exits within the grace, members of its group that ignore
  the hang-up are left running. Processes that left the group, such as a
  shell's jobs under job control or anything that called `setsid`, are not
  the pane's and are not killed.
  When the server stops it closes every pane this way, including a pane
  whose start finishes after the stop, and waits for their teardown together
  with its clients' farewells, for at most 2 s in all after its state stops.
  A process that cannot be killed (stuck in the kernel) does not hold the
  exit beyond that. Nor does a start still in flight at the bound: it is
  abandoned with the server, so a process it starts after that has no
  owner, and if it ignores the hang-up it is left running. The wait ends
  the same way whether each teardown reaped its process or failed to (a
  failure is logged), so the server exiting does not prove every pane's
  process is gone.
  A pane that `remain-on-exit` keeps closes its master when it becomes dead
  (`Pane::let_go`), so a dead pane holds no terminal and no task, and a
  program left running on the terminal then gets an error or end of file
  rather than blocking on one that nobody reads. That can be later than the
  exit: a program left behind that keeps printing keeps the pane live while
  its output is read.
- When a read from a pane's PTY or a write to it fails while its process runs,
  the server closes the master, as tmux does. The read task and the write task
  hold it, and each tells the other of its failure; the pane's foreground probe
  refers to it without keeping it open. The close has to be real, because macOS
  holds back a session leader that exits, even a killed one, until its
  terminal's output is read or the master closes. The kernel then hangs up only
  the session leader, so the server sends `SIGHUP` to the whole process group
  as well. After a failed read it waits for the process without a limit, as
  tmux does, so a process that ignores the hang-up and does not need its
  terminal keeps its pane until it ends or its pane is closed. Such a pane is
  still fitted to its layout, but takes no more input and shows no more output.
  After a failed write such a process is killed `TEARDOWN_GRACE` later, as when
  its pane closes. The end of the output is not a failure: a process that closes
  its terminal and runs on is sent nothing.
- A one-shot command-line request that creates a pane (`flummux
  split-window`, `new-window`, `new -d`), like an agent's request that
  creates one, is answered once the pane's process has started or failed to,
  as `source-file` is answered once its file is read. If the pane is closed
  first, the answer is an error saying so. `new -A` is one request: the state
  task finds the session or creates it while handling it, so no client has to
  ask first, and a session it finds is answered at once, unless its first
  process is still starting: then the client waits for that start. It gets the
  error `new -d` gets if the process cannot start or its pane closes first, and
  otherwise the session as it is then, or `can't find session` if it is gone.
- Nothing caps the starts in flight. They are bounded by the blocking pool
  (512 threads by default; past that, further blocking work queues,
  configuration reloads included) and, for each agent, by `pane-limit`. A start
  whose directory is on a hung mount holds one blocking thread for good, as
  does the check of such a directory for `respawn-pane -k`, though neither
  keeps the server from exiting.
- `if-pane-command`'s probe of a pane's foreground process stays on the
  state task, because it makes only system calls that do not wait on I/O.
- `pane_current_path`, the directory of a pane's foreground process, or of the
  program the pane started when that one cannot be read, is read on the state
  task too, only for a format that may show it, and for the status bar only
  when its formats reach the variable (`Format::reaches`). Linux reads a
  procfs link, which waits on nothing. macOS asks the directory's file system
  for its attributes first, so a network mount that does not answer holds the
  state task, as it holds tmux. A listing, a message, a tree and the line
  `new-session -P` prints count an `E:` as showing the variable. So does the
  `-c` of `new-window`, `split-window` and `respawn-pane`, which reads only the
  pane it is expanded against. The status bar
  does not, because it is expanded without anybody asking: someone who never
  named the variable must not be held by it. Reading it elsewhere would make
  every listing and message a late reply.
- The status bar's `#()` commands run off the state task. Each tick queues a
  run, as an effect, of each command that is not still running, for the
  directory of each session on a client's screen: runs and outputs are keyed
  by directory and command, so sessions in one directory share them, a
  command has at most one run at a time in a directory, and there are at most
  16 in all. Outputs of a directory no session has any more are forgotten when
  its last session goes, with the runs still owed there. A run is an async
  task holding no blocking thread while it waits: `/bin/sh -c` in a process
  group of its own, its output read to at most 64 KiB, its last line kept to
  at most 1,024 bytes. Its process group is killed when its output has ended
  and the shell has not exited by the deadline, or at once when the bound or
  the deadline, 10 s after the start, ends the read, and when the run is
  dropped before it has reaped the shell, as when the server stops: a
  stopping server drops its runs and waits for them, within its 2 s grace,
  before it exits, since the runtime would not drop them in time, and
  releases its socket name only once they have ended or the grace is over,
  since a run inherits `FLUMMUX`. A run never has `FLUMMUX_PANE`, not even
  one that a server run by hand in a pane inherited: its `FLUMMUX` would make
  a command trust that id, which names a pane of another server. A
  grandchild that left the group survives, as a pane's would. The line comes back to the state task as
  a message; the line of a run whose command a reload took out of the
  formats is ignored, even once a later reload names the command again (each
  run has an identity its report carries), but its run counts as running until it ends, so neither limit is
  lost across reloads. The directory is looked for on the blocking pool, where
  a hung mount can hold it up; that does not count toward the 10 s, so a stuck
  run keeps its place instead of leaving one more thread behind at each tick.
  A tick owes each command a run in each directory on show, and attaching owes
  one to those never owed one there; what is owed longest starts first, so no
  directory is passed over. One function
  starts the commands owed one, under a single condition: the bar is on, a
  client is attached to a session in the directory, the command is still in
  the formats, fewer than 16 runs go on and none of its own does. It is
  called on every event that can
  make that condition hold: a tick, a run ending, a client attaching and a
  reload. The output is a value, never parsed as a format or a style. Each
  tick also reads the local time on the blocking pool, because a time zone
  lookup can read files; a reading that does not finish is logged and changes
  nothing. Each reading carries an identity, as each run does, so one that
  arrives after a reading queued later is ignored.
- Pane output is fed in turns of bounded work. A read is fed one turn as it
  is handled; what is left joins the back of the queue. Within a batch,
  queued turns and messages (a keystroke, a command, another pane's output,
  a client attach) then alternate. Every pane with a backlog gets a turn
  before any gets a second. While a read's backlog is fed across turns, the
  server renders about every 16 ms, so a frame may show a read part way
  through: a terminal draws as it goes. A read fed in one turn, which is
  every ordinary read, leaves no backlog. If no other pane has a backlog, its
  batch ends once the inbox is empty and is rendered at once; otherwise the
  batch goes on, taking turns for that backlog, until the backlog clears or a
  deadline or frame gap ends it. So a flood of small reads from one pane, with
  no other pane's backlog, is drawn about once per read (see Rendering).
- A keystroke during a flood. Each pane's reader has one read in flight, so
  at most one `Output` per pane with output sits in the inbox ahead of a
  keystroke; the inbox's 1,024 slots and the forwarder's 64 are not what
  bounds it. A keystroke, Ctrl-C included, waits one turn for each message
  ahead of it, and each of those messages takes at most one turn. So the
  wait is at most about two turns per flooding pane, plus one turn for each
  other message ahead of it (a client's command or attach), plus a render for
  each frame gap (16 ms) the wait spans. Measured from an `Input` decoded to its
  bytes written to the PTY (400 keystrokes, release build, server under
  `block_on`), median / p99 in ms:

  | Flood | 80×24 | 200×60 | 500×200 | 4 panes, 500×200 |
  |---|---|---|---|---|
  | `yes` | 0.11 / 0.15 | 0.38 / 0.53 | 0.77 / 1.90 | 0.99 / 3.56 |
  | `seq` | 0.04 / 0.09 | 0.15 / 0.29 | 0.51 / 1.62 | 0.47 / 1.93 |
  | `rep` (the #36 file) | 0.65 / 2.21 | 0.76 / 2.93 | 0.53 / 2.66 | 0.57 / 3.16 |

  Rare maxima of 14–19 ms coincided with renders of the same length and were
  host stalls. Neither a separate client channel nor a smaller inbox is
  needed: the gate already bounds what is ahead of a keystroke, and the
  worst p99 (3.56 ms) is well inside one frame gap (16 ms).
- `serve` must run under `Runtime::block_on`, off the worker threads, as the
  `flummux` binary does. The state task wakes a pane's writer in the middle
  of a batch. Woken from a worker, the writer waits in that worker's LIFO
  slot, which other workers cannot steal, until the batch ends; woken from
  the `block_on` thread, which is not a worker, it goes to the global queue
  and an idle worker runs it at once. From handling to the PTY, under
  `block_on` the median is 0.01–0.02 ms and p99 under 0.6 ms in every case;
  with `serve` spawned on a worker, the `rep` flood gave 8.7 ms median and
  p99 of 13.3 ms (200×60) and 17.6 ms (500×200). This is a documented
  requirement on how `serve` is driven, not one the code checks.
- A panic on any of the server's threads is recorded in its log with the
  thread, the location, the message and a backtrace, whatever
  `RUST_BACKTRACE` says, because a server that a client started has
  `/dev/null` as its stderr. Only the record is added: a panic in the state
  task still ends the server, and one in another task ends that task. The hook
  belongs to the process, so the `flummux` binary installs it, for the server
  role only. Unless `FLUMMUX_LOG` filters the record out or the log cannot be
  written, a log with no such record means the server did not panic. A kill,
  or a crash no hook sees, such as a stack overflow, leaves none.
- A record that the server's log file refuses, as on a full disk, goes to the
  server's stderr. A thread of its own writes it there, because stderr may be a
  pipe that nobody reads: the thread that logs waits for it for at most 2 s,
  and not at all while an earlier record is stuck. Up to 64 records are kept
  for a stuck stderr, and the rest are dropped. Once the fallback has been
  used, a panic is no longer also printed by Rust's own hook, which would wait
  for stderr without a limit. The fallback prints the message instead if
  `FLUMMUX_LOG` filters the record out. The server writes to its log file
  without a lock, so the panic hook, which logs, cannot wait for one. A client
  has no fallback: its terminal belongs to the screen.
- Timers (a held Escape, a message's display time, a synchronized update's
  150 ms, a window's name check 500 ms after its active pane prints or
  changes, a selecting mouse drag scrolling at the top or bottom row of the
  part of the pane the client shows, or beyond it, every 50 ms, and a double
  or triple click's copy, 300 ms after it) are checked before each step of a
  batch (a turn and a message), ahead of the 16 ms frame gap. A due one is acted
  on there, and the batch ends and renders. So a timer is acted on at most
  one step late: the turn and the message under way when it came due (a
  turn is at most about 1.5 ms at 500×200, as measured above), or a render
  under way. A held
  synchronized update (mode 2026) is therefore drawn within 150 ms plus that
  step and the render that shows it, however much output is queued. It is not a
  strict 150 ms.
- Pane sizes are applied in the render that ends a batch (a hidden window's
  only once it is shown), so the latest size wins. That is once per batch
  unless the render finds a client gone: it then renders again, and if
  losing that client changed its session's size, the panes are fitted again.

This rules out a whole class of deadlock and race bugs.

### MCP transport: stdio bridge

Agent hosts launch `flummux mcp` as a subprocess
(`{"command": "flummux", "args": ["mcp"]}`). The bridge connects to the server
over the Unix socket. [mcp.md](mcp.md) says how to set up a host. A build
without the `mcp` feature has no bridge (see [The `mcp`
feature](#the-mcp-feature)).

- Supported by every MCP client.
- No network port. The socket's file permissions are the access control.
- One bridge connection is one agent. The server allots its `AgentId` when the
  bridge sends `AgentHello`, and the MCP client's name is only a label, in logs
  and in pane listings, cut to 32 characters and with every character that is
  not alphanumeric, ASCII punctuation or a plain space replaced by U+FFFD. A
  restarted bridge is a new agent and no longer owns the panes its predecessor
  created.
- `FLUMMUX_PANE` becomes the agent's origin pane if that pane exists when the
  bridge makes its first tool call (it registers as an agent then), so "split
  the pane I'm in" needs no setup. A bridge started outside any pane that asks
  for it gets `no target pane: this agent was not started inside a pane`. The
  origin pane has an agent, whose state it keeps, while such a connection lasts.
- Requests name panes, windows and sessions by id, never by name or by a tmux
  target string. A request that names none means the agent's origin pane, or the
  window or session that holds it. An agent finds ids with the listing tools.
- Calls overlap: each reply carries its request's id. Only a capture or a
  listing holds the connection, until its reply is written, even while a
  prompt asks to confirm it. Any other request whose reply waits (a new
  pane's start, a wait for a pane's output, a question, a confirmation) does
  not, so
  other calls and cancels get through, and a wait of minutes holds neither
  the connection nor the reader.
- When the agent host cancels a call, the bridge sends `Cancel` with its id.
  A reply still waiting is answered `request cancelled` at once. What the
  request started carries on: a new pane still starts. A cancel of a request
  that is not waiting does nothing.
- An agent may have at most 32 requests waiting for a reply. Past that, every
  request but a cancel or a `withdraw-prompt`, which needs no permission
  either, is refused before it runs, reads included, with `too
  many requests waiting for a reply, at most 32 at once: cancel one or wait
  for one to be answered`. A request that reuses the id of one still waiting
  is refused too. A question that no call waits for counts as one of the 32,
  except against the `await-prompt` that would take its place. An `await-prompt`
  whose result is kept does not wait, so it is answered whatever the count.
- If the server goes away (it exits, or drops an agent whose reply it cannot
  queue), the bridge fails its calls and exits with one line on stderr. A
  call in flight then has an unknown outcome, since the server may already
  have run it (a split's pane may be running), and the bridge says so: `the
  flummux server went away before answering: the call may or may not have
  taken effect`. The agent should look before it repeats the call. A call
  made after the connection ended was never sent and gets `the flummux
  server went away`.
- A request is encoded before it is queued, so one over 16 MiB
  (`MAX_MESSAGE_LEN`) fails its own call, `the request is too large and was
  not sent`, and the link goes on: it ends only when the stream ends or fails,
  or the server refuses the agent. The bridge reads lines of up to 64 MiB from
  the host, four times that, because JSON is longer than the message made from
  it and rmcp's own limit of 16 MiB would answer first, with a bare `Invalid
  request`.

- Arguments a tool cannot accept are a protocol error (`Invalid params`). For
  `prompt-user`, `await-prompt` and `withdraw-prompt` they are a tool error, as what the server
  refuses is (`Tool::INVALID_IS_TOOL_ERROR`), so that a plugin has one kind of
  failure to handle wherever a rule is checked.
- A question's text and its answer are never logged. rmcp writes every call and
  its result into its records below info, so those are dropped whatever
  `FLUMMUX_LOG` says.

**Constraint:** in the bridge, stdout carries only MCP messages. Logging goes to
stderr or a file. This is enforced by lint (see `AGENTS.md`).

### Formats

The server has one engine for tmux's `#{…}` format language, in
`crates/flummux-server/src/format.rs`. Every place that takes a format uses
it: the `-F` of the listings, `display-message` and `display-message -p`,
`new-session -P`, `choose-tree`'s line format, the `-c` of `new-window`,
`split-window` and `respawn-pane`, and the status bar. `choose-tree` expands
each line against the listings' own rows (`SessionRow`, `WindowRow`,
`PaneRow`), and every row answers `session_format`, `window_format` and
`pane_format`, which say which kind of row it is.

- **Parse once, expand many.** `Format::parse` checks a format for the rows of
  a scope (session, window or pane) and builds a tree, when the format is read:
  a bad format in a binding is a config error, not a failure at each key
  press. The tree is expanded as often as needed against a `Context`: a row
  that answers variables (anything that implements `Fields`), the user
  options of the row's session, its own before those of `[user-options]` (see
  [Session options](#session-options)), and the current time. A new consumer implements `Fields` for its row.
- **Two sinks.** `expand_text` writes text for a terminal or a script: values
  are escaped (control characters and `\` as `\ooo`) and a style run is
  written back as `#[STYLE]`. `expand_styled` gives runs of text, each in its
  own style, from a base style that `#[default]` returns to, and
  `render::styled_cells` lays them out on a row. A row of cells already shows
  control characters as spaces and bidi characters as U+FFFD, so styled
  output is not escaped; escaping is a property of the output, not of the
  expansion, and comparisons see raw values. `expand_plain` uses the first sink
  with values as they are, for a path that no terminal reads.
- **Values are never parsed.** Styles are found in the format's own text when
  it is parsed. A pane title that holds `#[fg=red]` or `#{pane_id}` is
  inserted as text. tmux parses expanded output for styles, so a program that
  sets its title can restyle the status line; flummux gives up styling that
  comes from a value on purpose. A `#[STYLE]` that holds a sequence to expand
  or, in the config, an environment variable is expanded before it is read as a
  style, so a row's variable whose value is text (a name, a title, a command,
  flags) is an error there; a number, a user option, an environment variable,
  which the config's author chose to put there, and a condition's choice
  between the format's own words are not.
- **`E:` expands only user options.** `#{E:@name}` expands the value of a user
  option as a format, in the context of the format that names it. The user
  wrote it in the config, so expanding it is as safe as the format itself.
  tmux's `E:` works on any variable, which on `pane_title` would run text a
  program controls as a format. For the same reason `E:` expands only what the
  config holds: a session's own value may come from an agent or a script, so
  `E:` inserts it as text.
- **Only the config reads the environment.** `$NAME` in a format of the config
  is an environment variable's value. `Format::parse` has no environment to
  read; the config's readers use `Format::parse_in` or `Format::parse_status`
  and give it the snapshot `ConfigLoader` holds, and a binding passes it on to
  its branches and its `choose-tree` template. The value is a node of its own
  in the tree, so it is never parsed and is escaped as every value is. The
  environment can hold secrets, so a format from a command line or an agent
  never reaches it, and the `Debug` output of the snapshot (`Environment`)
  shows only how many variables it holds.
- **An age is worked out in the expansion.** `t/r` makes a time how long ago it
  was, by the current time in the `Context` (`Context::now`). No row holds an
  age: rows are compared to tell whether a tree is drawn again, and one with an
  age would differ every second.
- **Bounds by count, not time.** A format is at most 1024 bytes and nests at
  most 16 deep; an `E:` nests at most 8 deep; one expansion takes at most
  16,384 steps (each piece of the format it visits, each condition it tests
  and each operand it judges, and what a substitution searches, below) and
  writes at most 65,536 bytes, operands
  included. Over a bound is an error and nothing of the expansion is kept,
  never a silent truncation, so a listing is never shorter than it looks.
  Counts make the worst case deterministic and testable: without the step
  bound, a 1 KiB fan of `E:` references grows exponentially with no output.
- **A listing is bounded as a whole.** A step can write nothing, so the
  bound on a listing's text does not bound the steps of its rows. The rows
  share one `Budget` of 524,288 steps (32 rows at the bound of one
  expansion, 128 a row at the bound of 4096 rows), and past it the listing
  fails. `Format::expand_text` takes its steps out of the budget it is
  given, so a consumer that expands many rows bounds them the same way.
- **Status formats.** The status bar's five format options are parsed with
  `Format::parse_status`, which adds two things to a format of a pane, both
  checked when the config is read. A `%` in the format's own text is a time
  conversion of a `LocalTime` reading (`%%` is a `%`, an unknown one is an
  error); flummux writes the conversions itself, in English, so which exist is
  decided at parse time and tests use fixed times. `#(command)` inserts a
  command's output: the command is taken as written, never expanded and never
  holding a `#`, so no value can reach it. The bar's parts take their steps
  from one budget of 65,536, and their bytes from one of 262,144 (see [Rendering](#rendering-the-server-composes-the-client-paints)),
  and a part that fails shows the error's text. Which of the costly fields the
  bar reads is decided when the config is read. An `E:` counts as showing
  `pane_current_command`. For `pane_current_path` each `E:` is followed into the
  configuration's user options, as for `set-titles-string`; a session's own
  value is text under an `E:`, so it reaches nothing. Every format also has
  `=N:` and `pN:`, which cut and pad a variable's or a user option's value by
  cells.
- **Substitution is paid for before it searches.** `#{s/PATTERN/REPLACEMENT/:NAME}`
  runs `regex-lite` on the state task, over values that programs set. Both texts
  are fixed, unlike in tmux, so the pattern is compiled once, when the format is
  read. Replacing every match can take time in the square of the value's length,
  and `regex-lite` does not say how far a search read (`a.*b|a` reads to the end
  for every match), so each search is charged, before it runs, for the worst it
  could read: for each byte left and one more, a step for each 256 bytes of the
  compiled pattern. For every state it is in, `regex-lite` also copies where
  each group of the pattern starts and ends, even of a group that can never
  match and takes almost no room (`(()()){0}()`). So the charge grows with the
  groups, by the whole of itself for each 16, which keeps a step no slower for
  many groups than it is for one or two. `regex-lite` does not tell the compiled
  size either; it is the smallest of 32 size limits, up to 8,192 bytes, that the
  pattern compiles within, found by bisection in at most six compilations.
  Copy-mode search rejects the same engine because no count of bytes alone
  bounds it; here the charge counts the compiled size as well, and a value is at
  most 4,096 bytes, where copy mode searches a whole history.
- **An environment variable in a pattern is literal text, and never decides
  whether a config loads.** The pattern is compiled first with other text in
  place of each value, so that an error depends only on the text as written and
  not on what a variable holds. A `(` in its place also finds a value inside
  `[…]` or after a `\`, where it could not be literal: only there does the
  pattern still compile. That leaves `regex-lite` the only reader of pattern
  syntax. The values go in last, and one that makes the pattern too large fails
  the expansion, not the config.

The worst cases, measured on an Apple M2 (release build, best of ten while
other builds ran, parse included). A step that looks up a user option costs
the most when the 256 options have 64-byte names that differ only at the end:

| Format | Ends at | Time |
|---|---|---|
| `#{E:@a}`, where `a`, `b` and `c` each hold 100 `E:` references to the next | the step bound | 0.16 ms |
| A fan of `E:` references that ends in options with 64-byte names | the step bound | 0.42 ms |
| A fan of `E:` references to a conditional of 15 arms on 64-byte option names | the step bound | 0.36 ms |
| A fan of `E:` references to `#{\|\|:…}` with 1016 empty operands | the step bound | 0.05 ms |
| `#T` × 512 with a 1024-byte pane title | the byte bound | 0.07 ms |
| `#{s/a*…a*b/x/:@a}` with 54 `a*`, on 1000 `a` | nearly the step bound, in one search | 0.70 ms |
| `#{s/(a{110#})b/x/:pane_current_path}`, on 1091 `a` | nearly the step bound, in one search | 0.97 ms |
| `#{s/(?:a\|a\|…\|a)*b/x/:@a}` with 180 `a` in the pattern, on 600 `a` | nearly the step bound, in one search | 1.2 ms |
| `#{s/(()…()){0#}()a{100#}b/x/:pane_current_path}` with 256 groups, on 31 `a` | nearly the step bound, in one search | 0.20 ms |
| A chain of 16 `s/a*b/x/` on 1000 `a` | nearly the step bound | 0.50 ms |
| Reading 1020 bytes of `s/a{200#}/b/;` in a chain | done | 1.0 ms |
| 1022 bytes of `#{==:…,#T}` nested 16 deep | the byte bound with a 1024-byte title; done with a short one | 0.03 ms |
| `list-panes -a` of 4096 panes, default line | done | 0.8 ms |
| A listing whose rows fan out to conditionals on 64-byte option names | the listing's step bound | 13 ms |
| A listing whose rows are the 54 `a*` above | nearly the listing's step bound | 22 ms |
| A listing whose rows are the `(a{110#})b` above | nearly the listing's step bound | 31 ms |
| A listing whose rows are the 180 alternatives above | nearly the listing's step bound | 36 ms |
| `#T#{E:@e}` on 4096 panes with 1024-byte titles, `e` taking 120 steps of 64-byte names | the text bound, with the listing's steps nearly spent | 17 ms |

The listing rows time the expansion alone. Before it, a listing builds its
rows, looks up each pane's foreground process when its format may show
`pane_current_command`, and the pane's directory when it may show
`pane_current_path` (any format with an `E:` may show both). Each of the two
takes about 4 µs a pane, about 16 ms for 4096 panes. So the longest listing
holds the state task for about 75 ms.

The 180 alternatives are the costliest pattern found, not one proven to be the
costliest: they spend the status bar's budget in 4.5 ms. The times given for the
longest expansion (about 1.3 ms), a bar that spends its budget (about 5 ms) and
the rows of a listing (up to about 40 ms) are theirs with some room.

All of this was measured without session options. A session that has some adds
one lookup, in a second map of at most 256 names, to each step that reads a
user option.

### Session options

`set-option` gives one session options of its own while the server runs. They
live in the `Session`, in a `SessionOptions` store
(`crates/flummux-server/src/session_options.rs`), and `Command::SetOption` is
the only writer.

- **State, not configuration.** An option set at runtime belongs to its
  session as its name does: a rename and a reload keep it, the end of the
  session drops it, and nothing writes it to disk. The configuration stays
  declarative, the file over the defaults. That is why there is no runtime
  global: one that survived a reload would break that rule, one that did not
  would surprise whoever set it, and `[user-options]` is the global form.
- **Looked up by session as a row is written.** Every consumer of formats asks
  the state for the options of the session its row belongs to. The rows do not
  carry them: a window's and a pane's row each copy their session's row, so a
  listing would copy one session's options up to 4096 times.
- **Bounded.** A session holds at most 256 user options, each with a name of at
  most 64 bytes and a value of at most 1024, the limits of `[user-options]`:
  at most 272 KiB. A session needs a pane, so `pane-limit` bounds how many
  sessions one agent can fill.
- **One place decides what a name means.** The command, the wire request and
  the MCP tool carry the name whole, with its `@`, and `session_options.rs`
  says what can be set. The state asks it after the policy check, and the
  parser of a command line asks it first. So every front end gives the same
  answer, and the next option a session can have is added there.
- **`destroy-unattached` ends a session when a client leaves it.**
  `State::client_left` is the one place that learns a client left a live
  session, so a new way to detach or move a client must go through
  `State::attach_client` or `State::detach_client`. The check is tied to a
  client leaving, not to a scan, because a session kept by the policy would
  otherwise end at an unrelated moment. The store records the `Actor` who
  turned it on.

## Safety

Agents can do two different kinds of thing, and they are governed separately.

### 1. Multiplexer actions

Examples are splitting a pane, opening a window, resizing, killing a pane or
killing a session.

- **Safe by default:** actions that only add (a session, a window, a split) are
  allowed to agents. So is `agent.state`: a report changes no pane, takes neither
  focus nor keys, and is only about the agent's own pane.
- **Safe on an agent's own panes:** `pane.resize`, `pane.scroll`, `pane.break`,
  `pane.join`, `pane.swap`, `pane.kill`, `pane.read`, `pane.respawn` and
  `pane.highlight` are allowed on a pane the agent created (`pane.swap` on
  both panes it swaps) and are
  dangerous on any other: a pane can show secrets, so reading another's is
  refused like changing it. `session.kill`, `window.kill`, `window.layout`,
  `session.rename`, `window.rename` and `session.option` are judged by every pane inside: allowed when the agent
  created all of them, dangerous otherwise, so an agent can clean up after
  itself. A pane's creator is its owner for good, through breaking a pane out
  and a reload.
- **`session.option` is a kind of its own**, apart from `session.rename`: an
  option can steer a person's scripts and shows in their status bar, so on
  their session it is theirs to grant, and they can grant it without allowing
  renames.
- **`pane.zoom` is judged by the panes it hides or reveals**, not by the pane
  it zooms: zooming in is allowed when the agent created every pane the zoom
  hides, zooming out when it created the zoomed pane, and in a one-pane window
  when it created that pane. Otherwise it is dangerous.
- **Dangerous actions** (client control such as detaching, moving a human's
  focus by selecting a pane or window, and the own-pane kinds and `pane.zoom`
  beyond the panes the agent created) are denied until the user lists them in
  `[agents] allow`. Moving focus redirects a human's keystrokes, so it is
  treated like controlling a client.
- An agent's `split-window`, `resize-pane`, `kill-pane`, `break-pane`,
  `join-pane`, `select-layout`, `swap-pane` or `rotate-window` that would
  unzoom a window is checked as `pane.zoom` on the zoomed pane, for each
  window it unzooms.
- An agent's `respawn-pane` with `kill` of a pane whose program runs is also
  checked as `pane.kill` on that pane: it stops that program, and an owner who
  denies `pane.kill` has said an agent may not. `pane.respawn` alone only
  starts a program in a dead pane. A respawn whose program cannot start never
  removes the pane: it stays dead, with the start error on it.
- `destroy-unattached` ends a session as `kill-session` does, so an agent must
  pass `session.kill` three times, each for a reason. Turning it on is checked
  because the end comes later, when no one is watching. Taking a client off such
  a session, whichever client it is, is checked because it can be the last one.
  Showing a client the session it is already on takes it off nothing, as in
  tmux, so it is not. A person's yes to that covers no `session.kill`: if the
  client is on another such session by then, the move is judged as a kill they
  were not asked about.
  And the actor who turned it on is judged again when it fires: otherwise an
  agent could turn it on in its own session, wait for a person to open a pane
  there, and end that pane when they detach, and a stricter policy after a
  reload counts too. `State::authorize` is still the only place that asks the
  policy about a command. A confirmed setting is the person's, since nobody can be asked once
  the last client has left. A detach a person is asked about records the
  session it takes each client off, and leaves out a client that no longer
  shows it by the time the person answers: their yes to ending one session
  must not end another. A message to every client of a session leaves such a
  client out too, and either request fails if that leaves none
  (`State::dispatch_confirmed_to`).
  The prompt for a detach or a move that would end the session says so even
  when `session.kill` is allowed and not asked about. It follows the rule that
  ends the session (`State::unattached_end`), not the check of the agent, which
  counts any client. It is judged over all the commands one prompt asks about,
  as a detach takes every client off, and when the prompt is put up. A yes
  covers no more for it.
- An agent may start at most 5 `pane.highlight` highlights in any 60 s, beside
  `pane-limit`, refused before any prompt whatever the lists say.
- **Why `pane.highlight` is shaped as it is.** A highlight pulses the pane's
  border, ripples from its edge (inward across its cells by default, so a lone
  or zoomed pane, which has no border, still shows it), and, when the pane is
  not on show, because its window is not its session's active one or another
  pane is zoomed over it, flags its window with `^` in the status bar until a
  client shows the pane, since a pulse nobody sees draws no eye. The flag is
  the window's: when the pane closes or moves to another window, it stays
  until a client shows the window. The ripple only
  ever tints cells' background: by default only the pane's own cells, and the
  cells of the panes around it only when the person opts in with
  `highlight-ripple-direction`, never over a border. Only a requested
  highlight ripples: an agent's typing pulse stays on the border. It is an
  own-panes kind because on a person's pane, drawing their eye is a kind of
  message on their screen, which is theirs to grant, while on the agent's own
  pane it can already pulse the border by typing. It is not `client.message`,
  which targets a client, not a pane, and is not harmless on the agent's own
  pane.
  The duration is 100 ms to 10 s (long enough to find a pane), and every
  request runs at least two ticks, because a tick already queued when it
  arrives can use one up before the first frame. Every pulse, an agent's
  typing pulse included, also ends by the clock, because ticks can be dropped
  and stop while every pulse is in a hidden window, behind a zoomed pane, or
  in a window that shows no border and not a request that ripples inward:
  without that it would appear long after its time, when the pane is next
  shown or gets a border.
  With the bound of 5 per 60 s, one agent can never keep a border pulsing, as
  5 x 10 s leaves 10 s of every minute quiet.
  A second highlight restarts the pulse with its own duration, as a second
  typing pulse does, because extending would let repeated calls build an
  arbitrarily long highlight. The caller never picks the effects:
  `pane-highlight-pulse = []` is the person's protection against flashing and
  must hold for every pulse, the ripple included. A highlight never moves
  focus, otherwise it would be a way round `pane.focus` and `window.focus`.
  The state applies the default duration and checks the range, both constants
  of `flummux-protocol`, so every front end gets the same.
- `[agents] pane-limit` caps the panes one agent owns at once, counting a
  pane from the moment it is created, before its process has started,
  whatever the lists say. An agent is one bridge connection, so each
  connection starts a new count and the panes of an agent that has gone keep
  running: the cap guards against one runaway agent, not against a host that
  reconnects or runs several bridges.
- Kinds are capabilities spelled `object.verb` (`pane.zoom`, `pane.focus`,
  `config.reload`), separate from command names because several sources share
  one kind: `select-pane`, `last-pane`, a click and a focusing split all need
  `pane.focus`. An MCP tool maps to a `Command`, and so to its kind and its
  side-effect kinds (`Command::checks`).
  A new command reuses a kind when it exercises the same capability; otherwise
  it adds an `object.verb` and a row to the table in
  [configuration.md](configuration.md#kinds-and-their-defaults). Safe:
  `session.new`, `pane.split`, `window.new`, `server.list` (the lists and
  `has-session`) and `agent.state` (only for the pane the agent runs in). Safe on panes the agent created, dangerous on others:
  `pane.resize`, `pane.scroll`, `pane.break`, `pane.join`, `pane.swap`,
  `pane.kill`, `pane.read` (the
  `capture-pane` read, a wait on output and a copy-mode search), `pane.respawn`, `pane.highlight` and `pane.zoom`, and
  `session.kill`, `window.kill`, `window.layout`, `session.rename`, `window.rename` and `session.option` on every
  pane inside (as above). Safe on paste buffers the agent wrote, dangerous on
  others: `buffer.write` and `buffer.read`. Dangerous: `client.attach`,
  `client.detach`, `client.resize`, `client.switch`, `pane.focus`,
  `window.focus`, `client.message`, `client.prompt`, `server.kill`,
  `client.clipboard` and `agent.activity`. A
  `break-pane` that moves focus also needs `window.focus`. Moving the window on
  show, after which the session may show another, does not need `window.focus`
  by itself: closing that window with `pane.kill` does the same. A `join-pane` that
  moves focus needs `pane.focus` and `window.focus`. `pane.join` is judged by
  the pane it moves, not the pane it goes beside, since splitting any pane is
  safe. `rotate-window`, a `swap-pane` that makes its target active and a zoom
  that names its pane also need `pane.focus`. Text on a human's
  screen could pass for flummux's own, so `client.message` is dangerous, and a
  question takes their keys as well, so `client.prompt` is. What agents did
  tells one agent what others did, and in which panes, so `agent.activity` is
  too.
  `if-pane-command` has no kind: the branch that runs is checked.
- **Paste buffers are owned like panes.** A buffer carries the agent that
  wrote it, or none for a person or a pane's program. A new automatic buffer
  counts as not the agent's, because a person's `prefix ]` pastes it, while a
  new named one only adds, so by default an agent can write a buffer it names
  and paste it into its own pane but cannot read a person's (it may hold a
  password) or choose what the person pastes next. One agent may hold at
  most a quarter of the named buffers, counted by writer, so that it cannot
  take every name from people and other agents. A connection is a new
  agent, so agents together, connected or not, may hold at most three
  quarters, counted by whether an agent wrote a buffer last: an agent that
  reconnects still leaves people a quarter of the names. A buffer belongs
  to whoever last acted to keep it: a person's write or append of text, or
  rename, makes it the person's (empty text is no write and changes
  nothing), clearing both the writer the policy reads and the
  mark the agents' count reads, so the agent loses it as its own and a
  person's command never raises a count agents are held to. Every write
  that changes who holds a named buffer is checked against both bounds in
  one place, and only a write that raises a count past its bound is
  refused, so the bounds hold over any sequence of writes.
  `paste-buffer` is `pane.input`, governed by `input` like any typing, with `buffer.read` on the
  buffer (and `buffer.write` with `-d`) checked beside it. `-d` deletes
  the buffer only once its text is queued for the pane: a paste that types
  nothing keeps it, and says so. A paste the
  person is asked about carries the buffer it would type and that buffer's
  text, so its prompt shows what is typed, and it is refused if the buffer
  holds anything else when it runs, so an agent cannot get a yes for one
  text and type another. `set-buffer -w`
  also needs `client.clipboard`, since the system clipboard reaches every
  program on the person's machine. With `-a` the clipboard gets the whole
  buffer, so an append the person is asked about carries the buffer's text
  too: its prompt shows everything the clipboard gets, and it is refused,
  like a paste, if the buffer changed. A paste, append, rename or delete
  asked about with no name is pinned to the newest automatic buffer of that
  moment, or, when
  there is none, refused if one appears before the person answers, so a
  person who copies something before answering does not have the new copy
  renamed, deleted or appended to. Every buffer has a serial that is never
  reused, and a buffer command a person is asked about records the serial
  of each buffer it names (a rename also that of the buffer it would
  replace): it is refused if a name finds another buffer by the time the
  person answers, so a buffer that took the name while the prompt was up is
  not deleted, renamed, overwritten or pasted. A rename's prompt says it
  replaces a buffer from that record, not from the names when the prompt is
  drawn, so it names the buffer `y` would delete even if that buffer was
  renamed away and back while the prompt waited its turn. A program in a pane sets the clipboard
  only under `set-clipboard = "on"`; that is not checked against `[agents]`,
  which judges requests and not what a pane prints: any text the pane shows
  can hold OSC 52, whoever wrote it.
- The CLI (`flummux <command line>`) dispatches as the human who owns the
  socket, whatever pane it names, so the kinds never apply to it. Instead
  `[agents] command-line = "deny"`, the default, refuses it whole to an
  agent's processes: every command, `new` and `attach`, so that agents go
  through the MCP bridge. `"allow"` lets them run any command as the person.
  - *Who sends it.* When a connection is accepted the server records its
    **lineage** (`peer.rs`): the peer's pid from the socket's credentials, its
    session, and its parents up to the server or init. The server's child in
    that chain, if it leads a session, is a pane's program. `State::sender`
    matches this to the panes agents own and to each agent's **root**, the
    process its own processes descend from, which comes from the bridge's
    lineage: the job of the pane's shell that the bridge is in, or the pane's
    program when that is no shell with job control. So the person's own shell
    beside an agent still works. `$FLUMMUX_PANE` only chooses the target: a
    program can change it, so it never says who is asking.
  - *When it cannot tell.* A peer that could not be read, or one under a pane
    program the state has not heard of yet while an agent's pane is starting,
    is refused if an agent owns a pane or runs in one, and is a person's
    otherwise. A parent the server may not read only ends the chain, since
    some Linux systems hide other users' processes.
  - *Where it is asked.* Once for each request, before it is parsed, so the
    error tells nothing about panes or sessions. Not in `State::dispatch`: a
    command line looks things up before it dispatches, and dispatch also serves
    keys and a client's leaving, which are never refused. A refusal is logged
    with the request's name and never its arguments.
  - *What it is not.* A sandbox: a process cut off from the agent, because a
    parent between them exited, passes for a person's, and so does one started
    from outside, or one that asks another server than its pane's, as each
    server knows only its own panes and agents. The session still gives an
    orphan away where it is matched to a pane's program: in a pane an agent
    owns, or where the root is that program. Where the root is a job, it does not, as a background job of the
    person's shell looks the same. See
    [what the policy does not cover](configuration.md#what-the-policy-does-not-cover).
- Allowing a dangerous action, `input = "any"` or `command-line = "allow"`
  produces a warning whenever the config is loaded, unless `warning = false`. The server shows it to whoever reloaded the config
  (for an agent's reload, the person who confirmed it; from the command line,
  on stderr) and, at start, to the first client that attaches; on screen it
  stays until a key. `request` asks for the user's confirmation: a
  floating box on the client used last, where `[options.prompt]` puts it, names
  the agent and the whole action, never cut and wrapped by width so that no
  character is lost and a space at a break starts the next row, `y` allows it
  once, and `n`, Escape, `confirm-timeout` (timed from when the box shows) or no
  attached client refuses it. An action too long to show in full in a box is
  refused without asking. The action is checked again when it runs. `deny`
  refuses a kind outright.
- Agents may never run `config.reload` (`source-file`) unconfirmed, because a
  reload can change this policy. It is denied by default, `request` is
  accepted (the prompt shows the full path of every file the reload may read) and `allow` is a
  config error.

### 2. Typing into panes

This is a separate permission, `input` in `[agents]`:

- `"own-panes"`: only into panes the agent created itself (the default)
- `"confirm"`: own panes, and others after the user confirms at the prompt
- `"any"`: unrestricted (produces the warning)

Typing into a person's shell gets round `command-line = "deny"`: a `flummux`
command typed there is that shell's, and so the person's. The warning for
`"any"` says so. Under `"confirm"` the person sees the text before they allow
it.

Typing tells an agent nothing of what the pane printed: `send-keys` and
`paste-buffer` return its output cursor only where the agent may also read the
pane outright, asked of `State::authorize` as a capture of it, and `null`
otherwise; the check never refuses the typing or prompts for it.

flummux does **not** try to filter the *shell commands* an agent types.
Aliases, scripts, `eval` or typing one character at a time defeat any such
filter, so a deny-list would give a false sense of security. Command-level
safety is the job of the agent's own permission system.

The config shape is one table; see [configuration.md](configuration.md) for
the full reference:

```toml
[agents]
allow = ["pane.focus"]             # dangerous kinds here trigger the warning
request = []                       # needs the user's confirmation
deny = []                          # refused, even kinds agents have by default
input = "own-panes"                # "own-panes" | "confirm" | "any"
command-line = "deny"              # "deny" | "allow" flummux commands from agents' processes
pane-limit = 32                    # panes one agent may own at once
confirm-timeout = 30000            # ms to answer a confirmation prompt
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
     plugin, now `flummux-navigator`).
   - **3.3, flummux-term (done):** our own terminal emulator in place of
     `alacritty_terminal`, with synchronized updates (mode 2026) held for
     150 ms (released within one step of the state task after that; see
     Concurrency), rendering coalesced when a backlog spans turns (a flood the
     state task keeps up with is still rendered once per read), and each client
     frame painted as one synchronized update.
4. **CLI commands and the MCP bridge (done):** the scripting commands, the
   bridge and a tool for each command an agent can run, the `[agents]` policy
   and attribution of agents, waiting on a pane's output, the confirmation
   prompt and the floating boxes it is drawn in. Its known limitations are in
   [mcp.md](mcp.md#known-limitations).
5. **Copy mode, status bar, scrollback search, `choose-tree` (done) and
   `join-pane`, polish.**

Each milestone gets its own detailed plan before implementation starts.
