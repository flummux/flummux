# flummux as an MCP server

This guide is for a person who wants an AI agent to work in flummux. The
agent's host (an editor, a chat client or a coding agent that speaks the
Model Context Protocol) starts `flummux mcp`, and the agent gets tools to
create sessions, windows and panes, type into them, read what they show, wait
for what they print, and close them. You, at the keyboard, see the same panes
and keep control: a policy in your config says what the agent may do, and
asks you first when you want it to.

The policy is the `[agents]` table. This guide shows how to use it. The
reference, with every kind and its default, is in
[configuration.md](configuration.md#agent-policy). If you are an AI agent
asked to edit a config, read [config-for-agents.md](config-for-agents.md).

## Setting it up

Add flummux to the host's list of MCP servers as a command that talks over
standard input and output:

```json
{"command": "flummux", "args": ["mcp"]}
```

Use a full path for `command` if `flummux` is not on the host's `PATH`. Where
the entry goes, and what the file around it looks like, is the host's own
business: see its documentation.

What the bridge connects to depends on where the host runs it.

- Outside a flummux pane, it connects to the default server, and starts one if
  none runs. A server with no session stays up while the bridge is connected.
- Inside a pane, it connects to that pane's own server (`$FLUMMUX` names it)
  and never starts one.

`-L NAME` picks a server of its own: `["-L", "agent", "mcp"]` talks to the
server called `agent`, and starts it if needed. This is the way to pin a
policy, because that server reads the config you give it and nothing else
shares it. `-f FILE` names the config file, but it is read only when the
bridge starts the server. A server that is already running keeps the policy it
loaded, so `-f` alone does not pin the policy: pair it with a `-L` name that
nothing else has started. If the host itself runs in a pane of another server,
neither server refuses its shell the `flummux` command line
([why](configuration.md#what-the-policy-does-not-cover)).

The bridge writes its logs to stderr, at `warn` unless `FLUMMUX_LOG` says
otherwise. Standard output carries only MCP. The MCP library's own records
below `info` are never written, whatever `FLUMMUX_LOG` says, as they hold every
call and its result.

To see what the agent does, attach to the same server: `flummux attach`, with
the same `-L` name if you gave one. A pane an agent created has a highlight
border, and a pane an agent types into pulses for 3 seconds. An agent's
`highlight-pane` pulses a pane's border and ripples from its edge, inward
across its cells by default, or outward across its neighbours' cells or both
if `highlight-ripple-direction` says so, in `highlight-pane-colour`, which
typing never uses, so you can tell a request to look from an agent typing. If
the pane is not on show, because its window is not its session's active window
or another pane is zoomed over it, the status bar flags its window with `^`
until a client shows the pane. The server logs at least one
line in its log file for every command an agent runs, with the agent, its
label, the kind, the target and whether it was allowed, denied or failed. A
command that needs your confirmation logs "needs confirmation" when it asks, a
"confirmation ended" line saying how it was answered and, if you allowed it,
"allowed" when it runs.

`flummux list-agent-activity` prints the latest of what agents did, a line each,
with the time, the agent and how it went; `-a 3` prints only agent 3, and `-d`
only what was denied or refused. Inside flummux, `a` in `choose-tree -A` shows it
for one pane. No agent tool offers it. It leaves out the state reports that were
allowed, and what the agent's own shell and the programs in its panes do. See
[What agents did](configuration.md#what-agents-did).

## Targets and FLUMMUX_PANE

Tools name what they act on by id, in the form the listings show: `%3` for a
pane, `@2` for a window, `$0` for a session. Find them with `list-panes`,
`list-windows` and `list-sessions`. A tool's result is structured content,
and the same JSON as text, except for `capture-pane`, whose result is the
captured text itself as plain text, with no structured content.

A missing `target` is the pane the agent itself runs in, or the window or
session that holds it. The agent did not create that pane, so the tools that
only work on an agent's own panes refuse it by default. Name a pane the agent
created instead.

The agent's pane is the one `$FLUMMUX_PANE` names, and only when `$FLUMMUX`
names the same server as the bridge connects to (so `-L other` inside a pane
has none). The bridge keeps it if that pane exists at its first tool call.
With none, a call without a target fails with
`no target pane: this agent was not started inside a pane`.

## Tools

A refusal is a tool error reading `<kind> denied: <reason>`. Tools that only
read are annotated as read-only for the host. The tables give each tool's
kind (the name `[agents]` uses), what it takes in brief, and what the default
policy does with it. A tool that takes a `target` also works without one: see
the section above.

### Create

| Tool | Kind | Takes | By default |
|---|---|---|---|
| `new-session` | `session.new` | `name`, `command`, `cwd` | Allowed. Starts a detached session of `default-size`, 80 by 24 unless configured, and returns its ids |
| `new-window` | `window.new` | `target` (a session), `command`, `cwd`, `focus` | Allowed. `focus` also needs `window.focus`, denied by default |
| `split-window` | `pane.split` | `target`, `direction` (`vertical` or `horizontal`), `command`, `cwd`, `focus` | Allowed. `focus` also needs `pane.focus`, denied by default |

`command` is a program and its arguments, run directly (not through a shell)
as you. It defaults to your default command. `cwd` is an absolute path. It must
be a directory you can enter: otherwise the call fails with an error that names
it, and `respawn-pane` with `kill` leaves the running program alone. Without
`cwd`, `new-session` starts in your home directory, and the others start in the
session's directory (`respawn-pane`: in the pane's own, the one it was last
given), or in your home directory if that is gone.

Panes of a session that an agent created have the environment of the server, not
that of the agent's host. Once a person attaches to the session, new panes there
have that person's `SSH_AUTH_SOCK`, `SSH_CONNECTION`, `DISPLAY`,
`WAYLAND_DISPLAY` and `XAUTHORITY`, as in a session the person created: see
[The environment of panes](configuration.md#the-environment-of-panes).

### Arrange

| Tool | Kind | Takes | By default |
|---|---|---|---|
| `select-pane` | `pane.focus` | `target`, `step` (`up`, `down`, `left`, `right`, `next`, `previous`, `last`) | Denied: it moves what you see |
| `select-window` | `window.focus` | `target` | Denied: it moves what you see |
| `resize-pane` | `pane.resize` | `target`, `direction`, `cells` | Allowed on panes the agent created |
| `zoom-pane` | `pane.zoom` | `target` (a window) | Allowed when the agent created every pane the zoom hides, or the zoomed pane when zooming out |
| `scroll-pane` | `pane.scroll` | `target`, `lines` | Allowed on panes the agent created |
| `break-pane` | `pane.break` | `target`, `focus` | Allowed on panes the agent created. `focus` also needs `window.focus`. A window's only pane takes its window along, to a free index |
| `join-pane` | `pane.join` | `target`, `beside`, `direction`, `focus` | Allowed on panes the agent created, beside any pane. `focus` also needs `pane.focus` and `window.focus` |
| `select-layout` | `window.layout` | `target` (a window), `layout` (one of the seven layout names, `next` or `previous`) | Allowed when the agent created every pane in the window |
| `swap-pane` | `pane.swap` | `target`, `with` (a pane id, `next` or `previous`), `focus` | Allowed when the agent created both panes. `focus` also needs `pane.focus`, unless `with` is the target itself, which only unzooms its window |
| `rotate-window` | `window.layout` | `target` (a window), `direction` (`up` or `down`) | Denied until `pane.focus` is allowed, since it changes the active pane; then allowed when the agent created every pane in the window |
| `rename-session` | `session.rename` | `target`, `name` | Allowed when the agent created every pane in the session |
| `rename-window` | `window.rename` | `target`, `name` | Allowed when the agent created every pane in the window. Turns automatic renaming off for the window |
| `set-option` | `session.option` | `target` (a session), `name` (with its `@`, or `destroy-unattached`), `value` or `unset` | Allowed when the agent created every pane in the session. Turning `destroy-unattached` on also needs `session.kill` |

`set-option` gives the session a user option of its own, which your formats
read as `#{@name}`: in your status bar, in `flummux list-sessions -F` and
wherever else [a session's own options](configuration.md#a-sessions-own-options)
show. It takes exactly one of `value`, kept as given, and `unset: true`, which
removes the option. The `list-sessions` tool does not show options.

`set-option` also turns the session's `destroy-unattached` on or off. When it is
on, the session ends once no client shows it, and at once when none does, as in
a session the agent has just created.

### Type

| Tool | Kind | Takes | By default |
|---|---|---|---|
| `send-keys` | `pane.input` | `target`, `keys` (a list of `{"text": ...}` or `{"key": ...}`) | Governed by `input`, not the lists: allowed on panes the agent created |

`text` is typed exactly as given. `key` is one key by its tmux name, such as
`Enter`, `C-c` or `Up`. The list is typed whole or not at all.

`send-keys` returns `{"output_at": N}`: the pane's output cursor (a count of
the bytes it has printed since it was created) when the keys were queued.
Pass it to `wait-for-output` as `after` to read what the keys made the pane
print, even before the wait started, from the latest 64 KiB the server keeps.
It is `null` where the agent may not read the pane outright (`pane.read` is
denied there, or asks you first), so an agent allowed only to type into a pane
is not told how much it printed, and its typing starts no keeping.

### Paste buffers

| Tool | Kind | Takes | By default |
|---|---|---|---|
| `set-buffer` | `buffer.write` | `name`, `text`, `append`, `clipboard`, `new_name` | Allowed on buffers the agent wrote and on a new buffer it names. Without `name` it adds the next automatic buffer, which your `prefix ]` pastes: denied. `clipboard` also needs `client.clipboard`, denied |
| `paste-buffer` | `pane.input` | `target`, `name`, `delete`, `bracket`, `separator` | Governed by `input`: allowed on panes the agent created. Reading the buffer also needs `buffer.read`, and `delete` needs `buffer.write`: both allowed on buffers the agent wrote |
| `delete-buffer` | `buffer.write` | `name` | Allowed on buffers the agent wrote |
| `list-buffers` | `buffer.read` | none | Allowed when the agent wrote every buffer, or there is none |

`new_name` renames a buffer instead of writing it, replacing any buffer
already called that, and cannot be combined with `text`, `append` or
`clipboard`. `set-buffer` returns the buffer's name (null when the text was
empty and nothing changed) and whether its text was sent to the system
clipboard: that of the attached client you used most recently, or of the
client you confirm it on when you are asked, an error when none is attached.
`true` means the message was queued for that client: its terminal does not
acknowledge a clipboard write, and a newer one sent before the client writes
it replaces it. `paste-buffer` types each linefeed as `separator`, a carriage
return by default, and with `bracket` (the default) wraps the text as a
bracketed paste when the pane's program asked for one. Other C0 control
characters and DEL are typed as visible text (`^[` for an escape), but for tab,
carriage return, bell and backspace; `send-keys` types one as it is. It returns
whether anything was typed (`typed`): `false` when there was no buffer to
paste, or nothing was left of the text once its linefeeds were replaced. Then
nothing is typed, no bracket markers either, and the buffer is kept even with
`delete`. It also
returns `output_at`, the pane's output cursor when the paste was queued (at
the call when nothing was typed), to pass to `wait-for-output` as `after`
(`null` where the agent may not read the pane, as for `send-keys`). A
listing's samples
show each control, bidirectional formatting and zero-width character as
U+FFFD.

### Read and wait

| Tool | Kind | Takes | By default |
|---|---|---|---|
| `capture-pane` | `pane.read` | `target`, `start`, `end`, `styles` | Allowed on panes the agent created |
| `wait-for-output` | `pane.read` | `target`, `pattern`, `quiet`, `until_exit`, `timeout`, `after` | Allowed on panes the agent created |
| `list-sessions` | `server.list` | none | Allowed |
| `list-windows` | `server.list` | `target` (a session), `all` | Allowed |
| `list-panes` | `server.list` | `target` (a window or session), `all` | Allowed |

The listings show every session, window and pane, a person's included: ids,
names, sizes, titles, how many clients are attached to each session,
foreground command names, process ids, history sizes and the agent that
created each pane. They do not show what a pane displays.
A `list-panes` row also says whether the pane is dead (`dead`, kept after its
program exited under `remain-on-exit`) and how that program ended
(`dead_status`, the exit status, or `dead_signal`, the signal; `null`
otherwise).
`capture-pane` takes lines as tmux does: 0 is the screen's first row, a
negative number counts into history, and `"-"` is the oldest history line for
`start` or the last row for `end`.

### Manage

| Tool | Kind | Takes | By default |
|---|---|---|---|
| `kill-pane` | `pane.kill` | `target` | Allowed on panes the agent created |
| `respawn-pane` | `pane.respawn` | `target`, `kill`, `command`, `cwd` | Allowed on panes the agent created; `kill` on a pane whose program runs also needs `pane.kill` |
| `highlight-pane` | `pane.highlight` | `target`, `duration` (seconds, 0.1 to 10, default 3; the command line's `-d` takes milliseconds) | Allowed on panes the agent created; at most 5 a minute |
| `kill-window` | `window.kill` | `target` | Allowed when the agent created every pane in the window |
| `kill-session` | `session.kill` | `target` | Allowed when the agent created every pane in the session |
| `display-message` | `client.message` | `target` (a session), `text`, `type`, `position`, `display_time` | Denied: text on your screen could pass for flummux's own |
| `prompt-user` | `client.prompt` | `id`, `text`, `title`, `options`, `multiple`, `allow_text`, `timeout` (seconds), `wait` (seconds) | Denied: a question takes your keys. See [Asking you a question](#asking-you-a-question) |
| `await-prompt` | none | `id`, `wait` (seconds) | Always allowed: it only waits for the agent's own question. See [A question that outlives its call](#a-question-that-outlives-its-call) |
| `withdraw-prompt` | none | `id` | Always allowed: it only takes back the agent's own question |
| `report-state` | `agent.state` | `state` (`working`, `waiting` or `idle`) | Allowed: it only says what the agent is doing in the pane it runs in. See [What an agent is doing](#what-an-agent-is-doing) |
| `detach-client` | `client.detach` | `target` (a session) | Denied. On a session with `destroy-unattached` on, it also needs `session.kill` |
| `source-file` | `config.reload` | `path` | Denied, and can only be asked about: see below |
| `kill-server` | `server.kill` | none | Denied |

`display-message` shows a [message](configuration.md#messages) on every client
attached to the session, as your `[options.message]` says: by default in a box
at the top right for 750 ms. An agent can choose otherwise for one message:

```json
{"text": "Build done", "type": "box", "position": "bottom-left", "display_time": 5000}
```

`type` is `box` or `line`, `position` is one of the values of
`[options.message]` `position` (a line ignores it), and `display_time` is in
milliseconds, at most 60000 (a longer time is an error), where `0` keeps the
message until you type a key. Each one left out comes from your config. An
agent's message takes no keys. What you type still reaches the pane or runs
its binding.

Each client can show up to eight boxes across all positions, warnings
included. Messages stack by position, newest first, growing down from the
top or centre and up from the bottom. Each has its own timer. When one
expires, the others close the gap. A stack that runs out of room drops its
oldest ordinary message first. At the eight-box limit the oldest ordinary
message anywhere on the client goes first. Questions, warnings and prompts
are drawn over an agent's messages. An agent cannot displace a warning.

If warnings leave no room or the box cannot fit on its own, the message
falls back to the separate line. A resize or status bar change can also
move a box that no longer fits alone to the line for the rest of its time.
A warning on the line blocks both explicit lines and fallbacks. In either case the
agent's message is dropped on that client. Dismissing a warning line still
sends the key to the pane or its binding.

The message says which agent sent it, with the id flummux gave the agent and the
name the agent gave itself: its box is titled `From agent 0 claude` instead of
`Message`, and a line starts with `From agent 0 claude: `. The name may be cut
where there is little room. The same fallback applies if the id cannot fit
in the box's title.

Before you allow `client.message`, know that an agent that has it can choose a
position that covers a pane, so its box can hide what is there for up to a
minute at a time, or for the time your config sets if that is longer. What you
type still reaches the pane beneath. No key closes a timed box.

It shows the agent's text exactly as written: no format is expanded and no style
applied, so `#{session_name}` shows as `#{session_name}`. Control characters
show as spaces on a line and as U+FFFD in a box, where a linefeed starts a new
row; bidirectional formatting and zero-width characters show as U+FFFD in both,
so the text cannot hide what it says. It and
`detach-client` are errors when no client is attached.

## The [agents] policy

The policy has three lists of kinds, `allow`, `request` and `deny`, and a few
settings. A kind in `allow` is allowed on every pane, `deny` refuses it on
every pane, and `request` asks you first. A kind in none of them gets its
default, which the tables above and the
[kinds table](configuration.md#kinds-and-their-defaults) give. `[agents]`
restricts agents only: your keys and your own command line are never checked.
An agent that runs in a flummux pane may not use the `flummux` command line from
its shell, nor may any program in a pane an agent created, so that they go
through these tools, unless `command-line` is `"allow"`
([Agent policy](configuration.md#agent-policy)).

### The defaults

```toml
[agents]
allow = []
request = []
deny = []
input = "own-panes"
command-line = "deny"
pane-limit = 32
confirm-timeout = 30000
warning = true
```

This lets an agent create sessions, windows and panes, list everything the
server has, and type into, read, resize, scroll, break out, zoom and close the
panes it created. It may rename or close a session or window, or set a session's
options, only when it created every pane in it. It may say what it is doing in the
pane it runs in. It may not touch a pane it did not create, move
your focus, show text on your screen, ask you a question, detach you, reload the config or stop
the server. It may own 32 panes at once. It may write paste buffers it names
and read, paste and delete the ones it wrote, but may not read or change
yours, add the automatic buffer your `prefix ]` pastes next, or set your
system clipboard. Any program in a pane it created is refused every `flummux`
command, and so is its own shell when the agent runs in a flummux pane. The shell
of a host that runs outside flummux is not
([what the policy does not cover](#what-the-policy-does-not-cover)).

### An agent that may read every pane

```toml
[agents]
allow = ["pane.read"]
```

Now `capture-pane` and `wait-for-output` work on any pane, yours included.
Panes can show secrets, so the server warns when it loads this:
`agents may run dangerous actions: pane.read (set warning = false in [agents]
to hide this)`, all on one line. `warning = false` hides it.

### An agent that must ask before closing anything

```toml
[agents]
request = ["pane.kill", "window.kill", "session.kill"]
confirm-timeout = 60000
```

A kind in `request` asks on every pane, the agent's own included. The prompt
is a rounded box over the panes of one client, in the middle of the terminal
unless `position` under `[options.prompt]` says otherwise. No agent can move it:

```text
╭─ Confirm ──────────────────────────────────────────────────────────────────╮
│ An agent asks to run:                                                      │
│ kill-pane %3 (zsh); if %3 is its window's only pane, that window closes, a │
│ nd if that was its session's last window, the session ends and its clients │
│  are detached                                                              │
│ Asked by agent 0 claude                                                    │
╰─ y allow once · n or Esc deny ─────────────────────────────────────────────╯
```

One line names each action, then who asked. An action is shown whole, never
cut, with every argument that changes what it does: the text it types, the
command it runs, a name or a path, the pane or window it selects and from
where, how far it resizes or scrolls, the lines it captures, and what ends a
wait. The prompts for `kill-pane`, `join-pane` and `kill-window` say that the
session ends, and its clients are detached, if nothing is left in it.
The prompt for a detach that would end a session with
`destroy-unattached` on says so, even when only `client.detach` asks. A command's
arguments are quoted one by one, so `"sh" "-c" "a b"` and `"sh" "-c" "a" "b"`
differ, and the folder it starts in is shown when the agent gave one. A line
too long for the box wraps at the box's edge, inside a word if need be, and
drops no character. Spaces that fall at a break start the next row, so they
show as an indent: `/` at the end of a row followed by ` tmp` is `/ tmp`, and
followed by `tmp` is `/tmp`. One too long to show in full in a prompt is
denied without asking, and so is one whose prompt does not fit the asked
client's screen. A prompt fits only if every character shows: a wide
character on a screen with room for one column does not, and neither do more
combining marks on one character than a cell holds (16), on any screen. The prompt goes to the attached
client that sent input or attached most recently, of any session. Any input
counts, a click or a focus report included. Prompts come one at a time, in the
order the agents asked. A key answers only after 0.5 seconds, so one you were
already typing does not, and a paste never answers.

- `y` allows the action once. It is checked again when it runs, so a reload
  that now denies it, or a pane that has closed, refuses it. A
  `display-message` or `detach-client` leaves out a client that has left the
  session meanwhile, and fails with `every client asked about has left $N`
  only if none is left.
- `n`, Escape, no answer within `confirm-timeout`, or the asked client
  leaving denies it. With no client attached, it is denied at once.

The agent is told which. Its error reads `pane.kill denied: ` and then one of
`the user refused it`, `the user did not answer within [agents]
confirm-timeout`, `needs the user's confirmation, and no client is attached
to ask`, `too long to show the user in a prompt`, `the prompt does not fit
the user's screen` or `the prompt closed before the user answered`. An agent
should not ask again after a refusal unless you ask it to. `confirm-timeout`
is in milliseconds, from 5000 to 600000, and runs from when the prompt is
shown on your screen, not from when the agent asked: a prompt waiting behind
another prompt is not timed until it shows. A message or a `choose-tree` tree
holds no prompt back: the prompt is drawn over it and gets your keys first.

### A locked-down agent

```toml
[agents]
deny = [
  "session.new", "window.new", "pane.split", "pane.resize", "pane.zoom",
  "pane.scroll", "pane.break", "pane.join", "pane.kill", "pane.read",
  "session.kill", "window.kill", "session.rename", "window.rename",
  "buffer.write", "window.layout", "pane.swap", "session.option",
  "agent.state",
]
pane-limit = 0
```

This agent may list and nothing more. It owns no pane, so `send-keys` types
nowhere under `input = "own-panes"`. A listing still shows names, titles and
command names, so a person's work is visible to it.

### Typing and reloading

`input` decides which panes `send-keys` types into: `"own-panes"` (the
default), `"confirm"` (own panes allowed, others ask you, as `request` does)
or `"any"`. `pane.input` is not in the lists: naming it there is an error.

`source-file` reloads the config, which can change the very policy that
governs the agent, so it is never allowed outright. It can be put in
`request` and then needs your `y` each time, and the prompt shows the
full path of every file it may read. Without `path` it reloads the server's own
config file: the one `-f` named, else
[the default file](configuration.md#where-the-file-is). The call returns once
the file has been read and applied, or with why it was not, so the agent's next
call runs under the new policy. If no default file exists, the call
succeeds and every setting, `[agents]` included, goes back to its default. The
agent is not told that no file was found; the person who confirmed the reload
is.

This is refused when the config loads:

```toml-invalid
[agents]
allow = ["config.reload"]
```

## Ownership

An agent owns the panes it created, also after `break-pane` or `join-pane`
moves one and after a reload. A session or window is judged by every pane in it: one pane
the agent did not create makes it someone else's. The options an agent set on a
session belong to the session, and stay when the agent has gone. `pane-limit` counts a pane
from its creation, per agent.

A paste buffer belongs to the agent that wrote it. Replacing its text gives
it to whoever replaced it, and an append by anyone else makes it no
agent's. An agent's rename keeps its writer, and your rename makes the
buffer yours, as your write does: the agent that wrote it can no longer read
or change it as its own. Empty `text` changes nothing, the writer included.
A buffer you or a pane's program wrote is never an agent's.

One bridge connection is one agent. A restarted bridge is a new agent: it no
longer owns its predecessor's panes, which keep running. The label shown in
`list-panes` is the MCP client's own name, cut to 32 characters. It is that of
the agent that created the pane, not of one that runs in it.

## Asking you a question

`prompt-user` asks you a question in a box over your panes and gives the agent
your answer. It is denied until you allow it:

```toml
[agents]
allow = ["client.prompt"]
```

The box shows only while you cannot see the pane the agent runs in. If you can,
the agent is told at once to ask in its own session instead, with the reason
`pane-visible` below. You can see the pane when it is in the current window of
the client you used last and no other pane is zoomed over it. It need not be the
active pane. An agent that was not started in a pane, or whose pane has closed,
always gets the box. A box that is up closes once the client it is on shows the
pane, with the same reason, and what you had typed in it is lost. It stays while
you go to any other window, and with
[`close-question-in-view = false`](configuration.md#options) under
`[options.prompt]` also when you go to the pane.

Allowing it lets the agent's model ask whatever it likes whenever it likes, not
only a plugin of the agent's host, and what you answer goes to that agent. Under
`request = ["client.prompt"]` a confirmation shows you each question first, and
the question itself follows your `y`. A question too long for that confirmation,
or asked with no client attached, is then refused with an error rather than
ending `cannot-show` or `no-client`. No confirmation shows for a question asked
while you can see the agent's pane. [SECURITY.md](../SECURITY.md) says what
you can trust in the box.

```json
{
  "id": "deploy-1",
  "title": "Deploy",
  "text": "Where should this build go?",
  "options": [
    {"label": "staging", "description": "Reset every night"},
    {"label": "production"}
  ],
  "allow_text": true,
  "timeout": 600
}
```

| Field | Value |
|---|---|
| `id` | Required. The agent's name for the question: 1 to 64 bytes, no hidden (control, bidirectional formatting or zero-width) characters |
| `text` | Required. The question, 1 to 2,000 characters |
| `title` | A line over the text, at most 64 characters |
| `options` | 1 to 9 of `{"label": ..., "description": ...}`. A label has 1 to 100 characters. A description is optional and has at most 500 |
| `multiple` | Whether you may choose several options. Default `false`; needs `options` |
| `allow_text` | Whether you may type an answer too. Default `false`; without `options` you always can |
| `timeout` | Seconds until the question goes away, from 1 to 86400, fractions allowed. It counts from when the question first shows. Without it there is no limit |
| `wait` | Seconds the call waits before it returns `pending` and leaves the question open, from 1 to 86400, fractions allowed. It counts from the call. Without it the call waits until the question ends. See [below](#a-question-that-outlives-its-call) |

Line breaks in `text` and in a description are kept. Any other hidden character
shows as U+FFFD, as does a line break in `title` or a label.

The call stays pending until the question ends or its `wait` runs out, and holds
back no other call.
Its result is structured content, and the same JSON as text. An answer is

```json
{"result": "answered", "chosen": [0, 2], "text": null}
```

`chosen` holds the options you chose, counted from 0, in ascending order. `text`
is what you typed, or `null`. With `multiple` both can be set. Any other end is

```json
{"result": "unanswered", "reason": "dismissed"}
```

where `reason` is one of:

| `reason` | What happened |
|---|---|
| `dismissed` | You closed the question |
| `timeout` | Its `timeout` ran out |
| `withdrawn` | The agent took it back |
| `client-gone` | The client it was on detached |
| `no-client` | No client is attached |
| `cannot-show` | A part of it is over its limit, or it does not fit your terminal. Nothing is ever cut |
| `too-many` | The agent already has 4 unfinished questions |
| `pane-visible` | You can see the agent's pane, so no box shows, or the one that was up closed. The agent asks in its own session instead |

`pane-visible` comes with a `message` that tells the agent what to do:

```json
{"result": "unanswered", "reason": "pane-visible", "message": "The person can see your pane: ask the question there, in your own session."}
```

Such a question is over: it does not show later if you leave the pane.

These are tool errors instead:

- a refusal by the policy, which starts with `client.prompt denied: `. A reload
  that no longer allows `client.prompt` outright ends the questions already
  asked with one too
- a call that breaks a rule above, or whose `id` an unfinished question of the
  agent's still has, or one whose result is kept. A title, text, label or description that is too long is
  `cannot-show` instead
- a call that the host cancelled, and a server that stops
- a 33rd request waiting for a reply, as for [any tool](#cancelling-and-waiting)

`withdraw-prompt` takes the `id` of a question and ends it: the call that waits
for it, if one does, returns `withdrawn`. It returns `{}`, whatever the `id`. If
the question has ended and no call has fetched its result yet, that is dropped.
With neither an unfinished question nor such a result, the `id` is remembered
(the last 32 of a connection are), and the next question with it ends
`withdrawn` without showing, so that a withdrawal which overtakes its question
still works. The server cannot tell that from a question whose result was given
or dropped before. So an agent should use a new `id` for every question and
never reuse one. Cancelling the `prompt-user` call or closing the connection
takes the question down as well.

The question goes to the attached client you used last. A client shows one at a
time, and the others wait their turn in the order they reached the server or,
under `request`, in which you allowed them. Calls sent back to back can swap on
the way, so an agent that cares about the order waits for one call to end before
it makes the next. After one that ended in any way but an answer, the next shows
on that client only 5 seconds later, whichever agent asks. Whether you can see
the agent's pane is judged again when a waiting question's turn comes. One that
then ends `pane-visible` was never on your screen, so it starts no 5 seconds. A
`timeout` does not run while a question waits.

The box takes your keys, the prefix included, but ignores them until you have
typed nothing for 0.5 s, so that what you were typing answers nothing.

- Up and Down, or `k` and `j`, move the highlight. `1` to `9` highlight an
  option, or toggle it under `multiple`, where Space toggles the highlighted one
  too.
- The last row, `>`, is where you type an answer, if you may. With `options` you
  must move to it first, as it says while it is empty: `move here to type an
  answer`. While it is highlighted, letters, digits and Space are text. A paste
  goes there only then, with its line breaks as spaces, and never answers.
  Control, bidirectional formatting and zero-width characters are never
  inserted, so an emoji joined by U+200D, such as a family, becomes its members.
  Nor is a combining mark that the box could not show.
- Enter answers. If a chosen option was not yet shown to its end, Enter scrolls
  on through it first. Under `multiple` it shows a [summary](#the-summary) and
  sends nothing yet.
- Escape, `C-c` and `C-g` dismiss the question.
- PageUp and PageDown scroll a question too tall for the terminal. With
  `mouse = true` the wheel scrolls it and a click highlights a row; neither
  answers.

The box's bottom edge names the keys that do something on the highlighted row:
`Esc dismisses`, `Enter answers` (`Enter reviews` under `multiple`) once there
is something to answer with, `Space ticks` on an option under `multiple`,
`1-3 choose` (as many digits as there are options), and `PgDn scrolls` when the
question is too tall. On the `>` row, or with a single option, it says
`Up/Down choose` in place of the digits. A terminal of 80 columns has room for all of
them. On a narrower one the keys that choose are left out first, then Space,
then PgDn, then Enter.

#### A question that outlives its call

You may take minutes to answer, and some hosts end a call that takes that long
or move it to the background, where a hook has no result to read. That is what
`wait` is for. A `prompt-user` whose question is still open after `wait` seconds
returns

```json
{"result": "pending"}
```

Nothing changes on your screen: the question stays where it was, or in the queue,
or waits for your permission, and what you typed stays. The agent then calls
`await-prompt` with the same `id`, straight away, and again after every
`pending`:

```
prompt-user  {"id": "deploy-1", "text": "Deploy?", "wait": 90}   -> {"result": "pending"}
await-prompt {"id": "deploy-1", "wait": 90}                      -> {"result": "pending"}
await-prompt {"id": "deploy-1", "wait": 90}                      -> {"result": "answered", "chosen": [], "text": "yes"}
```

`await-prompt` takes `id` and `wait`, both required, and returns what
`prompt-user` would, or `pending` again. `timeout` is something else: it ends the
question, on your screen too.

- When no call has waited for a question for 30 seconds, it is taken down, so
  that an agent that stopped leaves no box. The next question then shows 5
  seconds later, if this one had been on your screen.
- If you answer between two calls, or the question ends otherwise, an error of
  the policy included, the result is kept for the next call for what is left of
  those 30 seconds. It is given once. An agent has at most 4 kept results; a
  fifth drops the oldest.
- One answer can be lost: if the host cancels an `await-prompt` while its answer
  is on the way, the answer counts as given.
- One call waits for a question at a time. A second is a tool error, as is an
  `id` that is not known: never asked on this connection, withdrawn, or its
  result already given or dropped.
- A question that is still open counts towards the 4 an agent may have, and
  towards its [32 waiting requests](#cancelling-and-waiting) until an
  `await-prompt` takes its place. A kept result counts towards neither, and is
  given also when 32 requests wait.
- Cancelling an `await-prompt` ends that call alone, and the 30 seconds start. An
  `await-prompt` sent right after the cancel can reach the server first, and is
  then refused because a call still waits: try again.

An older flummux refuses `wait` as an unknown field, with a tool error.

#### The summary

Under `multiple`, Enter first shows your answer once more in the same box: the
question, `Your answer:`, the label of each option you ticked, and the text you
typed, if any. The box again ignores your keys until you have typed nothing for
0.5 s, so a second Enter typed at once sends nothing. Nor does an Enter held
down, unless your keyboard waits longer than that before it repeats a key.

- Enter sends the answer. If the end of the summary was not yet in view, Enter
  scrolls on towards it first, and the box ignores your keys for 0.5 s again.
- Escape, `C-c` and `C-g` go back to the question as you left it, and there
  dismiss it.
- PageUp, PageDown and the wheel scroll. Other keys, pastes and clicks do
  nothing.

The bottom edge says `Esc goes back`, `Enter sends` and, when the summary is too
tall, `PgDn scrolls`. The question's `timeout` runs on meanwhile.

#### When a question goes away

If a question that has your keys goes away by itself, what you type next goes
nowhere until you have paused for 0.5 s, so the rest of an answer never runs in
your shell. A warning's box or a prompt that is up meanwhile still takes its
keys.

## What an agent is doing

An agent can tell flummux what it is doing with `report-state`. A state is only
what the agent claims: flummux does not check it and never guesses it from what
a pane prints.

flummux works out one state for the pane, the first of these that fits:

| State | When |
|---|---|
| waiting | the last report is `waiting`, or a question or a confirmation of an agent in the pane is open |
| working | the last report is `working` |
| finished | the last report is `idle`, it came after `working` or `waiting`, and you have not seen the pane since |
| idle | the last report is `idle`, and you have seen the pane since or it followed neither of the others |
| unknown | an agent is connected and none in the pane has reported anything |

The state belongs to the pane, not to the connection that reported it: the last
report of any agent started in the pane counts, and the state moves with the
pane. It goes when the last of those agents disconnects, so an agent that
crashed does not stay "working". An agent counts as connected from its first
tool call. You see a pane under the same rule as in
[Asking you a question](#asking-you-a-question): it is in the current window of
the client you used last, with no other pane zoomed over it.

An agent can report only for the pane it runs in. One started outside any pane
gets `no pane to report a state for: this agent was not started inside a pane`.

The [format variables](configuration.md#formats) `pane_agent`,
`pane_agent_state`, `pane_agent_since` and `window_agent_state` show you the
agent, its state and since when, in the status bar, in `choose-tree` and in
scripts. Of the default formats, only that of `choose-tree -A` names any of
them; the config guide has
[an example](config-guide.md#a-status-bar-of-your-own). Agents do not see them.
The server's log has each change at debug level, as `agent state changed`.

[`next-agent`](configuration.md#bindings) takes you to the next pane whose agent
is waiting. [`choose-tree -A`](configuration.md#bindings) lists every pane with
an agent, the most urgent first, to go to one, or with `a` to read what the
agents of a pane did. There is no tool for either.

When an agent begins to wait or reports `idle` after `working` or `waiting`,
flummux can tell you outside its own screen, by the bell, a desktop notification
or a command: see [Notifications](configuration.md#notifications). There is no
tool that sends one.

To refuse reports, put `agent.state` in `deny`. Under
`request` each report asks you first, and the pane is waiting until you answer.

## Cancelling and waiting

Calls overlap. A capture or a listing holds the connection until its reply is
written, even while a prompt asks to confirm it (under
`request = ["pane.read"]`), so a cancel sent behind it is not read until the
prompt ends: answer it, or wait for `confirm-timeout`. That timeout runs only
once the prompt shows: a prompt queued behind another prompt has no timeout
until then. Other replies that wait (a pane's start, a wait, a confirmation of
another kind) do not hold it.

When a host cancels a call (MCP `notifications/cancelled`), the waiting request
is answered `request cancelled`, and its prompt, if it had one, is taken down
(except a capture's prompt, which cannot be cancelled). A cancelled
`await-prompt` leaves its question open.
Nothing is undone: a pane that was starting still starts. Each agent may have
at most 32 requests waiting. The 33rd fails with `too many requests waiting
for a reply, at most 32 at once: cancel one or wait for one to be answered`.

`wait-for-output` takes a `pattern` (a regular expression in
[`regex-lite`](https://docs.rs/regex-lite) syntax, at most 1,024 bytes),
`quiet` (seconds with nothing printed), `until_exit` (the command in the
foreground exits), and a `timeout` in seconds (default 30, at most 600).
Give at least one of the first three. A command suspended with Ctrl+Z or
sent to the background has not exited, so `until_exit` waits on. It returns
`{ended, text, cut}`. `ended` is one of `pattern`, `quiet`, `exit`, `timeout`
and `pane-closed`, and a timeout is an answer, not an error. A wait on a pane
whose program exits while `remain-on-exit` keeps the pane ends `exit`,
whatever it waited for; if the pane closes instead, it ends `pane-closed`.
The same holds for a pane that is already dead when the wait begins: the wait
ends `exit` at once, whatever it waits for. Its `text` is empty, or with
`after` what the program printed from there, and it ends `exit` even when
`pattern` matches that text.
`text` is what the program printed after the call, or from `after`, at most 64 KiB, and `cut`
says the start was dropped. Under
`request = ["pane.read"]` a wait asks first and starts after your `y`. A
reload keeps a running wait only if the new policy allows it outright.

`after` is an output cursor, the `output_at` that `send-keys` or
`paste-buffer` returned. The wait then reads what the pane printed from that
cursor on, including what it printed before the call. The server keeps the
latest 64 KiB of a pane's output once `send-keys` or `paste-buffer` has
returned a cursor for it to an agent (from when the call runs, whether or not
its reply reaches the agent), so a cursor older than that starts at the
oldest byte kept, with `cut` set. A
cursor ahead of the pane's output is refused. `quiet`, `until_exit` and
`timeout` still count from the call. So an agent that types and then waits
sees the output whatever order and timing its host uses: `send-keys` returns
`{"output_at": N}`, then `wait-for-output` with `after: N` reads everything the
command printed. A cursor taken before the command was typed can also match
output from before the command. A match never spans a `respawn-pane`: what
each program printed is searched on its own. A `respawn-pane` with `kill`
drops the old program's output the server has read but not yet shown, so a
wait whose start lies in it ends `exit` with `cut` set. Closing the pane drops
that output too: such a wait ends `pane-closed` with `cut` set.
A wait on a pane that `remain-on-exit` keeps ends `exit` only once the server
has shown all the output it read; a `respawn-pane` before then drops the rest,
with `cut` set as above. An `until_exit` wait whose command was found gone
earlier can end sooner, as below.
`quiet` ends a wait only once the output the server has read from the wait's
start on is shown, so the reply holds it. `until_exit` ends one only once the
output the server had read when it found the command gone is shown; output read
after that may be left out. The timeout waits for neither.
The kept output is at most that of the pane's current program and of the last
program before it that printed anything, however little that was: a respawn
drops what was printed before the program it replaces if that program printed
anything, and drops all of it when the old program's output was not all shown.
A wait from an older cursor has `cut` set.
Under `request = ["pane.read"]` `send-keys` and `paste-buffer` return no
cursor, so a wait there without `after` reads from its call. One given an
`after` all the same (one taken before a reload, or a number the agent chose)
reads the kept output from it once you confirm, which can hold output no longer
on screen: its prompt names the cursor (`from byte N of its output`).

If the server goes away while a call waits, the agent is told `the flummux
server went away before answering: the call may or may not have taken effect`.

A call too large to send to the server, over 16 MiB, fails alone with `the
request is too large and was not sent: N bytes, at most 16777216`. Other calls
go on, and the agent keeps its panes. Most tools take far less: a paste buffer
holds at most 1 MiB.

## Without the mcp feature

The bridge is a default feature. A build without it does not include the MCP
SDK:

```sh
cargo build --release --locked -p flummux --no-default-features
```

`flummux mcp` then fails with `flummux: this build has no MCP support; rebuild
flummux with its default features (or --features mcp) to get it`. The
`[agents]` table and the server are the same, and such a server serves a
bridge from a full build.

## What the policy does not cover

The policy governs what an agent does through its tools, and refuses its
processes the `flummux` command line. It does not govern what else a program in
a pane does: under `set-clipboard = "on"`, any of them can set your clipboard
and your next paste with OSC 52. Nor is it a sandbox: a process whose parents
have exited (and which, in a pane the agent created or whose own program it is,
has left the pane's session too), or that was started from elsewhere, passes for
yours, and so do the processes of an agent whose host runs outside flummux, and
one that asks another flummux server than the one whose pane it is in.
`flummux list-agent-activity` does not show what the policy does not cover.
Deny `flummux` in the agent's own permission system too, and know that only a
sandbox keeps a shell off the socket. See
[what the policy does not cover](configuration.md#what-the-policy-does-not-cover).

## Known limitations

- An agent has no identity across a bridge restart.
- `pane-limit` counts per connection, not per host.
- Only stdio is served, not HTTP.
- Tools take ids, not names or tmux targets.
- No tool attaches a person's client, and none reaches copy mode: only the
  command line does (`copy-mode`, `send-keys -X`), which an agent's processes
  may use only under `command-line = "allow"`.
  No tool reads the status bar, which is drawn in clients' frames only. Only a
  `source-file` you confirm can change its formats; any other tool changes
  only what they show, such as a window's name or an option of the session
  (`set-option`).
- A wait reads what was printed, not the screen, so a full-screen program
  comes as fragments: use `quiet`, then `capture-pane`.
- A match longer than 4 KiB across turns may be missed, and text that scrolls
  out of the kept 64 KiB in a flood may never be searched.
- The server does not bound how many searches of waits run at once. A
  connection has at most 32 waits, but a search that was running when its
  wait was cancelled finishes beside the searches of the waits that took its
  place, and there is no bound across connections. Searches share tokio's
  blocking pool with pane starts and config loads, so many costly patterns can
  delay those for about a second at a time.
- `until_exit` misses a command shorter than its 100 ms check.
- `until_exit` can end before the last output of the command, if the server had
  not yet read it from the terminal when it found the command gone. A second
  wait from the same cursor reads what has arrived since, but one whose
  `pattern` also matches earlier output, or whose `quiet` is too short, can end
  too early again. When the command's output ends in something distinctive, wait
  for that with `pattern`, without `until_exit`.
- Output is kept only for panes an agent's `send-keys` or `paste-buffer` has
  returned a cursor for: at most the latest 64 KiB, of the pane's current
  program and the last one before it that printed. A wait from an older cursor
  reads with `cut`.
- With `after`, `until_exit` still watches the foreground at the call, so a
  command that finished before the wait is missed: pair it with `pattern` or
  `quiet`. On a pane that is dead by then it ends `exit` at once.
- A wait cannot be started on a dead pane ahead of a `respawn-pane`: it ends
  `exit` at once. Respawn first, then wait; what the new program prints in
  between is read only from a cursor (`after`).
- Under `request = ["pane.read"]`, `send-keys` and `paste-buffer` return no
  cursor (`output_at` is `null`), so a wait there reads from its call and can
  miss a fast command's output: wait first, as before.
- A wait from a cursor strips the kept output as the pane's whole output
  before it would, except where keeping began on the pane: there it starts
  afresh, as a wait without `after` does at its call, so the rest of an
  escape sequence the pane was inside then is read as text. (A respawn starts
  it afresh too, as the new program's screen does.)
- A prompt is asked on one client and is not moved when that client leaves.
- A reload to `request = ["pane.read"]` ends running waits, an agent's own
  panes included.
- A paste that begins while the client has no focus can, once the client
  attaches, be judged by where an earlier paste began. A start bracket split by `escape-time`
  across reads can close a warning's box and leave part of the bracket
  in the pane; a prompt that asks for a key is safe. A host that splits a paste so that `y`
  is a read of its own between an injected end bracket and the next start
  bracket answers the prompt.
- A call whose JSON is over 64 MiB gets only `Invalid request`, or no answer if
  the host writes the request's `id` or `method` after its arguments. The bridge
  goes on.
- The policy is not a sandbox.
- A host that connects only to report its state, with no other connection open
  in the pane, loses the state as it disconnects. Another of its connections
  has to stay open.
- An agent is told `pane-visible` also when it has no way to ask in its pane,
  such as one that runs without a terminal interface: flummux cannot tell.
- A pane counts as visible also when your terminal is smaller than the window
  and shows another part of it, which `window-size` `largest` and `manual`
  allow, or when a box or a tree covers it.
