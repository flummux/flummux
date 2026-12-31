# Configuring flummux

This guide shows how to configure flummux by task. Every example is a complete
file you can save and use. The full list of options, keys and defaults is in
the [reference](configuration.md). If you want an AI agent to edit your config,
point it at [config-for-agents.md](config-for-agents.md).

## The basics

flummux reads one TOML file. Anything you set overrides its default, and
anything you leave out keeps its default. You only write what you want to
change.

**Where the file lives.** flummux looks in these places, in order:

1. The file named by `-f`: `flummux -f ~/work/flummux.toml`. It must exist.
2. `~/.config/flummux/config.toml`, on macOS too.
3. `~/.config/flummux/flummux.toml`.
4. `~/.flummux.toml`.

It reads the first one that exists and no other. If `$XDG_CONFIG_HOME` is an
absolute path, it takes the place of `~/.config`.

If no default file exists, flummux uses the defaults. That is not an
error. A missing `-f` file is.

**When it is read.** The server reads the file when it starts. `-f` only
matters for the command that starts the server. If a server is already
running, `-f` is ignored, as in tmux. To try another file, start a second
server with `-L name`, which has its own socket. To stop a server, run `flummux
kill-server` (with `-L name` for a named one). It also exits by itself when its
last session has ended and no client is attached.

