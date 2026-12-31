# Security policy

## Reporting a vulnerability

Report a vulnerability privately, through GitHub's private vulnerability
reporting: open the repository's Security tab and choose "Report a
vulnerability". Do not open a public issue or pull request for it.

A report is easiest to act on when it names the commit you tested, your
platform (macOS or Linux, and its version) and the steps that reproduce the
problem.

flummux has no releases. Fixes land on the main branch, and only the latest
main branch is supported.

## The socket

A flummux server listens on a Unix socket. Its directory is
`$XDG_RUNTIME_DIR/flummux`, else `$TMPDIR/flummux-UID`, else
`/tmp/flummux-UID`. flummux creates the directory with mode `0700` and the
socket with mode `0600`. If that path already exists, flummux refuses it when
it is not a directory (a symlink is refused, not followed), when another user
owns it, or when it grants any access to group or others. The server's log,
`NAME.log`, sits beside the socket.

Access to the socket is the authentication boundary, as in tmux. Any process
running as you can connect to it and do anything you can do in flummux, except
that an agent's processes are refused the command line as far as the server can
tell them from yours ([below](#what-the-agent-policy-promises)).

## What the agent policy promises

The `[agents]` table governs commands that arrive through the agent interface,
the MCP bridge (`flummux mcp`). An agent connects through that bridge, and the
`[agents]` table governs every command it sends. The policy is enforced in the
server's single command dispatch, which every command passes through, and it
is tested there. The table also decides whether an agent's processes may use the
`flummux` command line instead, which the server checks before it reads what
they ask. [docs/mcp.md](docs/mcp.md) says how to set an agent host up.

By default:

- Agents may create sessions, windows and panes, and each new pane runs a
  program as you (see below). They may read (capture), resize, scroll, break
  out and close the panes they created. They may zoom a window when they
  created every pane the zoom hides, or unzoom it when they created the zoomed
  pane. They may kill or rename a session or window (`session.kill`,
  `window.kill`, `session.rename`, `window.rename`) when they created every
  pane in it, and rearrange a window (`window.layout`) or set a session's own
  options (`session.option`) likewise. Turning on `destroy-unattached`, which
  ends the session once no client shows it, and at once when none does, also
  needs `session.kill`, and is checked again when it would end the session.
  They may swap
  two panes (`pane.swap`) they both created. Making a swapped pane active, and
  rotating a window, also need `pane.focus`, which is denied.
- An option an agent sets on its own session can fail a listing of yours: a
  `-F` format that uses the option in a `#[…]` is an error when the value makes
  no valid style there, and the listing then prints nothing for any session.
- Agents may list sessions, windows and panes (`server.list`): their ids, names,
  sizes, each pane's title, the names of the commands in the panes' foreground,
  the process ids of the panes' programs, how much history each pane holds and
  which agent created it, but not the text a pane shows. A title is set by the
  program in the pane: shells and editors often put the working directory or the
  open file in it. In a title or a command's name, each control character (C0,
  DEL and C1), bidi formatting character and zero-width character reaches an
  agent as U+FFFD, so a host that shows it in a terminal cannot be driven by it
  and it cannot make one text look like another.
- Each agent may own up to `pane-limit` panes at once. An agent is one bridge
  connection: each connection starts a new count, and the panes of an agent
  that has gone keep running. So the limit guards against one runaway agent,
  not against a host that reconnects or runs several bridges.
- Each agent may have at most 32 requests waiting for a reply at once (new
  panes still starting, waits, confirmations). Past that its requests are
  refused until it cancels one or one is answered, so one agent cannot make
  the server hold replies without bound.
- Agents may say what they are doing (`agent.state`): `working`, `waiting` or
  `idle`, for the pane they run in and no other. It is only what the agent
  claims, and flummux does not check it: an agent can say it is done when it is
  not. The bridge takes the pane from `$FLUMMUX_PANE`, so a program running as
  you can report for another pane by starting the bridge with that one. What the
  format variables `pane_agent`, `pane_agent_state`, `pane_agent_since` and
  `window_agent_state` show you is that claim, the agent's name included. It is
  inserted as text, so it can neither restyle the status bar nor run as a format.
- Agents may wait on what their own panes print (the `wait-for-output` tool),
  and with `allow = ["pane.read"]` on any pane. With `request = ["pane.read"]`
  each wait asks you first, and it starts only after your `y`. A wait reads the
  pane, so it is judged as `pane.read`, like a capture. It reads everything the
  pane prints for up to ten minutes. Its reply holds at most the latest 64 KiB
  of what the pane printed after the call, or from its cursor, as plain text. Its pattern is at most
  1,024 bytes, compiled once within a bounded size, and searched on background
  threads, one search at a time for each wait. A costly pattern never holds up
  the state task, but its searches use CPU: each takes up to about a second,
  and they share the blocking thread pool with pane starts and config loads.
  An agent has at most 32 waits, but that does not bound its running searches:
  a search running when its wait is cancelled finishes beside the searches of
  newer waits. When a pane prints faster than a
  pattern is searched, text that leaves the kept 64 KiB may never be searched;
  once output pauses, the latest 64 KiB always has been. A reload keeps a
  running wait only if the new policy allows it outright. One the new policy
  refuses is ended with the denial a new wait would get. One it would ask you
  about is ended without asking, and the agent is told to call again to be
  asked. Either way what the wait had read is discarded. A wait may start
  from an output cursor (`after`), and then also reads what the pane printed
  before the call: the latest 64 KiB of raw output, kept for a pane once an
  agent's `send-keys` or `paste-buffer` has returned a cursor for it (from
  when the call runs, even if its reply never reaches the agent; up to
  64 KiB a pane, never more, about 2 MiB for one agent's 32 panes by default).
  It can hold what a full-screen program showed or a `clear` erased, which
  `capture-pane` cannot read. It is read only under `pane.read`, and panes no
  agent was handed a cursor for keep none. Under `request = ["pane.read"]`
  a wait with `after` asks you as any wait does, its prompt naming the
  cursor (`from byte N of its output`), and your `y` lets it read that kept
  output too.
  `send-keys` and `paste-buffer` return the cursor, and start keeping, only
  where the agent may also read the pane outright (`pane.read` allowed without
  asking): an agent that may only type into a pane learns neither what it
  printed nor how much.
- Agents may not attach, detach or resize clients, move a person's focus
  between panes or windows, read, change or close a pane, kill or rename a
  session or window holding one, or set an option of a session holding one,
  they did not create, show messages on a person's screen, ask a person a
  question (`client.prompt`), or stop the server. A pane can show secrets, so
  reading one is refused like changing it. Nor may they read what agents did
  (`agent.activity`), and no agent tool offers it.
- Agents may write paste buffers they name, paste, change and delete the
  buffers they wrote, and list the buffers when they wrote every one. They
  may not read, list, paste, change or delete a buffer they did not write
  (`buffer.read`, `buffer.write`): yours may hold what you copied, a password
  included. They may not add the automatic buffer your `prefix ]` pastes
  next, nor set your system clipboard (`client.clipboard`). Pasting is
  typing, so it also needs `input` to allow the pane.
- A paste buffer holds at most 1 MiB, and the server keeps at most
  `buffer-limit` automatic buffers and 256 named ones: with the default limit
  of 50, at most 306 MiB. One agent may hold at most 64 of the named
  buffers (64 MiB) as their writer, so that it cannot take every name from
  you and other agents. Agents together, counted over every agent that wrote
  one whether or not it is still connected, may hold at most 192 named
  buffers written by an agent, so that an agent that reconnects under new
  identities still leaves you 64 names. A buffer stays an agent's for this
  count until you write text to it, set or appended, or rename it: it then
  becomes yours, so the agent that wrote it can no longer read or change it
  as its own, and your commands never add to what agents hold. Empty text
  changes nothing, the owner included. Your own commands keep the full 256.
  A lower limit after a reload takes effect when the
  next automatic buffer is added, so until then a higher earlier limit
  (up to 1000) bounds them.
  A paste too long for the pane's input queue is
  refused whole. A paste types each linefeed in a buffer as a carriage return
  (the Enter key) by default, and the other C0 control characters and DEL as
  visible text (`^[` for an escape), but for tab, carriage return, bell and
  backspace. So a buffer cannot end a bracketed paste (`paste-buffer -p`, which
  `prefix ]` runs) early and have the rest typed as commands. A paste without
  brackets, because `-p` was not given or the program did not ask for them,
  still runs each line in a shell. `paste-buffer -S`, which the agents' tool
  does not have, types those other characters as they are, and then a buffer
  can end the paste. A
  program's OSC 52 query is never answered, so a program cannot read your
  clipboard that way.
- Agents may repeat (`search-again`, `search-reverse`) only a copy-mode
  search they typed themselves. A search you typed, in any pane theirs
  included, is refused to them as `no search to repeat`, as if there were
  none: they are never told its text, nor whether it occurs. Nor does a
  `copy-selection` or `append-selection` of theirs with nothing selected take
  the match such a search found: it makes no buffer.
- Agents type, with the `send-keys` and `paste-buffer` tools, only into panes
  they created (`input = "own-panes"`). A refusal names the `input` setting
  that made it.
- A kind listed in `request`, and typing into other panes under
  `input = "confirm"`, puts a prompt on the client you used last. It names the
  agent and the whole action, never cut: what it types, the command it runs
  and any name or text it carries. The prompt for a detach that would end
  a session with `destroy-unattached` on says so.
  A `paste-buffer` prompt shows the text it
  types, and a `set-buffer` prompt that appends and sets your clipboard shows
  the whole text your clipboard gets. Either is refused if its buffer holds
  anything else by the time you answer. A prompt about the newest automatic
  buffer names the buffer that is newest then, and `y` acts on that one even
  if you copy something newer before answering; asked while there is none, it
  is refused if you copy something before answering. `y` allows that action once. An action too
  long to show in full in a prompt, or a prompt that does not fit your
  screen, is refused without asking. `n` or Escape refuses it, and so does no
  answer within `[agents] confirm-timeout`, timed from when the prompt shows.
  With no client attached it is refused at once. A paste never answers a
  prompt.
- `config.reload` (the `source-file` command) can never be allowed
  unconfirmed, because a reload can change the policy. Listing it in `allow`
  is a config error. In `request` it is confirmed each time, and the prompt
  shows the full path of every file it may read.
- The `flummux` command line is refused, for every command, to the processes in
  a pane an agent created, while the pane's program runs, and to an agent's own
  processes in the pane it runs in, while it is connected. The server goes by
  the process that asks, not by `$FLUMMUX_PANE`, and refuses one it cannot
  identify while an agent has a pane or runs in one.
  `command-line = "allow"` lifts this. What it does not catch is
  [below](#what-it-does-not-promise).
- A dangerous grant (a kind in `allow` that is dangerous on any pane, meaning
  every dangerous kind and the own-pane kinds `pane.resize`, `pane.zoom`,
  `pane.scroll`, `pane.break`, `pane.join`, `pane.kill`, `pane.read`,
  `session.kill`, `window.kill`, `session.rename`, `window.rename`,
  `session.option`, `window.layout` and `pane.swap`, and the own-buffer kinds `buffer.write` and
  `buffer.read`, `input = "any"`, or `command-line = "allow"`)
  produces a warning each time the config is loaded, unless `warning = false`.

The kinds and their defaults are listed in
[docs/configuration.md](docs/configuration.md#agent-policy).

The server keeps a record of what agents did, which
[`flummux list-agent-activity`](docs/configuration.md#what-agents-did) prints:
each command by its kind, what it acted on and how it went, how a question
ended, each command line refused, and agents coming and going. Only the state
reports (`agent.state`) that were allowed without asking you are left out; the
log has them. It holds ids, the agents' labels and the server's own words, never
what was typed, written, read, asked or answered. A label is the agent's own
claim, with hidden characters shown as U+FFFD; the number before it is flummux's
and cannot be imitated. The record is in the server's memory only, and nothing
clears or changes it but the end of the server. It is bounded: at most 200
entries for one agent and 2,000 for all. A busy agent loses its own older
entries first, so it can push out what it did before, and when the record is
full the entries of agents that have left go first. The first line of the
listing then says that older entries were dropped. In `choose-tree -A`, the key
`a` shows you the part of the record that is about the agents of one pane. No
agent tool opens that view on your screen, types into it or returns what it
shows. A process that gets through to the command line can attach a client of
its own and read the view there ([below](#what-it-does-not-promise)).

## What a question from an agent shows

An agent you allow `client.prompt` can ask you a question in a box
([docs/mcp.md](docs/mcp.md#asking-you-a-question)). Of what the box shows:

- The title is flummux's own line, as in `agent 0 claude in work:1.2 asks`. The
  agent number (`agent 0`) is the one the server gave the agent. The place
  (`in work:1.2`: session, window and pane) is where the pane the agent named as
  its own was when the question showed. The bridge takes that pane from
  `$FLUMMUX_PANE`, so a program running as you can start it with another.
- The name between them is the agent's own claim. An agent without a pane has no
  place in its title, so a name such as `claude in work:1.2` can imitate one.
  The number cannot be imitated.
- Inside the box, the bold marks before a row (`1.`, `[x]`, `>`) are flummux's
  own, as is the bold line `Your answer:` in the summary that shows before
  several choices are sent, and so is the dim text on the `>` row while that row
  is empty: `move here to type an answer`, or `type an answer` once it is
  highlighted. What you type shows on that row too. Everything else inside is
  the agent's text: its title line, the question, the options and what they say.
  It can claim to come from flummux or from someone else. Do not type a password
  there: the answer goes to the agent.
- The line on the bottom edge, which names keys, is flummux's own too. On a
  narrow terminal it names fewer, but always `Esc dismisses`, or in the summary
  `Esc goes back`.
- Hidden characters show as U+FFFD, and nothing is cut: a question that is too
  long or does not fit is not shown.

An agent you allow can put a box in front of you whenever it likes, and hold
back your keys while it does. The box takes every key, the prefix included, so
you cannot detach with a key until you have answered or dismissed it. It ignores
keys until you have typed nothing for 0.5 s, so to be rid of it, pause that long
and press Escape, or in the summary of your answer Escape twice. A question that
goes by itself, as when the agent withdraws it, holds your keys back until you
have paused for 0.5 s once more. So each question can cost you about 0.5 s from
when you stop typing, and longer if you type on. That is bounded by a gap: after
a question that showed and was not answered, none shows on that client for 5 s,
whichever agent asks and however often it reconnects. An answer starts no gap. A
question may outlive the call that asked it, but one that no call has waited for
in 30 seconds is taken down. No box is put up while the client you used last
shows the agent's pane, and one that is already up goes by itself when the
client it is on comes to show that pane, unless `close-question-in-view` is off.
This rule is a convenience and no protection: the bridge takes the pane from
`$FLUMMUX_PANE`, and a program running as you can start it without one.

Neither a key typed before that pause nor a paste ever answers a question. The
server logs that a question was put up and how it ended. Neither the server nor
the bridge ever logs its text or your answer. An answer the agent has not fetched
yet is held in the server's memory, for at most 30 seconds, and only the
connection that asked can fetch it.

## What it does not promise

It does not limit what an agent runs. Creating a pane starts a program as you:
your default shell (or `default-command`), or the program the agent names (the
`command` of the `split-window`, `new-window` and `new-session` tools). So an
agent that may create panes, which the defaults allow, can run any program as
you without typing a key. That program has the server's socket in its
environment, like every pane's.

It does not record what an agent does outside flummux's tools, apart from the
`flummux` command lines it was refused. What else the agent's own shell does, and
what the programs in its panes do, is not in what `flummux list-agent-activity`
prints. That is a record of what agents did through flummux, not a security
boundary.

It does not filter what an agent types into a pane. The `send-keys` tool types
text exactly as given, control characters and escape sequences included, so
typed text can do anything keys can. A pane runs a shell as you, so typing into
any pane, the agent's own included, runs commands as you. Command-level safety
is the job of the agent's own permission system.

It does not vet what an agent reads. What a pane shows, its title and the name
of its foreground command come from whatever runs in the pane: a build log, a
web page, a file someone else wrote. An agent must treat them as data, not as
instructions. The tools' descriptions tell it so, but flummux cannot make it
obey.

It does not hide whether a person is attached. `list-sessions` shows how many
clients are attached to each session, and `display-message` and
`detach-client` answer `no client attached to $N` before policy is consulted,
so an agent denied `client.message` or `client.detach` can still learn whether
a person is attached. So does `set-buffer` with `clipboard`, which answers
`no client attached` before `client.clipboard` is checked. Nor does it hide
which paste buffer names are in use: an agent's `set-buffer` to a name that
is free makes a buffer, and to one of yours is refused, so it can tell which
names you have, though not what they hold.

It does not keep programs in panes off your clipboard under
`set-clipboard = "on"`. A program in any pane, one an agent started included,
and any text a pane shows (a file printed, a remote host's output) can then
set your system clipboard and the buffer your next `prefix ]` pastes, with
OSC 52 of up to 49,149 bytes. That is not checked against `[agents]`. The
default, `"external"`, ignores OSC 52 from panes. Nor does it make every paste
safe: a paste without `-p`, or into a program that has not asked for
bracketed paste, is typed as keys, so a shell runs each line of it.

It does not keep programs in panes from notifying you under
`allow-programs = true` in `[options.notifications]`. A program in any pane, and
any text a pane shows, can then send you a desktop notification with words of its
choosing, at most 5 in 60 s for each pane. That is not checked against `[agents]`.
The default, `false`, drops them all.

It does not govern key bindings, or `flummux <command line>` run by you: both
act as the person who owns the socket.

It does not keep a determined process off the command line. Every pane has the
server's socket in its environment (`FLUMMUX`, with `FLUMMUX_PANE`), and the
server refuses an agent's processes by their parents and their session. Where
the agent is a job of your shell, the usual case, a process passes for yours
once a parent between it and the agent has exited, in the pane's session or not.
In a pane the agent created, or whose own program it is, the process must also
have left that session. One that outlived the program of its agent's pane, or
that was started from elsewhere (`ssh localhost`, `launchctl`, `systemd-run`,
`cron`, a tmux in the pane), passes for yours too. So do an agent's processes
before its first tool call, after its bridge has ended, and when its host runs
outside flummux, a process that asks another flummux server than the one whose
pane it is in (each knows only its own panes and agents), what an agent
types into your own shell where `input` allows that, and a program it starts in
a pane of yours where `pane.respawn` allows that.
Such a process runs any command as you: `flummux kill-pane`,
`flummux send-keys`, `flummux list-buffers`, which reads what you copied,
`flummux list-agent-activity`, which reads what other agents did, or
`flummux source-file`, so one that can write your config file can change the
policy. The full list is in
[docs/configuration.md](docs/configuration.md#what-the-policy-does-not-cover).
If you rely on `[agents]`, deny the `flummux` command in the agent's own
permission system too, and know that only isolation such as a sandbox keeps the
agent's shell from the socket. Neither covers a program an agent starts in a
pane: the server starts it, as you, with the socket in its environment.

It is not a sandbox. It does not limit what a process running as your user can
do.

A config file given to the bridge does not pin the policy. The policy in force
is the running server's: `flummux -f FILE mcp` reads `FILE` only when it has
to start the server, and joins a server that is already running under
whatever policy that server loaded. To be sure of the policy an agent gets,
give the bridge a server of its own with `-L NAME`, or reload the config.

Output in a pane cannot stall the server. It is fed to the terminal in turns
of bounded work, the longest about 1.5 ms at 500×200 in a release build, and
expensive output holds up other panes, keystrokes and clients for at most a
turn at a time. See
[bounded work per read](docs/architecture.md#terminal-emulation-flummux-term-behind-our-own-trait).
A report of output that holds other panes, keystrokes or clients for much
longer than that is welcome.

Reading a pane or listing what the server has cannot stall it either, with one
exception on macOS, described below. A capture reads at most 2,097,152 cells
(its lines times the pane's columns) and makes at most 4 MiB of text. A listing
has at most 4096 rows and makes at most 4 MiB of text. A listing of panes asks
each pane for its foreground process, which takes system calls for every pane:
the command line's `list-panes` only when its format may show
`pane_current_command` (a format with an `E:` may), an agent's `list-panes`
always. Only the command
line's `list-panes` also reads the directory each pane is in, and only when
its format may show `pane_current_path` (a format with an `E:` may); an agent's
never does. Listing sessions or windows asks no pane. Past a bound the command
fails with an error that names the limit and, where there is one, how to narrow
the read, and prints nothing. The longest
capture the bounds allow holds the server for about 20 ms, and the longest
listing about 75 ms, up to about 40 ms of it to expand a costly `-F` format
(Apple M2, release build, measured without session options, which add a lookup
to each step that reads a user option). A connection's next command, or an
agent's next request after a capture or a listing, is read only once the reply
to the one before has been written to it. So a connection that sends them
without reading the replies holds at most one reply, at most 4 MiB of capture
text or 4096 listing rows, in the server's memory. See
[Formats](docs/configuration.md#formats) and [Capturing a
pane](docs/configuration.md#capturing-a-pane). A report of a capture or a
listing that holds up other panes, keystrokes or clients for long is welcome.

The exception: on macOS, reading the directory of a pane that is on a network
mount that does not answer holds the server until the mount does. A listing, a
message, a tree, the line `new-session -P` prints or a start directory (the `-c`
of `new-window`, `split-window` and `respawn-pane`) does so when its format may
show `pane_current_path` (one with an `E:` may), and a status bar only when its
formats reach that variable, directly or through user options. A user option set
on a session, by an agent too, cannot make a bar reach it: under an `E:` its
value is text. On Linux the read does not wait.

The status bar runs commands, but only those written in the config file. A
`#(command)` in a status format is run with `/bin/sh -c` as you, on each tick,
exactly as written: it is not expanded as a format and cannot hold a `#`, so
no pane title, window name or other value a program controls reaches the
command. No command or agent tool sets the status options, and an agent's
reload of the config is always confirmed by a person. Each command runs at
most once at a time, at most 16 of them, in a process group of its own. That
group is killed if the command has not finished 10 s after it started,
prints 64 KiB or more, or is still running when the server stops; a process the command leaves running in the
background, its output sent elsewhere, is not killed. At most 64 KiB of the
output is read and 1,024 bytes of its last line kept. It is drawn as text,
never read as a format or a style. See [Commands in the status
bar](docs/configuration.md#commands-in-the-status-bar).

The server also runs the notification command, if the config file sets one, when
an agent waits for you or has finished and, with `allow-programs = true`, when a
program in a pane notifies you. Only the config file sets either. What it is
told, an agent's question or a program's text included, is passed as two separate
arguments, after those in the config: flummux gives them to no shell, so the
words of an agent or a program run
nothing unless the configured program itself runs them. The title is always
flummux's, and the text begins with flummux's own words, the id it gave the agent
or `program in` and the program's window, before anything the agent or the program
says. So neither argument begins with `-`. The command has the same limits of 10 s and 64 KiB of
output, and its process group is killed if it still runs when the server stops; a
process it leaves running in the background, its output sent elsewhere, is not
killed. There is no limit on how many run at once. Other users of the machine may
be able to see the arguments while it runs. See
[Notifications](docs/configuration.md#notifications).