**Upgrading.** A running server keeps the version of flummux it was started
with. When a new version changes the protocol, the new `flummux` cannot talk
to the old server, `kill-server` included: every command fails with a message
such as `flummux: protocol version mismatch: ours 7, theirs 6`. So end the
server's sessions before you replace the binary, or stop the old server with a
SIGTERM, which closes its sessions and hangs up the programs in them. From one
of its panes, run `kill -TERM "${FLUMMUX##*,}"`: `$FLUMMUX` ends with the
server's process id. From elsewhere, `lsof -t -- DIR/NAME.lock` prints the
process id of the server, which holds that file open for its whole life.
`NAME` is `default` unless you gave `-L`, and `DIR` is the socket directory:
`$XDG_RUNTIME_DIR/flummux`, else `$TMPDIR/flummux-UID`, else
`/tmp/flummux-UID` (see [SECURITY.md](../SECURITY.md#the-socket)).

**A server that does not answer.** If a server hangs or is suspended, every
command, `kill-server` included, gives up after 5 seconds with `flummux: the
server on PATH did not answer within 5 seconds`. The command was not run. (tmux
waits until you interrupt it.) A server that was only suspended goes on after
`kill -CONT PID`. To end one that hangs, find its process id with `lsof` as
above and run `kill PID`, then `kill -KILL PID` if it is still there. Either way
its sessions are lost, and the next `flummux` starts a new server.

**Bad files are refused.** Before starting a server, `flummux` checks the file
and prints the problem. It does not start a server with a bad config. See
[Reading a config error](#reading-a-config-error).

**Reloading.** Bind `source-file` to a key (see
[A reload key](#a-reload-key)) and press it to re-read the file. A reload
replaces the whole configuration: afterwards the config is your file over the
defaults, not the old config plus your file. If the new file is bad, nothing
changes, and the error is shown to whoever asked for the reload and goes to
the server's log file. If your default file is gone, every setting goes back to
its default and flummux says `PATH not found: using the defaults`. New options
apply to windows and panes you create afterwards.

## Two ways to bind keys

All bindings fire after the prefix key (`C-b` by default). There are two
layers, and both end up as a key bound to a command line. Keys can also live in
a third place, a key table you declare yourself that a key switches to: see
[A mode for resizing panes](#a-mode-for-resizing-panes) and
[Key tables](configuration.md#key-tables) in the reference.

**`[actions]`: an action to keys.** Use this for the normal case. The action
is named, and you say which keys run it:

```toml
[actions.split-window]
horizontal = "|"
```

A value is one key or a list of keys. `[]` removes every key from the action.

**`[bindings]`: a key to a command line.** Use this when no action fits, or
when you want a command with an argument, or a repeatable key:

```toml
[bindings]
"|" = "split-window -h"
"C-Up" = { command = "resize-pane -U 5", repeat = true }
"z" = "none"
```

`"none"` unbinds the key. `repeat = true` lets you press further keys without
the prefix for `repeat-time` milliseconds.

### How the two layers combine

Start from the defaults. For each action variant you set, your keys replace
that variant's default keys. Variants you do not mention keep theirs. Then each
`[bindings]` entry is applied over the result, key by key.

A worked case. The defaults split with `%` (side by side) and `"` (stacked).
You write:

```toml
[actions.split-window]
horizontal = "|"

[bindings]
"-" = "split-window -v"
```

- `horizontal = "|"` replaces `%`. `%` no longer splits. To keep both, write
  `["%", "|"]`.
- `vertical` is not mentioned, so `"` still stacks panes.
- `"-"` is added by `[bindings]`. It is a second key for the same command as
  `vertical`, which is allowed.

A key you bind twice is an error. That includes two spellings of one key, such
as `"C-i"` and `"Tab"`. The error names both places.

## Examples

### Make it feel like my tmux

A `C-a` prefix, windows from 1, windows renumbered when one closes, and the
usual split keys. The prefix is a one-byte key, so `C-a` is fine and `C-Up` is
not.

```toml
[options]
prefix = "C-a"
base-index = 1
renumber-windows = true

[actions.split-window]
horizontal = "|"
vertical = "-"
```

`send-prefix` follows `prefix`, so pressing `C-a` twice sends `C-a` to the
program in the pane, as tmux does.

### A `C-a` prefix with `|` and `-` splits

The smallest version of the above, for people who only want the prefix and the
split keys:

```toml
[options]
prefix = "C-a"

[actions.split-window]
horizontal = ["|", "%"]
vertical = ["-", '"']
```

Each list keeps the old key too, so muscle memory still works. Single quotes
around `'"'` keep the double quote from ending the string.

### Vim-style pane movement and resizing

`h j k l` move between panes, and `H J K L` resize them. The resize keys repeat,
so you press the prefix once and then `H H H`.

```toml
[actions.select-pane]
left = "h"
down = "j"
up = "k"
right = "l"

[actions.select-window]
last = "C-l"

[actions.resize-pane]
left = "H"
down = "J"
up = "K"
right = "L"
```

`l` was bound to `last-window` by default, so the example moves that action to
`C-l`. The arrow keys no longer move panes. To keep them, write
`left = ["h", "Left"]`, and so on.

### A mode for resizing panes

`C-b r` enters a resize mode, and then `h j k l` resize the pane, as many times
as you like, with no prefix. Any other key leaves it.

```toml
[bindings]
r = "switch-client -T resize"

[key-tables.resize]
h = { command = "resize-pane -L 5", repeat = true }
j = { command = "resize-pane -D 5", repeat = true }
k = { command = "resize-pane -U 5", repeat = true }
l = { command = "resize-pane -R 5", repeat = true }
Escape = { command = "switch-client -T root", repeat = true }
```

`switch-client -T resize` makes the next key be looked up in the `resize` table,
and `repeat = true` keeps it there for `repeat-time` after each resize. A key
that is not bound there leaves the mode: it is swallowed if you have not
resized yet, and if you have, it goes on as if typed without the prefix (a
`[root-bindings]` binding of it runs, else the pane gets it), as after any
repeating binding. `Escape` leaves at once, and is bound with
`repeat = true` so that it works between resizes too. The prefix still works inside the mode: `C-b` starts
the prefix table instead.

### Arranging panes

The keys are tmux's: `Space` steps through the layouts, `M-1` to `M-7` pick
one, `{` and `}` swap the active pane with the one before or after it, and
`C-o` rotates the panes. The first pane is the main pane of the main layouts,
so swapping and rotating is how you choose it. Each window remembers its last
layout, so `Space` carries on from there.

```toml
[options]
main-pane-width = 100                # columns of main-vertical's main pane

[actions.select-layout]
tiled = "T"                          # instead of M-5
previous = "P"                       # previous-layout has no key by default
```

See [Layouts](configuration.md#layouts) for how the cells are shared.

### Moving between Vim splits and panes

With the Neovim plugin
[flummux-navigator](https://github.com/Oli-Ar/flummux-navigator), `C-w h/j/k/l`
and `C-\` move through
Neovim splits and flummux panes as one grid. If the pane's foreground process is
Neovim or fzf, flummux sends the key to it. Otherwise it moves the pane itself.
At the edge of Neovim the plugin calls `flummux select-pane` to cross into the
next pane.

```toml
[options]
prefix2 = "C-w"

[bindings]
"C-w" = "send-prefix -2"
h = "if-pane-command '^(nvim|fzf)$' 'send-keys C-h' 'select-pane -L'"
j = "if-pane-command '^(nvim|fzf)$' 'send-keys C-j' 'select-pane -D'"
k = "if-pane-command '^(nvim|fzf)$' 'send-keys C-k' 'select-pane -U'"
l = "if-pane-command '^(nvim|fzf)$' 'send-keys C-l' 'select-pane -R'"
s = "send-keys C-w s"
v = "send-keys C-w v"

[root-bindings]
"C-\\" = "if-pane-command '^(nvim|fzf)$' 'send-keys C-\\' 'select-pane -l'"
```

List only programs that handle these keys themselves: Neovim with this plugin,
and fzf. Plain Vim is left out because it has no flummux plugin, so navigation
would stop at it.

`C-w` is a second prefix, so `C-w h` runs the `h` binding. `C-w C-w` reaches Vim
through `send-prefix -2`. `s` and `v` pass `C-w s` and `C-w v` on to Vim for its
own splits. `[root-bindings]` makes `C-\` work without a prefix, and turns on
key decoding for as long as it has an entry.

### A calmer look

Grey borders, double lines and a steady highlight instead of a pulse:

```toml
[options]
pane-border-style = "fg=colour240"
pane-active-border-style = "fg=colour250"
pane-border-lines = "double"
pane-highlight-pulse = []
```

`pane-highlight-pulse` lists the effects of the pulse that marks a pane an
agent created or is typing into. An empty list keeps the border steady instead
of pulsing. The values are `"colour"`, `"brightness"` and `"ripple"`, all
three by default. `"ripple"` sends a wave in from the edge of a pane
`highlight-pane` pulses, across its cells by default; `highlight-ripple-depth` and
`highlight-ripple-width` set how far it goes and how wide it is.
`highlight-ripple-direction = "out"` sends the wave out across the panes
around it instead, and `"both"` sends one each way; the default is `"in"`.
`pane-highlight-pulse = []` also keeps `highlight-pane` steady.
`pane-border-lines` can also be `single`, `heavy` or `simple` (plain ASCII, for
terminals without line-drawing characters).

### Number windows from 1 and renumber on close

```toml
[options]
base-index = 1
renumber-windows = true
```

New windows count from 1, so the `1` key selects the first window. When a
window closes, the rest are renumbered in order from `base-index`, so there are
no gaps.

### Keep a pane after its program exits

```toml
[options]
remain-on-exit = "failed"

[bindings]
R = "respawn-pane -k"
```

A pane whose program fails stays, dead, with `Pane is dead (status N)` on its
last row, so you can read what it printed; one that exits with status 0
closes as before. `C-b R` starts the pane's program again in the same place,
hanging up whatever still runs there first.

### Open windows and splits where you are

```toml
[bindings]
"c" = 'new-window -c "#{pane_current_path}"'
"%" = 'split-window -h -c "#{pane_current_path}"'
'"' = 'split-window -c "#{pane_current_path}"'
```

A new window or split starts in the directory the active pane is in now.
Without `-c` they start in the directory the session was created in.

### Unbind a key

To take a key away from an action, set the action to `[]`:

```toml
[actions]
detach-client = []
```

To free one key without removing the action's other keys, unbind the key in
the raw layer:

```toml
[bindings]
"d" = "none"
"z" = "none"
```

### A reload key

`source-file` is unbound by default. Bind it to re-read your config without
restarting:

```toml
[actions]
source-file = "r"
```

The same thing in the raw layer is `"r" = "source-file"`. With a path,
`source-file ~/other.toml` reads that file instead (the path must be absolute
after `~/` is expanded). A reload resets every client's input, so a half-typed
prefix is dropped.

### Show where you are

A key that shows the session, window and pane you are in, the session in
bold, and `(zoomed)` when a pane is zoomed:

```toml
[bindings]
"m" = "display-message '#[bold]#S#[default]:#I.#P #{?window_zoomed_flag,(zoomed),}'"
```

The message is a [format](configuration.md#formats): `#S`, `#I` and `#P` are
the session's name, the window's index and the pane's index, `#{?C,A,B}` picks
`A` when `C` is true, and `#[bold]` styles the text after it until
`#[default]` returns to the message's own style. A `#` of your own is
written `##`: `display-message 'PR ##29'`. `display-message -t %3 '#T'` shows
another pane's title.

`$NAME` and `${NAME}` in a format of the config are the value of an environment
variable, so your home directory needs no spelling out. Write `$$` for a `$`
(see [Environment variables](configuration.md#environment-variables)):

```toml
[bindings]
"m" = "display-message '#{?#{==:#{pane_current_path},$HOME},at home,#{pane_current_path}}'"
```

### A theme in one place

`[user-options]` holds named strings that formats read as `#{@name}`, and
expand as formats with `#{E:@name}`, so a colour or a piece of a message is
written once:

```toml
[user-options]
accent = "#89b4fa"
where = "#[fg=#{@accent},bold]#S#[default] #I.#P"

[bindings]
"m" = "display-message '#{E:@where}'"
"M" = "display-message '#{E:@where} #{pane_current_command}'"
```

`#{@accent}` is the text `#89b4fa`; `#{E:@where}` expands `where` as a format
for the pane the message is about. A user option that is not a valid format
(such as `accent` alone) is fine until an `E:` uses it. A reload replaces the
table whole. A colour written straight into a format doubles its `#`, as in
`#[fg=##89b4fa]`, since a `#` there starts a sequence. The styles of
`[options]`, such as `pane-active-border-style`, are not formats and do not
read user options, so they name their colours themselves.

One session can have a value of its own. With a `status-left` that takes its
colour from the option:

```toml
[options]
status-left = "#[fg=#{@accent}][#S] "

[user-options]
accent = "#89b4fa"
```

`flummux set-option -t work @accent red` turns the session `work` red and
leaves the others blue, and `flummux set-option -u -t work @accent` undoes it.
A reload keeps the session's value. See
[A session's own options](configuration.md#a-sessions-own-options).

### Copying and pasting

flummux keeps paste buffers, as tmux does. `prefix ]` pastes the newest one
into the active pane, as a bracketed paste when the program there asked for
one, and `prefix -` deletes it.

Copy mode fills them from what a pane shows and has shown:

1. `prefix [` puts the active pane in copy mode. It stops showing new output
   and shows a frozen copy of its history and screen instead, with
   `[offset/total]` in its top-right corner. `prefix PageUp` does the same
   and moves a page up.
2. Move with the arrow keys, `PageUp` and `PageDown`, or the emacs keys
   (`C-f`, `C-n`, `C-p`, `M-f`, `M-v`, `M-<`, …). `C-b` is the prefix, so
   it moves left only once the prefix is another key.
3. `C-Space` starts a selection, and moving the cursor grows it. `R` makes
   it a rectangle.
   `C-s` and `C-r` ask for text to search down or up for; `n` goes to the
   next match and `N` back the other way.
4. `M-w` copies the selection into a new paste buffer and onto your
   terminal's clipboard, and leaves copy mode. With nothing selected it
   copies the search match at the cursor, so `C-s`, a word, `Enter` and `M-w`
   copy that word. `q` or `Escape` leaves
   without copying.
5. `prefix ]` pastes it.

With `mouse = true`, drag over text to select it; releasing copies it and
leaves copy mode. Double-click selects a word, triple-click a line. In copy
mode, a drag that begins on a selection moves its nearer end.

For vi keys, set `mode-keys`. Then `Space` starts a selection, `v` makes it a
rectangle, `V` selects whole lines, `Enter` copies, and `/`, `?`, `n` and `N`
search. Copy mode's keys live
in the `copy-mode` and `copy-mode-vi` tables, which you add to and change like
any key table. This makes `y` copy, as in Vim:

```toml
[options]
mode-keys = "vi"

[key-tables.copy-mode-vi]
y = "send-keys -X copy-selection-and-cancel"
```

Output that arrives while a pane is in copy mode appears when copy mode ends,
and the selection stays on its text whatever the pane prints meanwhile. A
buffer also comes from `flummux set-buffer` (`-w` also puts the text on your
terminal's clipboard) or, with this setting, from a program that copies with
OSC 52:

```toml
[options]
set-clipboard = "on"
```

Now when Neovim yanks to its `+` register with its OSC 52 clipboard, the text
lands on your terminal's clipboard and in a new buffer, so `prefix ]` pastes
it into another pane. Neovim may not detect OSC 52 through a multiplexer:
`vim.g.clipboard = 'osc52'` in its config makes it use it. Neovim reads the
clipboard back with an OSC 52 query, which flummux never answers, so paste
into Neovim with `prefix ]` or your terminal's paste instead. The default,
`"external"`, ignores OSC 52 from panes, and `"off"` never sets your
terminal's clipboard.

`"on"` has a cost: anything a pane shows can set your clipboard and what
`prefix ]` pastes next, including a file you print and a remote host's output.
After showing text you do not trust, check before you paste into a shell. See
[Paste buffers and the clipboard](configuration.md#paste-buffers-and-the-clipboard).

### Window names and the terminal title

`prefix ,` renames the window and `prefix $` the session. Each opens a small
box with the current name: type the new one, then Enter to rename or Escape to
cancel. A window you rename stays named; until then it follows the command
running in its active pane, so it reads `vim` while you edit and `zsh` after.
Turn that off for every window with `automatic-rename = false`. A program can
name its window itself with `ESC k name ESC \` once you set
`allow-rename = true`, even one you renamed, and an empty name sets the window
following its command again.

To have the terminal's own title follow where you are, as tmux's
`set-titles` does:

```toml
[options]
set-titles = true
set-titles-string = "#{session_name}: #{window_name}"
```

The terminal's own title comes back when you detach, on terminals that keep a
title stack, as xterm-like terminals do. The full rules are in
[configuration.md](configuration.md#window-names-and-titles).

### A status bar of your own

The status bar is on by default, at the bottom, in tmux's green. A darker one
at the top, with the current window in bold and the load average on the
right:

```toml
[options]
status-position = "top"
status-style = "bg=colour235,fg=colour250"
status-left = "#[fg=colour235,bg=colour110,bold] #S #[default] "
status-left-length = 20
window-status-current-format = "#[bold,fg=colour110]#I:#W#{?window_zoomed_flag,+,}"
window-status-format = "#I:#{=12:window_name}"
status-right = "#(uptime | sed 's/.*: //') "
status-interval = 5
```

The five format options are [status
formats](configuration.md#status-formats): formats in which `%H:%M` and the
other strftime conversions are the time of the bar's latest tick, and
`#(command)` is the last line of a command run every `status-interval`
seconds. `#{=12:window_name}` cuts a long name to 12 cells. `status = "off"`
gives the bar's row back to the panes.

To show the directory of the active pane instead, with `~` for your home
directory and at most its last 40 cells, [replace](configuration.md#formats) the
start of the path:

```toml
[options]
status-right = '#{=-40;s!^$HOME(/|$)!~\1!:pane_current_path} '
```

To mark each window in which an agent waits for you:

```toml
[options]
window-status-format = "#{?#{==:#{window_agent_state},waiting},#[bg=yellow],}#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }"
```

This is the default with the first condition added. Give
`window-status-current-format` the same text to mark the current window too. An
agent waits while a question or a confirmation of its is open, or once it has
[said that it does](mcp.md#what-an-agent-is-doing). For a script, this lists
every pane with the state and the name of the agent in it, both empty for a pane
without one:

```sh
flummux list-panes -a -F '#{pane_agent_state} #{pane_id} #{pane_agent}'
```

To go to the agents that wait for you with a key, the one that has waited
longest first:

```toml
[bindings]
a = "next-agent"
```

Press it again for the next one. It has no default key.

To see all of them at once, with how long each has been in its state, and go to
one:

```toml
[bindings]
A = "choose-tree -A"
```

Agents that wait for you come first, then those that have finished. `-F` changes
the text of a line: see [Formats](configuration.md#formats). Press `a` on a line
to read what the agents of that pane did, newest first. There, `d` shows only
what was denied or refused, and `q` goes back to the list.

## Coming from tmux.conf

flummux does not read `.tmux.conf`; this is a line-by-line translation of a
real one. Here is the result, then what each tmux line became.

```toml
[options]
prefix = "C-a"
prefix2 = "C-w"
escape-time = 0
history-limit = 50000
focus-events = true
mouse = true

[options.message]
type = "line"
display-time = 2000

[bindings]
"C-w" = "send-prefix -2"
h = "if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-h' 'select-pane -L'"
j = "if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-j' 'select-pane -D'"
k = "if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-k' 'select-pane -U'"
l = "if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-l' 'select-pane -R'"
s = "send-keys C-w s"
v = "send-keys C-w v"
B = "break-pane -d"
q = "killp"
"+" = { command = "resize-pane -R 5", repeat = true }
"?" = { command = "resize-pane -D 5", repeat = true }
"-" = { command = "resize-pane -L 5", repeat = true }
"_" = { command = "resize-pane -U 5", repeat = true }
r = "source-file"

[root-bindings]
"C-\\" = "if-pane-command '^g?(view|l?n?vim?x?|fzf)(diff)?$' 'send-keys C-\\' 'select-pane -l'"
```

| tmux.conf | flummux |
|---|---|
| `unbind C-a`, `unbind C-w` | Not needed. Nothing is bound to them by default |
| `set -g prefix C-a`, `set -g prefix2 C-w` | `prefix = "C-a"`, `prefix2 = "C-w"` |
| `bind-key C-a send-prefix` | Already the default: `send-prefix` follows `prefix`. `C-a C-a` sends `C-a` |
| `set -ga terminal-overrides ',alacritty:RGB'` | Not needed; flummux has no terminfo overrides |
| `set -g mouse on` | `mouse = true` |
| `set -s escape-time 0` | `escape-time = 0` (flummux's default is 10) |
| `set -g history-limit 50000` | `history-limit = 50000` |
| `set -g display-time 2000` | `display-time = 2000` under `[options.message]` |
| (no tmux line: an addition) | `type = "line"` under `[options.message]`. It shows messages as tmux does, on the status bar's row (the bottom row without a bar), where any key takes them down; without it they show in a box at the top right (see [Messages](configuration.md#messages)) |
| `set -g focus-events on` | `focus-events = true` |
| `set -g @name value` | `name = "value"` under `[user-options]`. `set -t SESSION @name value` works as it is, from a shell or a key |
| `is_vim` and `bind h/j/k/l if-shell "$is_vim" ...` | `if-pane-command` matches the pane's foreground process name with a regular expression, with no shell and no `ps`. The pattern is the `grep` pattern minus the `ps` state prefix. The match is case-sensitive, where the `grep` was `-i`: a stopped Vim is not the foreground process, so no state check is needed |
| `bind-key -n 'C-\' if-shell ...` (both tmux version branches) | One `[root-bindings]` entry. There is no version check to make |
| `bind s send-keys C-w s`, `bind v send-keys C-w v` | `s = "send-keys C-w s"`, `v = "send-keys C-w v"` |
| (no tmux line: an addition) | `"C-w" = "send-prefix -2"`, so that `C-w C-w` reaches Vim while `C-w` is `prefix2` |
| `setenv -g CHOOSE_TREE_FORMAT ...`, `bind b choose-tree ...`, `bind › choose-tree ...` | A `[bindings]` entry such as `b = '''choose-tree -F "..." "..."'''`: the value of an environment variable is text in flummux, never a format, so the format itself goes into `-F`, and `%%` in the template becomes the chosen id |
| `bind B break-pane -d` | `B = "break-pane -d"` |
| `bind q killp` | `q = "killp"` |
| `bind -r + resize-pane -R 5` and the other three | `{ command = "...", repeat = true }` |
| `unbind r`, `bind r source-file ... \; display-message "Reloaded tmux.conf"` | `r = "source-file"`. In flummux `\;` is a literal semicolon, not a separator, so tmux's `\;` chaining does not carry over (here `source-file` would be given extra arguments and fail). There is no need for it, because a reload reports itself: it shows `Reloaded PATH`, that no file was found, or the error |
| the `tpm` plugin lines (commented out) | Nothing. flummux has no plugins |
| `status-*` and `window-status-*` lines | The option of the same name in `[options]`: `set -g status-style 'bg=blue'` is `status-style = "bg=blue"`, `set -g status off` is `status = "off"`. A `#rrggbb` inside a format's `#[…]` is written `##rrggbb`, and a `%` that is not a time conversion `%%`. `status-justify`, the `*-style` options but `status-style`, and `status` `2` to `5` are not supported yet (see [the status bar](configuration.md#status-bar)) |
| `setw -g mode-keys vi`, `bind -T copy-mode-vi y send -X copy-selection-and-cancel` | `mode-keys = "vi"` in `[options]`, and `y = "send-keys -X copy-selection-and-cancel"` under `[key-tables.copy-mode-vi]` |
| `bind -T copy-mode-vi y send -X copy-pipe-and-cancel "pbcopy"` | Not supported: `copy-pipe` runs no command. A copy already reaches your terminal's clipboard unless `set-clipboard = "off"`, so `copy-selection-and-cancel` does the job |

The `[root-bindings]` line turns on key decoding for as long as it is there.
Asking a client's terminal for mouse reports turns it on too, for that client
until it detaches: `mouse = true` does that, and so does a program in the active
pane that asks for the mouse.
With `mouse` and `focus-events` on, which also need decoding, an Escape is held
for at least 1 ms so that reports split across two reads stay whole. Without
them the same holds from when the first agent connects, or from when you attach
with `allow-programs = true` and `terminal` or `command` set, because
[notifications](configuration.md#notifications) then ask the terminal for its
focus, unless `when = "always"` or all three ways to notify you are off. Once a
client's terminal has been asked for reports, the hold lasts until that client
detaches, even if you then change these options and reload.

## Letting agents do more

[mcp.md](mcp.md) says how to set an agent host up. This section is about the
policy.

A policy limits what AI agents do through flummux. By default they may create
sessions, windows and panes, and type into, read, resize, scroll, break out and
close panes they created. They may zoom a window when they created every pane
the zoom hides, or unzoom it when they created the zoomed pane, and kill or
rename a session or window, or set a session's own options, when they created
every pane in it. They may not
move your focus, read, change or close your panes, or control your terminal. A
pane an agent creates runs a program as you (your shell, or a program the
agent names), so the policy is not a sandbox. It covers what an agent does
through its flummux tools, and refuses the `flummux` command to the agent's
shell and to programs in its panes, but a process can get out of its reach: see
[what the policy does not cover](configuration.md#what-the-policy-does-not-cover).
`[agents]` changes the defaults. You have three lists, which name kinds
(capabilities such as `pane.focus` or `config.reload`):

- `allow`: agents may run these.
- `request`: agents need your confirmation.
- `deny`: agents are refused these, even kinds they have by default.

The kind names and their defaults are in the
[reference](configuration.md#kinds-and-their-defaults), with the commands that
reach each.

### Let my agent move focus

By default an agent cannot change which pane or window you are looking at,
because that interrupts you. To allow it:

```toml
[agents]
allow = ["pane.focus", "window.focus"]
```

This is a dangerous grant, so every time the config loads you see a warning:
`agents may run dangerous actions: pane.focus, window.focus (set warning =
false in [agents] to hide this)`. The warning is there to keep the grant in
view. Set `warning = false` only if you have decided you no longer need it.

### Agents may only create panes

Tighten the other direction. This denies every other kind that is safe, and
keeps the default for the rest:

```toml
[agents]
allow = ["pane.focus"]
deny = ["session.new", "window.new", "server.list", "pane.resize", "pane.zoom", "pane.scroll", "pane.break", "pane.join", "pane.kill", "pane.read", "session.kill", "window.kill", "session.rename", "window.rename", "window.layout", "pane.swap", "buffer.write", "buffer.read", "pane.respawn", "pane.highlight", "session.option", "agent.state"]
```

`split-window` moves focus to the new pane, so a split needs `pane.focus` as
well as `pane.split`. `pane.focus` is denied by default, which is why this
example allows it; that also lets agents run `select-pane`, and it is a
dangerous grant, so you see the warning described above. Agents still type
into their own panes (`pane.input` is set by `input`, below). `deny` can
tighten any kind that is allowed by default.

### Agents may type anywhere

`input` says which panes agents may type into: `"own-panes"` (the default),
`"confirm"`, or `"any"`.

```toml
[agents]
input = "any"
```

With `"any"` an agent can type into every pane, including the ones where you
are logged in. Anything it types runs as you. Treat this as handing over your
shell. flummux warns you each time the config loads: `agents may type into any
pane, and so run any flummux command as you from your shell (set warning = false
in [agents] to hide this)`. The `warning = false`
setting hides the message and not the risk.

### Let agents use the command line

By default agents are kept to their flummux tools. A `flummux` command run in a
pane an agent created, or by its shell when the agent itself runs in a flummux
pane, fails with `command line refused: …`. The shell of an agent whose host runs
outside flummux, such as a desktop app, is not refused: see
[What the policy does not cover](configuration.md#what-the-policy-does-not-cover).
You notice the refusal too: what you type in a pane an agent created is refused as
well, and so is a command you have an agent in a flummux pane run for you (`!` in
Claude Code). Your keys work in every pane, and your own shell beside the agent is
not affected. If you want the old freedom back, for example for scripts that
agents run:

```toml
[agents]
command-line = "allow"
```

Agents' processes then run any `flummux` command as you, whatever the rest of
`[agents]` says, so flummux warns you each time the config loads: `agents may run
any flummux command as you: command-line = "allow" (set warning = false in
[agents] to hide this)`.

### How flummux asks

`request` and `"confirm"` mean "ask the user". When an agent runs a requested
kind, or types into another's pane under `input = "confirm"`, flummux puts a
prompt on the client you used last (any input, or attaching). It names the agent
and the whole action, never cut. Press `y` to allow that action once. Press `n`
or Escape to refuse it. If you do not answer within `confirm-timeout` (30
seconds by default, counted from when the prompt shows on your client), it is
refused. With no client attached it is refused at once, and so is an action too
long to show in full or a prompt that does not fit your screen.

Prompts come one at a time. flummux checks the action again when it runs, so a
pane that has closed or a policy you have reloaded can still refuse it. A
paste never answers a prompt. The agent is told only that you refused, did not
answer, or could not be asked.

### Tell me when an agent needs me

When an agent waits for you or has finished, your terminal rings its bell, unless
the terminal of an attached client has said that it has focus. Many say so only
when it next changes, so the first bell can ring while you look. For a desktop
notification too, choose the sequence your terminal supports:

```toml
[options.notifications]
terminal = "osc777"   # WezTerm, foot, Ghostty; "osc9" for iTerm2, "osc99" for kitty
```

Alacritty supports none of them, so have flummux run a command instead. On macOS:

```toml
[options.notifications]
command = [
  "osascript",
  "-e", "on run argv",
  "-e", "display notification (item 2 of argv) with title (item 1 of argv)",
  "-e", "end run",
]
```

On Linux:

```toml
[options.notifications]
command = ["notify-send", "--app-name=flummux"]
```

flummux adds the title and the text as two more arguments. `notify-send` needs
the session bus of your desktop, so the flummux server must have been started
from the desktop session. Some notification daemons read markup in the text,
which can hold an agent's words and, with `allow-programs`, those of anything a
pane shows.

The command runs where the flummux server runs. Over SSH that is the remote
machine, and only the bell or a sequence reaches your desktop.

Add `bell = false` for silence, and `when = "always"` to be told also while you
look at flummux. An agent says that it works, waits or has finished with
`report-state`, so one that never calls it notifies you only of its questions and
confirmations. The [reference](configuration.md#notifications) has the rest.

Programs in panes can notify you the same way, by the sequence or the command,
if you add `allow-programs = true`. Then anything a pane shows, a file you print
included, can send you a notification too: see
[Programs in panes](configuration.md#notifications).

### Why `config.reload` can only be requested

Reloading can change the policy. An agent that could edit a file and reload it
could grant itself anything. So agents may never run `config.reload` (the
`source-file` command) unconfirmed. It is denied by default. You can move it
to `request`, which asks you each time, and the prompt shows the full
path of every file it may read. Listing it in `allow` is an error. Listing it in `deny`
is accepted. `flummux source-file` is refused where every other command is (see
[Let agents use the command line](#let-agents-use-the-command-line)).

## Scripting

`flummux <command line>` runs one command in the server, so a shell script
can drive it. `flummux help COMMAND` prints how to use a command.
The reads, `list-sessions`, `list-windows`, `list-panes`,
`has-session`, `capture-pane`, `display-message -p` and `list-agent-activity`
([What agents did](configuration.md#what-agents-did)), print to stdout, and
each command exits 1 with its error on stderr when it fails. This script starts a detached session
`build` unless there is one (two scripts running it at once get one session),
shows its panes and saves what its active pane
shows:

```sh
#!/bin/sh
flummux new-session -A -d -s build
flummux list-panes -t build -F '#{pane_id} #{pane_width}x#{pane_height} #{pane_current_command}'
flummux capture-pane -p -S -100 -t build > build.log
```

`has-session` prints nothing: its exit status is the answer. `-F` picks what
each line of a listing says, and `flummux display -p` prints one format for one
pane: `flummux display -p '#{pane_id}'` prints the id of the pane the script
runs in (`$FLUMMUX_PANE`), and `flummux display -p -t %3 '#{pane_title}'`
another pane's title. `capture-pane -p -S -100` prints the screen and
the 100 lines of history above it. When you are done, `flummux kill-session
-t build` closes the session, and `flummux kill-server` closes every session
and stops the server.

A script can act on a pane without selecting it, by the id a listing prints.
This scrolls the pane `%3` back 50 lines, types into it once it is out of copy
mode, and moves its border 10 cells to the right:

```sh
flummux copy-mode -t %3
flummux send-keys -t %3 -N 50 -X scroll-up
flummux send-keys -t %3 -X cancel
flummux send-keys -t %3 'make test' Enter
flummux resize-pane -t %3 -R 10
```

`flummux attach`, and `flummux` or `new` without `-d`, need a terminal. With
their input or output redirected (in a pipe, in a `while read` loop fed from a
file, under `xargs`) they exit 1 with `open terminal failed: not a terminal`,
before they start or reach a server and without reading any of the input. tmux,
by contrast, attaches when only its output is redirected. A script uses
`new -d`.

The reads are for scripts only: binding one to a key is a config error. The
variables, the default lines and the bounds on what a read prints are in the
reference under "Formats" and "Capturing a pane".

`new -d -P` prints the session it made, so a script can create an unnamed
session and use its id:

```sh
id=$(flummux new -d -P -F '#{session_id}')
flummux rename-session -t "$id" scratch
```

In a pane, `flummux switch-client -t SESSION` moves the client attached to
the pane's session to another session, so a script can be your session picker.
With several clients on that session, the one you used most recently moves.
This one needs `fzf`. It shows the names but passes on the session's id, which
a listing prints as it is, while it escapes a backslash in a name:

```sh
#!/bin/sh
row=$(flummux list-sessions -F '#{session_id} #{session_name}' |
  fzf --with-nth 2..) &&
flummux switch-client -t "${row%% *}"
```

To let the picker take a new name too, have `fzf` print what you typed on its
first line, above the entry you chose, and create the session when nothing
matched. The name goes to `new` as you typed it, and the picker passes on the
id that `new -P` prints. Both lines are empty when you leave `fzf` with Escape:

```sh
#!/bin/sh
out=$(flummux list-sessions -F '#{session_id} #{session_name}' |
  fzf --with-nth 2.. --print-query)
name=$(printf '%s\n' "$out" | sed -n 1p)
id=$(printf '%s\n' "$out" | sed -n 2p | cut -d ' ' -f 1)
[ -n "$id" ] || [ -z "$name" ] ||
  id=$(flummux new -A -d -P -F '#{session_id}' -s "$name")
[ -n "$id" ] && flummux switch-client -t "$id"
```

To offer the sessions you used most recently first, sort on `session_activity`,
the time each was last used, and cut it off again:

```sh
flummux list-sessions -F '#{session_activity} #{session_id} #{session_name}' |
  sort -s -k 1,1nr | cut -d ' ' -f 2-
```

It prints what `list-sessions` prints in the scripts above, in that order.
Sessions used within the same second stay in name order.

### An ephemeral session

A picker that runs as the terminal's command wants a session that goes away
with its terminal. Turn `destroy-unattached` on from inside the session, after
the client has attached:

```sh
exec flummux new -s scratch -- sh -c \
  'flummux set-option destroy-unattached on; exec "${SHELL:-/bin/sh}" -l'
```

The option is set from inside because a client must have attached first:
`new -d` followed by `set-option … destroy-unattached on` ends the session
before anyone can attach. If the terminal has already gone when the inner shell
sets it, the session ends at once, so nothing leaks. From then on it ends when
its last client detaches, hangs up or moves to another session, as
`switch-client -t` does. See
[`destroy-unattached`](configuration.md#destroy-unattached).

## Reading a config error

An error names the file, then the table and key, then the problem. Fix the
named line and run `flummux` again. These are real messages.

**An unknown key name.**

```toml-invalid
[actions.split-window]
horizontal = "Ctl-a"
```

```
flummux: /home/me/.config/flummux/config.toml: [actions.split-window] horizontal: unknown key "Ctl-a"
```

`Ctl-a` is not a key. Control is `C-`: write `"C-a"`. The names are in the
reference under "Key names".

**A key bound twice.**

```toml-invalid
[bindings]
"C-i" = "split-window -h"
"Tab" = "new-window"
```

```
flummux: /home/me/.config/flummux/config.toml: [bindings] "Tab": key "Tab" is already bound by [bindings] "C-i"
```

`C-i` and `Tab` are the same key. Keep one.

**A kind in two lists.**

```toml-invalid
[agents]
allow = ["pane.focus"]
deny = ["pane.focus"]
```

```
flummux: /home/me/.config/flummux/config.toml: [agents]: kind "pane.focus" is in both allow and deny
```

Decide what you want and remove it from one list.

Unknown options are errors too, so a typo such as `repeat_time` (the name has
a hyphen: `repeat-time`) is reported with the list of valid names rather than
ignored.

## Known limitations

These are deliberately not built yet.

- Copy mode has no jumps (`f`, `t`, …), no marks,
  brackets, paragraphs, `goto-line` or `scroll-middle`,
  no digit counts (`5j`: use `send-keys -X -N 5 cursor-down`), no
  `refresh-from-pane`, `stop-selection`, `pipe` or `copy-pipe` with a
  command, no `copy-mode -q`, `-H`, `-M`, `-S`, `-d` or `-s`, and no
  `copy-mode-mark-style`, line numbers or position
  format. A resize does not reflow the copy: lines wider than the pane are cut
  on show until copy mode ends, though a copy still gives them whole. Its
  search is plain text: no regular expressions, no incremental search (`C-s`
  and `C-r` ask for the whole text first), no search for the word under the
  cursor (`*`, `#`) and no count of matches.
- A [notification command](configuration.md#notifications) runs on the machine
  where the flummux server runs. Over SSH `osascript` or `notify-send` does not
  reach your own desktop; the bell or a sequence does, if your terminal supports
  it.
- Of the notifications programs in panes send with OSC 99, only the title and the
  text are read: no buttons, icons, sounds or urgency, no closing or updating, and
  no answer to a query.
- The status bar has one row; `status-justify`, the `*-style` options but
  `status-style`, and the bell and activity flags
  are not built.
- Formats have no modifiers but `E:`, `s/…/…/:`, `=N:`, `pN:` and `t/r:`
  (`t/p:`, `m:`, `e|…|:`, …), and commands (`#()`) only in the status formats.
- `show-buffer`, `save-buffer`, `load-buffer`, `choose-buffer` and
  `list-buffers -F`, and reading the host clipboard: a program's OSC 52 query
  is never answered.
- Layouts: `select-layout -E` and `-o`, layout strings, `-Z` on `swap-pane` and
  `rotate-window`, percentages in `main-pane-width` and `main-pane-height`, and
  `swap-pane` between windows. See [Layouts](configuration.md#layouts).
- `list-commands` (`flummux --help` lists them) and `list-keys`.
- `set-option` sets the user options and `destroy-unattached` of one session
  only: no `-g` (use `[user-options]`), no option of `[options]`, and no
  `show-options`. `keep-last`, `keep-group` and `detach-on-destroy` are missing.
- `switch-client -t`, `display-message` without `-p`, `display-panes`,
  `next-agent` and `choose-tree` from the command line fail with
  `no client attached` when the session has no client. For those of these
  commands that tmux has, it takes a client of another session.
- `switch-client` has only `-t` and `-T` (no `-n`, `-p`, `-l`, `-c`, `-r`,
  `-E`, `-Z`), and `-t` takes a session, not a window or a pane.
- `split-window` has only `-c`, `-d`, `-h`, `-t` and `-v` (no `-b`, `-e`, `-F`,
  `-f`, `-I`, `-l`, `-P`, `-p`, `-Z`), and `new-window` only `-c`, `-d` and `-t`
  (no `-a`, `-b`, `-e`, `-E`, `-F`, `-k`, `-n`, `-P`, `-S`).
- `detach-client` has only `-s` (no `-a`, `-E`, `-P`, `-t`).
- `new-session` has only `-A`, `-d`, `-F`, `-P` and `-s` (no `-c`, `-D`, `-E`,
  `-e`, `-f`, `-n`, `-t`, `-X`, `-x`, `-y`), and cannot be bound to a key.
- Hyperlinks (`OSC 8`) are shown as plain text, and a program cannot save and
  restore its title (`CSI 22 t`, `CSI 23 t`).
- A program cannot set its pane's foreground or background colour (OSC 10, 11),
  nor ask for the palette or the cursor's colour (OSC 4, 12). It can ask for the
  foreground and background, but gets no answer while no client is attached to
  its session or before the client's terminal has told flummux its colours.
- A program sets the shape of its cursor, but there is no `cursor-style`,
  `cursor-colour` or `prompt-cursor-style` option, and no cursor colour.
- A session takes only `SSH_AUTH_SOCK`, `SSH_CONNECTION`, `DISPLAY`,
  `WAYLAND_DISPLAY` and `XAUTHORITY` from the client that creates it or attaches
  to it (see
  [The environment of panes](configuration.md#the-environment-of-panes)). The
  list cannot be changed and is shorter than tmux's: there is no
  `update-environment`, and no `set-environment`, `show-environment` or `-E`. As
  in tmux, a program that is already running keeps the values it started with,
  so after a new login a shell from before still has the old `SSH_AUTH_SOCK`. To
  have such shells reach your agent too, give the agent's socket a fixed path
  that each login points at its own socket, in the file your login shell reads
  (`~/.zprofile` for zsh; for bash, `~/.bash_profile` if you have one, else
  `~/.profile`):

  ```sh
  if [ -n "$SSH_CONNECTION" ] && [ -S "$SSH_AUTH_SOCK" ] &&
    [ "$SSH_AUTH_SOCK" != "$HOME/.ssh/agent.sock" ]; then
    ln -sf "$SSH_AUTH_SOCK" "$HOME/.ssh/agent.sock" &&
      export SSH_AUTH_SOCK="$HOME/.ssh/agent.sock"
  fi
  ```

  It works for shells in panes that start after you have logged in with it and
  attached, and the path leads to the agent of the latest login. For `DISPLAY`
  and the like, `export` the new value in the shell.
- An emoji made of several characters takes two columns, as in tmux, but there
  is no `codepoint-widths` and no `variation-selector-always-wide`. A few emoji
  printed alone, such as `☝` and `✌`, take one column where tmux gives them
  two. In the status bar, a message or a box, an emoji whose parts are joined by
  a zero-width joiner, such as a family, shows as its parts with `U+FFFD`
  between them.
- While it draws, flummux turns off line wrapping in your terminal. When it
  exits, it has the terminal restore your own setting. Some terminals cannot
  save that setting, among them Alacritty, WezTerm, Windows Terminal, iTerm2
  before 3.7.10, the terminals in VS Code and JetBrains' editors, the Linux
  console, and GNU screen, Zellij, mosh and tmux if you run flummux inside
  them. There, line wrapping is on after flummux exits. If you had turned it
  off (`printf '\033[?7l'`), turn it off again.
- If you run flummux inside tmux, an emoji made of several characters can lose
  parts at the right edge of the screen, such as its skin tone. A soft hyphen
  there covers the letter before it, and some vowel signs, such as the Bengali
  `U+09BE`, show on the wrong letter.
- The MCP bridge's own limits are in [mcp.md](mcp.md#known-limitations).
