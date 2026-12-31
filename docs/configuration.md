# Configuration

flummux reads one TOML file. Anything you set overrides its default, and
anything you leave out keeps its default. An empty file, or no file, means the
defaults below.

This is the reference. For examples organised by task, see the
[config guide](config-guide.md). If you are an AI agent asked to edit a config,
read [config-for-agents.md](config-for-agents.md).

## Where the file is

1. `flummux -f FILE ...`. A relative path is taken against the directory you
   ran `flummux` in. The file must exist.
2. Otherwise the first of these that exists, on macOS too:
   1. `~/.config/flummux/config.toml`
   2. `~/.config/flummux/flummux.toml`
   3. `~/.flummux.toml`

If `$XDG_CONFIG_HOME` is an absolute path, it takes the place of `~/.config`,
which is then not looked at, even if there is no file under `$XDG_CONFIG_HOME`.
`~/.flummux.toml` stays where it is.

At most one file is used, and files are never combined. If none of the default
files exists, flummux uses the defaults. One that cannot be read or is invalid is
an error, and the files after it are not tried. Only regular files up to 1 MiB
are read; a directory, a FIFO or a device is an error.

`-f` only matters when your command starts the server. If a server is already
running, `-f` is ignored, as in tmux.

## When it is read

The server reads the file when it starts, and again on `source-file` (bind it
under `[actions]` or `[bindings]`; it is unbound by default). Each
`source-file` without a path looks for the file again, so it finds a file
created since the server started.

A bad file is refused. Before starting a server, `flummux` checks the file and
prints the error to your terminal, then exits without starting one. The error
names the file, the table and the key:

```
flummux: /home/me/.config/flummux/config.toml: [actions.split-window] horizontal: unknown key "Ctl-a"
```

The server also refuses to start on a bad file. If a reload fails, the running
configuration is unchanged, and the error is shown to whoever asked for the
reload and logged (to the server's log file).

## The defaults

An empty file is equivalent to:

```toml
[options]
prefix = "C-b"
prefix2 = "none"
repeat-time = 500                    # ms; 0 turns repeat off
escape-time = 10                     # ms a lone Escape is held, at least 1 even at 0
mouse = false                        # click to focus, drag borders, select, scroll
focus-events = false                 # tell panes that ask when focus moves
history-limit = 2000                 # lines of scrollback in each new pane
base-index = 0
renumber-windows = false
default-shell = ""                   # "" means $SHELL, else /bin/sh
default-command = ""                 # "" runs default-shell as a login shell; else `default-shell -c <command>`
default-terminal = "xterm-256color"  # TERM in panes
pane-border-style = "default"
pane-active-border-style = "fg=green"
pane-border-lines = "single"         # single | double | heavy | simple
pane-highlight-colour = "yellow"     # marks panes an agent created or is typing into
pane-highlight-pulse = ["colour", "brightness", "ripple"]
highlight-pane-colour = "magenta"    # highlight-pane's pulse
highlight-ripple-depth = 4           # rings highlight-pane's ripple travels, 1 to 10
highlight-ripple-width = 2           # rings it tints at once, 1 to highlight-ripple-depth
highlight-ripple-direction = "in"    # in | out | both: across the pane, its neighbours, or both
set-clipboard = "external"           # on | external | off: who sets the host clipboard
buffer-limit = 50                    # automatic paste buffers kept
main-pane-width = 80                 # columns of the main pane in main-vertical layouts
main-pane-height = 24                # rows of the main pane in main-horizontal layouts
automatic-rename = true              # a window follows its active pane's command
allow-rename = false                 # let programs name their window with ESC k
set-titles = false                   # set the terminal's title
set-titles-string = "#{session_name}:#{window_index}:#{window_name} - \"#{pane_title}\""
remain-on-exit = "off"               # off | on | failed | key | failed-key
bell-action = "any"                  # any | none | current | other
visual-bell = "off"                  # off | on | both
pane-base-index = 0
display-panes-time = 1000            # ms the pane numbers stay; 0 keeps them until a key
display-panes-colour = "blue"
display-panes-active-colour = "red"
default-size = "80x24"               # COLSxROWS of a session created detached
window-size = "smallest"             # smallest | largest | latest | manual
aggressive-resize = true             # must be true
mode-keys = "emacs"                  # emacs | vi: copy mode's key table
mode-style = "bg=yellow,fg=black"    # the selection in copy mode
word-separators = "!\"#$%&'()*+,-./:;<=>?@[\\]^`{|}~"  # what ends a word in copy mode
status = "on"                        # on | off
status-position = "bottom"           # top | bottom
status-interval = 15                 # seconds between ticks; 0 ticks once
status-style = "bg=green,fg=black"
status-left = "[#S] "
status-left-length = 10
status-right = '#{?pane_title,"#{=21:pane_title}" ,}%H:%M %d-%b-%y'
status-right-length = 40
window-status-format = "#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }"
window-status-current-format = "#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }"
window-status-separator = " "
wrap-search = true                   # a copy-mode search goes on from the other end
copy-mode-match-style = "bg=cyan,fg=black"            # search matches in copy mode
copy-mode-current-match-style = "bg=magenta,fg=black" # the match at the cursor

[options.message]                    # see Messages
type = "box"                         # box | line: a box over the panes, or one row as in tmux
position = "top-right"               # top-left | top | top-right | center | bottom-left | bottom | bottom-right
display-time = 750                   # ms a message stays on screen; 0 keeps it until any key

[options.prompt]
position = "center"                  # where prompts go; the same values
close-question-in-view = true        # an agent's question closes when you go to its pane

[options.notifications]              # see Notifications
terminal = "off"                     # off | osc9 | osc99 | osc777
command = []                         # a program and its arguments; [] runs nothing
bell = true                          # ring the terminal
when = "unfocused"                   # unfocused | always
allow-programs = false               # true: programs in panes may notify you too

[actions]                            # action = key, or [keys]; [] unbinds
new-window = "c"
detach-client = "d"
# send-prefix = …            # unset: follows whatever prefix is
source-file = []
paste-buffer = "]"                   # paste-buffer -p
delete-buffer = "-"
rename-window = ","
rename-session = "$"
display-panes = "q"
copy-mode = "["                      # copy-mode; [actions.copy-mode] page-up = "PPage" is copy-mode -u

[actions.split-window]
horizontal = "%"                     # split-window -h
vertical = '"'                       # split-window -v

[actions.select-window]
next = "n"
previous = "p"
last = "l"
0 = "0"                              # ... through 9 = "9"; any u32, written without a sign or leading zeros, is a variant

[actions.select-pane]
up = "Up"
down = "Down"
left = "Left"
right = "Right"
next = "o"
previous = []
last = ";"

[actions.resize-pane]                # resize variants repeat, as tmux's bind -r
up = "C-Up"                          # down/left/right likewise: 1 cell
up-fast = "M-Up"                     # down-fast/left-fast/right-fast: 5 cells
zoom = "z"                           # resize-pane -Z

[actions.select-layout]              # select-layout NAME; next is next-layout
even-horizontal = "M-1"
even-vertical = "M-2"
main-horizontal = "M-3"
main-horizontal-mirrored = "M-6"
main-vertical = "M-4"
main-vertical-mirrored = "M-7"
tiled = "M-5"
next = "Space"
previous = []                        # previous-layout

[actions.swap-pane]
up = "{"                             # swap-pane -U
down = "}"                           # swap-pane -D

[actions.rotate-window]
up = "C-o"                           # rotate-window
down = "M-o"                         # rotate-window -D

[actions.choose-tree]
sessions = "s"                       # choose-tree -s
windows = "w"                        # choose-tree -w

[bindings]                           # raw tmux layer: key = command line
# "|" = "split-window -h"
# "C-Up" = { command = "resize-pane -U", repeat = true }
# "z" = "none"                       # unbind

[root-bindings]                      # like [bindings], but typed without the prefix
# "C-\\" = "select-pane -l"

# [key-tables.NAME]                  # more key tables; switch-client -T NAME enters one
# h = "select-pane -L"

# [key-tables.copy-mode]             # built in, as is copy-mode-vi: copy mode's keys (see Copy mode)
# y = "send-keys -X copy-selection"  # laid over the defaults; "none" unbinds one

[agents]
allow = []
request = []
deny = []
input = "own-panes"
command-line = "deny"                # or "allow": flummux commands from agents' processes
pane-limit = 32
confirm-timeout = 30000              # ms to answer a confirmation prompt
warning = true
```

Unknown tables and keys are errors, not ignored.

## Bindings

There are two layers, and both end up as a key bound to a command line.

- `[actions]` binds an action to keys: `[actions.split-window] horizontal =
  "|"`. A value is one key or a list of keys; `[]` unbinds the action.
- `[bindings]` binds a key to a command line directly: `"|" = "split-window
  -h"`. The table form `{ command = "...", repeat = true }` makes the binding
  repeatable. `"none"` unbinds the key.

`[actions]` and `[bindings]` are in the prefix table: they fire after the
prefix key. `[root-bindings]` is the root table, tmux's `bind -n`: its keys
fire without the prefix. It takes the same values as `[bindings]`. `repeat` is
accepted and changes nothing, because the root table is always active. A key
may be in both tables. A key table of your own is a third place keys live: see
[Key tables](#key-tables).

Input is decoded into keys only while `[root-bindings]` has an entry, or
`mouse` or `focus-events` is on, or a prompt, a `choose-tree` tree, a warning's
box, the pane numbers or a dead pane that a key closes is up, or, for a client
whose terminal has been asked for mouse reports, by `mouse = true` or by a
program (see [mouse](#mouse)), or for focus reports, by `focus-events = true` or
for [notifications](#notifications), from then until it detaches, or for a client
whose terminal has an erase character other than DEL (see
[Key names](#key-names)).
With none
of these, every byte goes to the pane except the prefix, and
outside a paste. With one of the first three, once the terminal was asked, or
with such an erase character,
a key that is not bound still reaches the pane byte for byte, as typed, except
that the pane gets DEL for that erase character; under a
tree, none does. An Escape is held for
`escape-time` (at least 1 ms), as in tmux, so that an arrow key split across two
reads is still one key and cannot fire a binding on its last byte. Bytes that
arrive in one read are always read as one sequence, so `ESC` followed by `C-\`
is the unbound key `M-C-\`, not an `ESC` and a `C-\`. A key that stops part
way (`ESC [ 1` and nothing more) is given up on once `escape-time` has passed,
and never sooner than 1 ms. It then goes where an unbound key typed there goes:
to the pane, in a repeat window too, but nowhere after the prefix, after
`switch-client -T`, in copy mode or under a tree. `ESC [` and `ESC O` with
nothing more are the keys `M-[` and `M-O`, which is what Alt-[ and Alt-O send,
so a binding on either runs after that wait.

Bracketed pastes are never read as keys. While the active pane asks for
bracketed paste (mode 2004), the client turns it on in the host terminal, which
then wraps each paste in `ESC [200~` and `ESC [201~`. Everything from the start
bracket to the end bracket reaches the pane exactly as it arrived, brackets
included: the prefix, root keys, mouse and focus reports inside a paste do
nothing, as in tmux. A pane that did not ask for bracketed paste can see the
brackets only in the moment between a focus or mode change and the host
terminal hearing about it. A paste cancels a prefix pressed just before it. The
start bracket is recognised even when it arrives in pieces further apart than
`escape-time`. The part that came before `escape-time` ran out is then read as
typed keys, as it would be without a paste, but nothing inside the paste is,
except in three cases: a binding that ran on that part repeats or switches the
key table; copy mode read `ESC [ 2` or more of the bracket as a key that
stopped part way; or that part did not reach the pane (it ran a binding, was
swallowed or went to a tree, say) and the rest of the bracket then stops part
way for `escape-time` too. If the end bracket never comes, the paste is over
once no input has arrived for 5 seconds, and keys work again. A bracketed paste
begun while a box or the pane numbers are up is swallowed whole instead; one
begun at the numbers, with no box over them, also takes them down. One begun
before they came up still reaches the pane whole, and leaves them up, where
tmux drops the rest of a paste when `display-panes` runs during it. A box turns
bracketed paste on itself, but the numbers do not: over a pane that did not ask
for it, a paste arrives as typed keys, and the numbers take the first.

### Precedence

Setting an action variant replaces that variant's default keys.
`horizontal = "|"` means `%` no longer splits; write `["%", "|"]` to keep both.
Variants you do not mention keep their defaults. `[bindings]` entries and action
keys are applied over the defaults, key by key.

A key bound twice by you is an error naming both places. That includes two
spellings of one key: `"C-i"` and `"Tab"` are the same key, as are `"C-m"` and
`"Enter"`. The defaults do not conflict with each other while `prefix` is
`C-b`. A prefix that is also a default key changes that: see "The prefix".

### Key tables

`[key-tables.NAME]` declares a key table of your own, tmux's `bind-key -T
NAME`. It takes the same values as `[bindings]`: a command line, `{ command =
"...", repeat = true }` and `"none"`. Nothing enters it by itself. A key bound
to `switch-client -T NAME` makes the next key typed be looked up in `NAME`.
The tables `prefix` and `root` always exist and are written `[bindings]` and
`[root-bindings]`. So do copy mode's tables, `copy-mode` (emacs keys) and
`copy-mode-vi`, which come with keys of their own (see [Copy mode](#copy-mode)):
`[key-tables.copy-mode]` and `[key-tables.copy-mode-vi]` lay your keys over
those, and `"none"` unbinds one of them.

```toml
[bindings]
r = "switch-client -T resize"

[key-tables.resize]
h = { command = "resize-pane -L 5", repeat = true }
l = { command = "resize-pane -R 5", repeat = true }
z = "resize-pane -Z"
```

Here `C-b r` enters the table. `h` and `l` then resize and keep the table open
for `repeat-time`, and `z` zooms once and leaves.

A table is declared by these rules:

- `NAME` is 1 to 32 bytes of ASCII letters, digits, `-` and `_`. Any other
  name is an error: `invalid key table name "a b": use 1 to 32 letters,
  digits, - or _`. `[key-tables.prefix]` and `[key-tables.root]` are errors
  that point at `[bindings]` and `[root-bindings]`, so each table has one
  spelling. A value of `[key-tables]` that is not a table is an error.
- A table may be empty. It exists, so `switch-client -T NAME` is valid, and
  the next key typed there does nothing.
- `"none"` unbinds a key. A table of your own has no default keys, so it binds
  nothing there; it is for tables that come with keys of their own.
- Every command line is checked as a `[bindings]` one is, including the
  branches of an `if-pane-command`: an unknown command, a read such as
  `list-panes` and a relative `source-file` path are errors.
- A key bound twice in one table is an error naming both places, and two
  spellings of one key count as twice: `[key-tables.resize] "Tab": key "Tab"
  is already bound by [key-tables.resize] "C-i"`. The same key in different
  tables is fine.
- A `switch-client -T` that names a table that is not `prefix`, `root`,
  `copy-mode`, `copy-mode-vi` or declared is an error when the config loads, in an `if-pane-command` branch
  or a `choose-tree` template too: `can't find key table: NAME`.

While a client is in a table `T` of your own, the next key it types is read
by these rules, which are tmux's, except that an unbound key does not fall
back to the root table:

1. The prefix key, or `prefix2`, switches the client to the prefix table, as
   in tmux. A binding of the prefix key in `T` therefore never fires; that is
   not an error, as it is not one in `[root-bindings]`.
2. A key bound in `T` runs its binding. The client then returns to the root
   table, unless the binding has `repeat = true` and `repeat-time` is not 0:
   then further keys are looked up in `T` without switching again, until
   `repeat-time` after the last repeat key.
3. A key that is not bound in `T` does nothing and returns the client to the
   root table. It is swallowed and never typed into the pane, as an unbound
   key after the prefix is. tmux falls back to its root table for it;
   flummux does not.
4. In a repeat window of `T`, a key that is not a repeatable binding of `T`
   ends the window and is treated as typed at the root: a root binding runs,
   otherwise its bytes reach the pane.
5. A lone Escape is held for `escape-time`, then is the key `Escape`, which
   `T` can bind, as after the prefix. So are Alt-[ and Alt-O, then the keys
   `M-[` and `M-O`.
6. A paste ends the table, and reaches the pane whole.
7. With `mouse = true`, a mouse button press or a wheel turn ends the table.
   Motion, a drag, a
   release and a focus report leave it pending. A sideways turn or a press of
   buttons 8 to 11 that comes as the first key read in `T` is swallowed, as an
   unbound key is. In a repeat window of `T` it ends the window and reaches the
   program under the pointer, if that asked for the mouse.
8. A binding in `T` that runs `switch-client -T U` moves the client to `U`
   for the next key, and ends a repeat window in progress. That is tmux's
   chaining: `a`, then `b`, then `c`.
9. A reload returns every client to the root table.

For a prompt or a warning's box over the panes, a key typed in a table is like
one typed after the prefix: it closes the warning, without running its
binding, and never answers a prompt, which swallows it. Either way the client
returns to the root table. A repeatable key that such a box takes opens no
repeat window, so the next key is not run as a repeat. Any other
[message](#messages) box takes no keys, so a table works under it as anywhere.

While the client's active pane is in copy mode, its **base table**, the one
keys typed without the prefix are looked up in, is `copy-mode`, or
`copy-mode-vi` under `mode-keys = "vi"`, instead of the root table. Every key
is then decoded, and a key the table does not bind does nothing: it is never
typed into the pane (it is logged at debug level). The prefix still wins, and
prefix bindings run as usual. A repeat window falls back to the base table
for a key it does not repeat. A table entered with `switch-client -T` does
not: as in rule 3 above, a key it does not bind does nothing. A
paste still reaches the pane. If a command enters copy mode just after an
Escape reached the program, the bytes after it that could still make it the
start of a paste reach the program too, and copy mode reads from the first
byte that cannot. While a prompt, a `choose-tree` tree, a warning's box or the
pane numbers of `display-panes` are on the client's screen the base table is the root table:
they take the keys typed without the prefix, and copy mode reads them again once they close.
Which base table applies is worked out from the
client's active pane before each key, so a reload that changes
`mode-keys` takes effect at the next key, and keys follow focus out of a pane
in copy mode.

Keys that arrive in one read are read in order, and each is acted on before
the next is read. A chord such as `C-b r h` that arrives whole (over SSH, or
from a fast typist) reads `h` in the table `r` entered, as tmux does. In
`C-b [ k k` both `k` are copy mode's, and in `C-b [ q x` the `x` reaches the
pane. Whatever a key changes, including a focus change, holds for the next key:
`C-b o x` types `x` into the other pane, or drops it if that pane is in copy
mode. Splitting a read this way does not change what a paste does:
in a read that holds a paste, or that begins inside one, no key answers a
prompt or closes a warning's box, however the read is split.

### Command lines

A command line is a command name, its flags and its arguments, split into
words by the rules below. They follow tmux's, with the differences listed at the
end. They apply to a binding in the config and to a branch of
`if-pane-command`. From a shell, the shell splits the words, and only the flag
rules and the reserved trailing `;` apply: see "From the shell".

**Words.** Words are separated by blanks. Single quotes group a word and
nothing inside them is special. Inside double quotes, and outside quotes, a
backslash escapes the next character. Quoted and bare parts of one word join:
`f'g h'i` is the one word `fg hi`.

**Escapes.** These work in double quotes and outside quotes:

| Escape | Is |
|---|---|
| `\a` `\b` `\e` `\f` | U+0007, U+0008, escape (U+001B), U+000C |
| `\n` `\r` `\t` `\v` | newline, carriage return, tab, U+000B |
| `\s` | a space |
| `\ooo` | exactly three octal digits, `\001` to `\177` |
| `\uXXXX`, `\UXXXXXXXX` | the character with that hex code: exactly 4 or 8 digits, not zero, a valid character |

A backslash before a blank, or at the end of the line, is a backslash, so
`send-keys C-\ C-n` is the two keys `C-\` and `C-n`. A backslash before a
digit `0` to `7`, `u` or `U` starts a numeric escape, and one that does not
match the table, such as `\4`, `\08` or `\u12`, is an error. A backslash
before any other character is that character: `\\`, `\"`, `\'`, `\;` and `\$`
give `\`, `"`, `'`, `;` and `$`. A regular expression is best in single quotes,
since double quotes take its backslashes.

**Semicolons.** `;` is reserved for command sequences, which flummux does not
have yet. An unquoted `;` is an error. Write `\;` or `';'` for the character.

**Flags.** A command may take several flags, in any order, each once. `-hd` is
`-h -d`. A flag that takes a value takes the rest of its word or else the next
word: `-t :.+` and `-t:.+` are the same. The value of a direction flag of
`resize-pane` may be left out: the next word is its value unless that word
starts with `-` and a letter or another `-`, so `-R 5 -t %3` and `-R -t %3`
both work, but `-Rt %3` gives `-R` the value `t`. Flags end at the first
argument or at `--`, so `send-keys -l -- -n` types `-n`, and in
`send-keys ls -la Enter` the `-la` is text. A `--` after the first argument is
an argument like any other word, in every command. Which flags a command allows
together is up to the command.

**Nesting.** An argument that is a command line (a branch of `if-pane-command`)
is one quoted word, parsed by the same rules, to any depth. Quote it with
whichever quote characters it does not hold, or escape them in double quotes.

**TOML first.** A binding is a TOML string before it is a command line. In a
`"..."` TOML string `\\` is one backslash and `\"` a quote. A TOML literal
string, `'...'` or `'''...'''`, passes backslashes and double quotes through
untouched, which suits command lines:

```toml
[bindings]
a = 'display-message "say \"hi\""'                  # say "hi"
b = '''display-message "it's \"done\""'''           # both quote characters
c = "send-keys C-\\ C-n"                            # the keys C-\ and C-n
d = 'send-keys -l \;'                               # types ;
e = 'send-keys -l "tab:\t."'                        # a real tab
f = '''if-pane-command '^n?vim$' 'send-keys C-w' "if-pane-command fzf 'send-keys C-c' \"display-message 'not vim or fzf'\"" '''
g = "display-message 'two  spaces'"                  # quote a blank; a\ b is two words
```

**From the shell.** `flummux <command line>` gets its words from the shell.
Each argument is one word as is: no quotes or escapes are processed again,
except that a trailing `;` is reserved (`'a\;'` gives `a;`). A branch is still
a command line:
`flummux if-pane-command vim 'send-keys "a b"' 'select-pane -L'`.

**Differences from tmux.**

- Unlike tmux, a backslash does not escape a blank: `a\ b` is the two words
  `a\` and `b`. To put a blank in a word, quote it: `'a b'`.
- A backslash at the end of a line is a backslash, not an error.
- Octal escapes are only `\001` to `\177`; use `\u` or `\U` for the rest.
- A repeated flag, or two flags a command cannot combine, is an error naming
  them.
- `\;` is a literal semicolon, not a command separator, so tmux's
  `send-keys foo \; send-keys Enter` does not chain: it is one `send-keys`
  that types `foo`, `;`, `send-keys` and `Enter`.
- `~`, `#` comments, `{ }` blocks, line continuation, `%if` and `;`
  sequences are not supported, and `~ # { } %` are ordinary characters. `$` is
  an ordinary character too, except in a format, such as the text of
  `display-message` or a `-c`: see [Environment variables](#environment-variables).
- `join-pane` and `move-pane` take no `-b`, `-f`, `-l` or `-p`, and `-s`
  defaults to the active pane, as there are no marked panes.
- A window that is not shown and that `break-pane -d` moves within its session
  is still one used before, so `last-window` finds it. tmux forgets it.

| Command line | Meaning |
|---|---|
| `detach-client [-s SESSION]` (`detach`) | Detach this client, or with `-s` every client of `SESSION` (see [Targets](#targets)), which may have none. Each prints `[detached (from session NAME)]`, the session it was in, by its name then. From the command line without `-s`, see [The command line](#the-command-line) |
| `new-window [-d] [-c DIR] [-t WINDOW] [COMMAND...]` (`neww`) | Open a window and select it; `-d` does not select it. `-t` says where it goes (see [Targets](#targets)): a session, for its lowest free index, or an index, which no window may have yet. Without it, the current session. Without `COMMAND` it runs `default-command`; one word runs as `default-shell -c WORD`, several run as they are. `-c DIR` sets the directory it starts in (see below) |
| `send-prefix [-2]` | Send the prefix key to the pane; `-2` sends `prefix2` |
| `send-keys -X [-N COUNT] [-t PANE] NAME [PATTERN]` (`send`) | Run the copy-mode command `NAME` on `PANE` (see [Targets](#targets)), or the active pane, `COUNT` times for a movement or a search; a search's `PATTERN` is required here: see [Copy mode](#copy-mode). `-X` cannot be combined with `-l` |
| `send-keys [-l] [-t PANE] KEY…` (`send`) | Type into `PANE`, or the active pane. An argument naming a key (`C-w`, `Up`, `Enter`) is sent as that key, encoded for the pane's current modes; anything else is typed as text. `-l` types every argument as text. Flags end at the first key |
| `next-window`, `previous-window`, `last-window` | Move between windows. `last-window` goes to the window used before this one, also if `break-pane` moved it within the session while it was not shown; once that one has closed, to the one used before it |
| `last-pane` | Select the pane active before this one; once that one has closed or left the window, the one active before it |
| `split-window [-h\|-v] [-d] [-c DIR] [-t PANE] [COMMAND...]` | Split `PANE`, or the active pane; `-v` (the default) stacks panes, `-h` puts them side by side. The new pane becomes its window's active pane unless `-d`; the current window stays the same, also when `PANE` is in another one. Without `COMMAND` it runs `default-command`; one word runs as `default-shell -c WORD`, several run as they are. `-c DIR` sets the directory it starts in (see below) |
| `select-window -t WINDOW` | Select the window `WINDOW` names: see [Targets](#targets). `-t :=N` (or `-t N`) is window number `N` of the current session |
| `select-pane [-t PANE] -U\|-D\|-L\|-R\|-l` (`selectp`) | Select the pane above, below, left or right of `PANE` (see [Targets](#targets)), or of the active pane, or the last pane of its window |
| `select-pane -t PANE` | Make `PANE` the active pane of its window. The window shown stays the same |
| `select-pane -t :.+` / `-t :.-` | Next or previous pane |
| `resize-pane [-t PANE] -U\|-D\|-L\|-R [N]` (`resizep`) | Resize `PANE` (see [Targets](#targets)), or the active pane, by `N` cells (default 1). `N` follows its flag (`-R 5`, `-R5`) or all the flags (`-R -t %3 5`), where a negative one needs `--` before it (`-R -t %3 -- -5`); after a flag that has one, one more argument is ignored, whatever it is. The border goes as far as it can when `N` is larger, a negative `N` moves it the other way, and `0` only unzooms the window |
| `resize-pane [-t PANE] -Z` | Toggle zoom. `PANE` becomes its window's active pane when this zooms it; a window that is already zoomed is unzoomed, whichever pane `PANE` is |
| `select-layout [-n\|-p] [-t PANE] [LAYOUT]` (`selectl`) | Arrange the window of `PANE`, or the current window, as the preset `LAYOUT`; `-n` and `-p` pick the one after or before the window's last one. With none of them it applies the window's last layout again: see [Layouts](#layouts). `-t` takes any [target](#targets) that names a pane |
| `next-layout [-t WINDOW]` (`nextl`), `previous-layout [-t WINDOW]` (`prevl`) | `select-layout -n` and `select-layout -p` |
| `swap-pane [-d] [-D\|-U] [-s PANE] [-t PANE]` (`swapp`) | Exchange the places of the `-t` pane and the `-s` pane, each the current pane when not given, or of the `-t` pane and the one after it (`-D`) or before it (`-U`) in layout order, wrapping. Both must be in one window. Unless `-d`, the `-t` pane becomes the active pane |
| `rotate-window [-D\|-U] [-t WINDOW]` (`rotatew`) | Move every pane one place back in layout order (`-U`, the default), the first to the last place, or one place on (`-D`). The pane that arrives in the active pane's place becomes the active pane |
| `kill-pane [-t PANE]` (`killp`) | Close `PANE` (see [Targets](#targets)), or the active pane. If it was the active pane, the one active before it takes over, or with none the pane before it in layout order, else the one after it. Its window closes with its last pane, and the session with its last window. Unbound by default |
| `break-pane [-d] [-s PANE]` (`breakp`) | Move `PANE` (see [Targets](#targets)), or the active pane, into a new window of the current session and select it. With `-d` that window is not selected; if it was the one its session shows, the session shows the window used before it instead, or with none the nearest lower index, else the highest. `PANE` may come from another session. The only pane of a window takes the window itself along: it keeps its name, gets the lowest free index of the current session (a new one if it was there already), and a session left with no window ends. Unbound by default |
| `join-pane [-d] [-h\|-v] [-s PANE] [-t PANE]` (`joinp`), `move-pane [-d] [-h\|-v] [-s PANE] [-t PANE]` (`movep`) | Move the pane `-s` names beside the pane `-t` names (each a pane target, see [Targets](#targets); each defaults to the active pane), splitting that pane: `-v` (the default) puts it below, `-h` to the right. It may come from any window of any session, its own included. A window left with no pane closes, as with `kill-window`, and a session left with no window ends. The moved pane becomes its window's active pane and that window the current one; `-d` leaves the selection alone. `move-pane` is the same command. Unbound by default: `j = "join-pane -h -s :1"` folds window 1's active pane into the current window |
| `respawn-pane [-k] [-c DIR] [-t PANE] [COMMAND...]` (`respawnp`) | Start a new program in `PANE`, or the active pane, keeping its id, size and place, on a fresh screen. Without `COMMAND` it runs the command the pane last started, a login shell again as a login shell, in the pane's own directory (see below); one word runs as `default-shell -c WORD`, several run as they are. `-c DIR` sets the working directory (see below); if it cannot be used the command fails with an error that names it, and a program still running in the pane is left running, even with `-k`. A pane whose program still runs is refused with `pane %N is still running` unless `-k`, which hangs that program up first and starts the new one once it has exited. A program that cannot start leaves the pane dead, with why on its last row, whatever `remain-on-exit` says. From the command line it answers once the program has started. Unbound by default |
| `highlight-pane [-d DURATION] [-t PANE]` | Pulse the border of `PANE`, or the active pane, for `DURATION` milliseconds (100 to 10000, default 3000) in `highlight-pane-colour`, while a ripple moves from its edge, inward across the pane's cells by default, or outward across its neighbours' cells or both if `highlight-ripple-direction` says so (see `highlight-ripple-depth`). A second one restarts the pulse; the border then returns to what it was. It changes no focus, zoom or text, and prints nothing from the command line. If the pane is not on show, because its window is not its session's active one or another pane is zoomed over it, its window is also flagged (`window_highlight_flag`, `^` in `window_flags`) until a client shows the pane; the flag stays when the highlight ends. If the pane closes or moves to another window, the flag stays with the window until a client shows the window. The `highlight-pane` agent tool takes its `duration` in seconds, not milliseconds (0.1 to 10, default 3). Unbound by default |
| `display-message [-p] [-d MS] [-P POSITION] [-T TYPE] [-t PANE] TEXT` (`display`) | Show `TEXT`, a [format](#formats) of `PANE` (see [Targets](#targets)) or of the active pane, as a [message](#messages): by default in a box at the top right for 750 ms. `-T` (`box` or `line`), `-P` (a position, such as `bottom-left`) and `-d` (milliseconds, from 0 to 4294967295; `0` keeps it until a key) take the place of `type`, `position` and `display-time` under `[options.message]` for this message; each one left out comes from there. Its `#[STYLE]` runs colour the text after them, and `#[default]` returns to the message's own style. The flags come before `TEXT`. Words are joined by single spaces, and the result is read as a format when the command line is: a `#` is written `##`, and a bad format in a binding is a config error. From the command line it shows on a client attached to `PANE`'s session (see "The command line"). `-p` prints the expansion and a newline to the command line instead, escaped as a listing is; it is a read, and `-d`, `-P` and `-T` then change nothing. Bind it with `[bindings]`; no key has it by default |
| `display-panes` (`displayp`) | Show each visible pane's number over it, the active pane's in `display-panes-active-colour` and the others in `display-panes-colour`, for `display-panes-time` ms or until the client types a key. A single digit typed then selects the pane with that number, even while the active pane is in copy mode: the numbers take the key, and copy mode does not see it. Any key takes the numbers down and does nothing else. While a `choose-tree` tree, a prompt or a warning's box is up, keys go to that instead, and a chord typed under a tree runs its binding; the numbers take a key once it has closed, if they are still up. A bracketed paste begun at them also takes them down, and is swallowed; one begun before they came up goes on to the pane and leaves them up. From the command line it shows on the client used most recently of those attached to the session, or fails with `no client attached`. Bound to `q` by the `display-panes` action |
| `next-agent` | Show the next pane whose agent [waits for you](mcp.md#what-an-agent-is-doing), in any window or session, on the client. The agent that has waited longest comes first; from a pane whose agent waits it goes to the one after it, and from the last to the first. It moves the client as choosing the pane in `choose-tree` does. With none waiting it shows `no agent is waiting` and moves nothing. It has no default key |
| `if-pane-command PATTERN THEN [ELSE]` | Run the command line `THEN` when the active pane's foreground process name matches the regular expression `PATTERN` (unanchored; `^` and `$` anchor it), else `ELSE` if given. When that name cannot be read, as when the first program of a pipeline has ended while the rest runs, `PATTERN` is matched against the name of the program the pane started, usually its shell, as `#{pane_current_command}` shows it. A pane whose process has not started yet, or that is dead, matches nothing. The name is the one the kernel keeps, cut to 15 bytes on Linux and 31 on macOS, so match a longer name by its start (`'^my-long-program'`). Each branch is a command line, so quote it: `if-pane-command '^n?vim$' 'send-keys C-h' 'select-pane -L'`. Agent policy is that of the branch that runs |
| `source-file [PATH]` | Reload the config. A key bound to it shows `Reloaded PATH`, PATH being the file that was read, or the error, on the client that pressed it. If no file was found it shows `PATH not found: using the defaults` instead, and that message stays until a key. If the file warns (see [Agent policy](#agent-policy), [The prefix](#the-prefix) and [Environment variables](#environment-variables)), the warnings follow, as `Reloaded PATH; warning: …`, and the message stays until a key, as a warning does (see [Messages](#messages)). From the command line each warning, and that no file was found, goes to stderr. If a later `source-file` replaces it before it finishes, it shows `superseded by a later source-file` |
| `kill-session [-t SESSION]` | Close `SESSION` (see [Targets](#targets)), or the current one, and every pane in it. Its clients are detached and show `[exited]` |
| `kill-window [-t WINDOW]` (`killw`) | Close `WINDOW`, or the current one, and every pane in it. If it was the current window, the one used before it takes over, or with none the one with the nearest lower index, else the highest. The session closes with its last window |
| `rename-session [-t SESSION] [NAME]` (`rename`) | Rename a session. The name follows `new -s`'s rules. A client's exit line names the session's name at the time it detaches, so after a rename it shows the new name. Without `NAME`, run from a key, it opens a prompt on that client: see [Window names and titles](#window-names-and-titles). From the command line `NAME` is required: `rename-session needs NAME`. Bound to `$` by default |
| `rename-window [-t WINDOW] [NAME]` (`renamew`) | Rename a window. The name follows a session name's rules: 1 to 64 bytes, with no control, bidirectional or zero-width character. Unlike a session name it may hold `:` and `.`, and two windows may share one. A name that breaks the rules is refused, not changed. Window names show in `list-windows`. Naming a window turns `automatic-rename` off for it for good, unless `allow-rename` is on and a program sends an empty `ESC k` name. Without `NAME`, run from a key, it opens a prompt on that client: see [Window names and titles](#window-names-and-titles). From the command line `NAME` is required: `rename-window needs NAME`. Bound to `,` by default |
| `set-option [-u] [-t SESSION] NAME [VALUE]` (`set`) | `NAME` is a [user option](#user-options) (`@NAME`) or `destroy-unattached`. Give `SESSION`, or the current one, a user option of its own, which formats read as `#{@NAME}` before the one of the config. `-u` takes it away again, and removing one that is not set is no error. No other option can be set: `set-option cannot set "status-left" (a user option is written @name)`. See [A session's own options](#a-sessions-own-options) |
| `kill-server` | Stop the server: every attached client is detached and shows `[server exited]`, and every pane's process is hung up. From the command line it needs no session, and exits 0 once the server has answered. A newer `flummux` whose protocol differs cannot reach an older server, so cannot stop it: see "Upgrading" in the [config guide](config-guide.md#the-basics) |
| `list-sessions [-F FORMAT]` (`ls`) | Print a line for each session, in name order. See [Formats](#formats) |
| `list-windows [-a] [-F FORMAT] [-t SESSION]` (`lsw`) | Print a line for each window of `SESSION`, or of the current session. `-a` lists every session's windows, and cannot be combined with `-t` |
| `list-panes [-a] [-s] [-F FORMAT] [-t WINDOW]` (`lsp`) | Print a line for each pane of `WINDOW`, or of the current window, in layout order. `-s` lists every pane of the window's session, `-a` every pane. `-a` cannot be combined with `-s` or `-t` |
| `has-session [-t SESSION]` (`has`) | Succeed if `SESSION`, or the current session, exists; else fail with `can't find session: SESSION`. Prints nothing |
| `capture-pane -p [-e] [-S START] [-E END] [-t PANE]` (`capturep`) | Print the text of lines of `PANE`, or of the active pane: see [Capturing a pane](#capturing-a-pane). `-p` is required: flummux cannot capture into a paste buffer yet |
| `switch-client -t SESSION \| -T TABLE` (`switchc`) | `-t` shows `SESSION` (see [Targets](#targets)) on the client instead of the session it shows, as choosing another session in `choose-tree` does; naming the session the client shows already still counts as attaching to it, which choosing it in `choose-tree` does not. From the command line it acts on the client "The command line" describes. `-T` looks up the client's next key in `TABLE`: `prefix`, `root` or a `[key-tables]` table, as described in [Key tables](#key-tables). One of the two is required, and they cannot be combined. Only `-T` is for keys only: it is refused from the command line. Unbound by default |
| `set-buffer [-aw] [-b NAME] DATA`, `set-buffer -n NEW [-b NAME]` (`setb`) | Write `DATA` to the paste buffer `NAME`, or to a new automatic buffer: see [Paste buffers and the clipboard](#paste-buffers-and-the-clipboard). `-a` appends instead, without `-b` to the newest automatic buffer. `-w` also sends the buffer's text to the host terminal's clipboard. Empty `DATA` changes nothing. `set-buffer -n NEW [-b NAME]` renames `NAME`, or the newest automatic buffer, to `NEW`, replacing any buffer already called `NEW`; `-n` cannot be combined with `DATA`, `-a` or `-w` |
| `delete-buffer [-b NAME]` (`deleteb`) | Delete the paste buffer `NAME`, or the newest automatic buffer |
| `list-buffers` (`lsb`) | Print a line for each paste buffer, newest first: `NAME: SIZE bytes: "SAMPLE"`, where `SAMPLE` is its first 50 characters, escaped as a listing's values are (see [Formats](#formats)). `-F` is not supported yet |
| `list-agent-activity [-d] [-a AGENT]` | Print a line for each thing agents did, oldest first: see [What agents did](#what-agents-did). `-a` prints only the agent with the id `AGENT`, `-d` only what was denied or refused |
| `copy-mode [-eu] [-t PANE]` | Put `PANE`, or the active pane, in copy mode: see [Copy mode](#copy-mode). On a pane already in copy mode it keeps its cursor, its selection and whether it ends at the bottom; `-u` then moves a page up. With `-e`, a copy mode it starts ends when scrolling down brings the view back to the bottom |
| `paste-buffer [-dprS] [-b NAME] [-s SEP] [-t PANE]` (`pasteb`) | Type the paste buffer `NAME`, or the newest automatic buffer, into `PANE` or the active pane, each linefeed as a carriage return. `-s` types each linefeed as `SEP` instead, and `-r` as a linefeed; the two cannot be combined. Other C0 control characters and DEL are typed as visible text, such as `^[` for an escape, but for tab, carriage return, bell and backspace; `-S` types them all as they are. `-p` makes it a bracketed paste when the pane's program asked for one. `-d` deletes the buffer once its text is queued for the pane, as typing is, so the text is lost if the pane closes before its program reads it. With no buffer and no `-b`, it does nothing. A dead pane (see `remain-on-exit`), or one whose `respawn-pane -k` is still waiting for its old program to end, refuses the paste as it refuses typing, and `-d` then keeps the buffer |
| `choose-tree [-s\|-w\|-A] [-Z] [-N] [-F FORMAT] [TEMPLATE]` | Open a tree of every session, its windows and their panes, in `list-panes -a` order, over the whole screen of the client but the status bar's row, which stays in sight. Each line is a shortcut label, tree glyphs (ASCII under `pane-border-lines = "simple"`), `+ ` for a folded item or `- ` for an unfolded one, the item's name (session name, window index, pane index), `: ` and `FORMAT` expanded against the line's own session, window or pane; a variable the line cannot answer expands to nothing, and a line whose format fails shows the error. `FORMAT` defaults to `#{?pane_format,#{pane_current_command}#{?pane_active,*,}#{?pane_title, "#{pane_title}",},#{?window_format,#{window_name}#{window_flags},#{session_windows} windows#{?session_attached, (attached),}}}`, so lines read `work: 3 windows (attached)`, `1: vim*` and `0: zsh*`. Under the list, below a divider with the name of the selected item, is a preview of that item, which follows the selection: a pane's screen, a window's panes side by side, each labelled `INDEX:TITLE` (`INDEX` alone without a title), or a session's windows side by side, each labelled `INDEX:NAME` and showing its active pane. The labels of the active pane and window are in `display-panes-active-colour`, the others in `display-panes-colour`. A screen is cut to its space, never scaled, around the pane's cursor, which is shown in reverse; a pane in copy mode shows its live screen. Panes and windows that would get fewer than 24 columns each do not all show: `<` or `>` at an edge says that there are more on that side. The preview takes about a third of the rows, or half under a short list. `-N` starts without it, and `-N` twice (`-NN`) with a larger one, about three quarters of the rows. While the tree is smaller than 40 columns or 21 rows, not counting the bar's row, there is no preview and the list has every row; once the tree is large enough again, the preview is back as it was, unless it was off. Looking changes nothing: no pane is resized or selected, and no window's flags are cleared. `-s` starts with every session folded, `-w` with every window folded; with neither, everything is unfolded. The tree opens on the client's active pane, or on the nearest line that shows it, and follows sessions, windows and panes as they change: a line is drawn again whenever what `list-sessions`, `list-windows` or `list-panes` would print for it changes, except `pane_current_command` and `pane_current_path`, which are read only when the tree is drawn again for another reason. Output of a pane in the preview is such a reason, output of any other pane is not. Keys, typed without the prefix: Up, `k`, `C-p` and Down, `j`, `C-n` move one line, wrapping at the ends; PageUp and PageDown move by the rows of the list; Home or `g` and End or `G` go to the first and last line; Right, `l` or `+` unfolds; Left, `h` or `-` folds, or moves to the parent; `M-+` unfolds everything and `M--` folds to the sessions; Enter chooses; `0` to `9` and `M-a` to `M-z` choose the line labelled with them, and do nothing while that line is scrolled out of the list; `v` changes the preview, from none to the larger one, then the normal one, then none, and does nothing while the tree is too small for one; `<` and `>` scroll the panes or windows in the preview by one when they do not all fit; `q`, Escape and `C-g` close the tree. Every other key typed without the prefix, a `[root-bindings]` key included, does nothing, and a paste is swallowed. For half a second after a prompt or an agent's question over the tree goes, none of these keys does anything. With [`mouse = true`](#mouse) the wheel moves the selection one line, stopping at the ends, and a left click selects the line under it; neither ever chooses. The wheel does so over the preview too, and a click there does nothing. No other mouse event does anything in the tree, and none reaches a pane. The prefix and key tables work as anywhere: `C-b d` detaches. Choosing closes the tree. Without `TEMPLATE` it takes the client to the item: its session, then its window, then its pane. With one, the first `%%` and every `%1` in `TEMPLATE` become the item's id (`$N`, `@N` or `%N`), and the command line runs as if the client had typed it: `choose-tree "kill-pane -t '%%'"`. `TEMPLATE` is checked when it is parsed, and must not be a read, rename without a name or open `choose-tree` with a template of its own. In a key binding, its command, with each kind of id in place, is also checked as a binding's command is: a relative `source-file` path, a `switch-client -T` to an undeclared table and `send-prefix -2` without `prefix2` are errors when the config loads. A failure shows as a [message](#messages), drawn over the tree. `-Z` is accepted and does nothing, so tmux's `choose-tree -Zs` works. A screen smaller than 12 columns or 3 rows, not counting the bar's row, closes the tree with `the screen is too small for choose-tree`. A tree opened while the client already has eight prompts, shown and waiting, closes with `too many boxes are waiting for choose-tree`. From the command line it shows on the client used most recently of those attached to the current session (see "The command line"), and `-F` prints nothing. With `-A` it lists only the panes with an agent, flat, one line each: first those `waiting`, then `finished`, `working`, `idle` and `unknown` (see `pane_agent_state`), and within a state the one that has been in it longest. A line is only its shortcut label and `FORMAT`, which defaults to `#{p8:pane_agent_state} #{p-6;t/r:pane_agent_since}  #{p12:pane_agent}  #{session_name}:#{window_index}.#{pane_index}`, so it reads `(0) waiting      4m  claude        work:2.1`. The list follows the agents while it is open, and the selection stays on its pane when lines move; how long a state has lasted is as of the last time the list was drawn: it has no timer of its own, but is drawn again whenever the status bar changes, as the clock in the default `status-right` does each minute. Keys and clicks act on the list as it was last drawn, so on the line you saw; choosing a pane that has closed since says `can't find pane: %N`. When the selected line goes, the line now in its place is selected, and no key does anything to the list for half a second. The list opens on the client's active pane if an agent runs there, else on the first line. With no agent in any pane it does not open and says `no agent is running in a pane`; a list whose last agent leaves stays open and says the same. `a` in the list shows, in its place, what the agents of the selected line's pane did, newest first (see [What agents did](#what-agents-did)). There Up, `k`, `C-p` and Down, `j`, `C-n` scroll one line, stopping at the ends; PageUp and PageDown scroll by the rows on screen; Home or `g` goes to the newest entry and End or `G` to the oldest; `d` switches between everything and only what was denied or refused; `q`, Escape and `C-g` go back to the list, with the same line selected. No other key does anything there, Enter and the shortcuts included: it is for reading. New entries appear by themselves while the newest one is on the first row; once you have scrolled down, what you are reading stays where it is. It stays open when the agent leaves or the pane closes. An agent that was not started in a pane is not listed. `-A` cannot be combined with `-s` or `-w`; everything else is as in the tree. Bound to `s` (`-s`) and `w` (`-w`) by default |

None of the five from `kill-session` to `kill-server` has a key by default;
bind them with `[bindings]`. The five from `list-sessions` to
`capture-pane` are reads, and so are `display-message -p`, `list-buffers` and
`list-agent-activity`.
They answer to the command line (all print but `has-session`, which answers by
its exit status), so they are for `flummux <command line>` only: a key bound
to one, in either
branch of an `if-pane-command` too, is an error and the config does not load
(see "The command line").

A new pane starts in its session's directory: the one `flummux new` was run in,
or the one an agent gave. A respawned pane starts in the same directory as
before, or in the one `-c` or an agent's `cwd` last named for it. If that
directory cannot be used any more, because it was deleted for example, the pane
starts in your home directory (the server's `$HOME`), or in `/` if that cannot
be used either, as in tmux. The session and the pane still remember their own
directory and use it again once it is back. A directory named for one start
(`new-window -c`, `split-window -c`, `respawn-pane -c`, an agent's `cwd`) is
different: if it cannot be used, the
start fails with an error that names it, where tmux would start in the home
directory. `PWD` in a pane is the directory it really started in.

`-c DIR` of `new-window`, `split-window` and `respawn-pane` is a
[format](#formats), expanded when the command runs: `-c "#{pane_current_path}"`
starts in the directory the pane is in now. It is expanded against the pane that
is split or respawned, and for `new-window` against the active pane, with `-t`
that of the session the window opens in; tmux uses the active pane for all
three. The result must be an absolute path, since the
server does not know the directory you typed the command in. If it is empty, as
when the pane's directory cannot be read, the command starts where it would
without `-c`. Values are used as they are, without the escapes a listing prints.
A `#` in a path is written `##`, and in the config a `$` before a name `$$`.
A bad format, such as `/a#b`, is an error when the command line is read, and so
is a relative path with nothing in it to expand, such as `src` or `~/src`: in a
binding, either is a config error.

tmux's short names work too: `splitw`, `neww`, `selectw`, `selectp`, `resizep`,
`selectl`, `nextl`, `prevl`, `swapp`, `rotatew`,
`source`, `killp`, `killw`, `rename`, `renamew`, `breakp`, `display`, `last`,
`lastp`, `next`, `prev`, `detach`, `ls`, `lsw`, `lsp`, `has`, `capturep`,
`switchc`, `setb`, `deleteb`, `lsb`, `pasteb`, `joinp`, `movep`, `respawnp`,
`displayp` and `set`.

Errors read like tmux's: `unknown command: split-windw`, `unknown flag -x for
split-window`.

When a bound key's command fails (`select-window -t 9` with no window 9,
`last-pane` with no last pane, a split of a pane too small to split,
including the branch an `if-pane-command` runs), the error shows as a
[message](#messages) on the client that pressed the key, as `[options.message]`
says. Other clients attached to the session see nothing.
A command line run as `flummux ...` prints its error instead (see "The command
line").

### Copy mode

Copy mode shows a frozen copy of a pane's history and screen, moves a cursor
and a selection over it, and copies text into a paste buffer. It is a state of
the pane, as in tmux: every client showing the pane sees it, and any of them
can end it. `copy-mode` (`prefix [`) enters it, and `copy-mode -u`
(`prefix PageUp`) enters it a page up.

- **The copy.** Entering takes a copy of the history and the screen as they
  stand. Output that arrives meanwhile goes to the pane as usual and shows when
  copy mode ends, so the selection stays on its text whatever the pane prints,
  scrolls out of its history or clears. On the alternate screen the copy holds
  the screen alone. The pane's top-right corner shows `[offset/total]` all the
  while. A pane whose view the wheel or `scroll-pane` had scrolled back enters
  at that same place.
- **Resizing.** A resize keeps the copy's width: lines wider than the pane are
  cut on show and narrower ones padded, and the cursor, the selection and the
  text a copy gives do not change.
- **Keys.** While the client's active pane is in copy mode, keys typed without
  the prefix are looked up in `copy-mode`, or in `copy-mode-vi` under
  `mode-keys = "vi"`, instead of the root table; see [Key tables](#key-tables).
- **The mouse.** The wheel, clicks and drags act on copy mode only with
  [`mouse = true`](#mouse); the default is `false`.
  The wheel over a pane in copy mode scrolls the copy, also on
  the alternate screen and when the program asked for the mouse. No mouse
  report reaches the program, and a click still selects the pane. A left drag
  selects, or adjusts the selection it begins on, and its release copies and
  leaves copy mode. A double or triple click selects a word or a line, as
  outside copy mode. Both work also when the program asked for the mouse (see
  [mouse](#mouse)). The one exception: a program
  that heard a press before its pane entered copy mode hears that press's
  release, unless the pane was hidden or respawned meanwhile (see
  [mouse](#mouse)).
- **Selecting.** `begin-selection` sets an anchor at the cursor, and the
  selection runs from it to the cursor: under vi keys it holds the cell under
  the cursor, under emacs keys it stops before it, as in tmux.
  `select-line` selects whole lines, a wrapped line counting as one, and
  `rectangle-toggle` makes the selection the rectangle between the anchor and
  the cursor; that setting lasts until copy mode ends, or until `select-line`,
  `select-word`, a double or a triple click turns it off. As in tmux, selected
  lines are highlighted across the pane on every row but the last, and on the
  last to the end of its text, one cell further under vi keys or when it is
  blank. With the rectangle setting on they are highlighted as a rectangle, on
  every row to the cell after the last row's text; unlike in tmux, a copy still
  takes the lines whole. Under emacs keys a
  rectangle leaves out the cursor's column only when the cursor is to the right
  of the anchor, as in tmux, so one made leftward keeps the column it began in.
  While a rectangle is selected the cursor can go past the end of a line's
  text, as far as the right edge, and can be on the right half of a wide
  character, so neither a short line nor a wide character narrows it, and
  `end-of-line` goes to that edge; when the rectangle ends the cursor goes back
  to the text, and to the character's left half. As in tmux, a wide character is
  in a rectangle when its left half is. Unlike in tmux, `copy-end-of-line` with
  the cursor on a right half copies that character too.
  `other-end` swaps the anchor and the cursor.
- **Copying.** A copy makes a new automatic paste buffer, the one `prefix ]`
  pastes next, and sends it to the host clipboard of the client that typed the
  key (from the command line, the client `display-message` with the same `-t`
  would show on),
  unless `set-clipboard = "off"`. Rows joined by wrapping are joined without a
  newline, blanks past the end of a line are left out, and a wide character is
  written once, as itself even where a pane one column wide shows `?`.
  As in tmux, a line selection ends with a newline under vi keys
  and without one under emacs keys, so a command copied by a triple click does
  not run when it is pasted; a blank line alone then copies nothing.
  Under vi keys a selection by character that ends past its line's text, such
  as one that ends on a blank line, or selected lines whose start was dragged,
  ends with a newline too, as in tmux, unless that newline is all it would
  copy. A
  rectangle's rows are joined by newlines, with none at the end. With no
  selection, the copies named for one (`copy-selection`, `append-selection`
  and their variants) take the search match at the cursor, as in tmux: the one
  drawn in `copy-mode-current-match-style`, or else the one that ends just
  before the cursor. With no such match they make no buffer. The matches
  stay highlighted, and so can be copied, until copy mode ends; tmux drops both
  after a copy that clears the selection and, under emacs keys, once the cursor
  moves. A match partly off the view is copied whole; tmux copies only the part
  on the view, or nothing. More than a buffer's 1 MiB is refused
  (`buffer too large`), and copy mode stays on.
- **Searching.** `/` and `?` under vi keys (`C-s` and `C-r` under emacs
  keys) open a prompt, `Search down` or `Search up`, that takes the text to
  look for; Enter searches, Escape cancels, and typing searches nothing until
  Enter. The text is plain: no character is special (`a.c` does not match
  `abc`). A text with no uppercase letter ignores case (`beta` finds `Beta`);
  one with an uppercase letter matches case exactly. The cursor moves to the
  start of the next match after it (`/`) or the last one before it (`?`),
  and the view moves only when the match is off screen. A match that starts
  in the blanks at the end of a wrapped row puts the cursor as far right as
  it may rest on that row; until the cursor moves, that match is the one at
  the cursor and the next search starts from it. A match can cross
  rows joined by wrapping, never a line end, and finds the text a copy of the
  same cells would give. With `wrap-search = true` (the default) a search
  that reaches one end goes on from the other. `n` repeats the last search the
  way it went and `N` the other way; the last search belongs to the pane and
  is kept after copy mode ends, so `n` in a later copy mode repeats it. An
  agent may repeat only a search it typed itself: a repeat of anyone else's
  fails with `no search to repeat`, as if there were none. Nor does an agent's
  `copy-selection`, `append-selection` or variant of these take, with no
  selection, the match of such a search: it makes no buffer. Every
  match on show is drawn in `copy-mode-match-style`, the one at the cursor in
  `copy-mode-current-match-style`, until copy mode ends. A search that finds
  nothing fails with the message `no match for "TEXT"` and moves
  nothing. One search stops once it has read 2 MiB of the copy's text, so a
  key never holds the server up for long; past that it stops with
  `search for "TEXT" stopped part way: search again to go on`, and `n` goes
  on from where it stopped, unless the cursor moved since (`other-end`
  included); a search that had already gone past the end finds nothing more
  once `wrap-search` is off.
- **Ending.** `cancel` and the `…-and-cancel` copies end copy mode, and so do
  the pane closing and `respawn-pane` starting a new program in it. Typing (`send-keys` without `-X`, `paste-buffer`, a paste
  from your terminal) reaches the program and leaves copy mode on.

`send-keys -X [-N COUNT] [-t PANE] NAME` runs the copy-mode command `NAME` on
`PANE`, or the active pane, or fails with `pane %N is not in copy mode`. `-N`,
from 1 to 65535, repeats a movement; a selection or copy ignores it. The names
are tmux's:

- moving: `cursor-left`, `cursor-right`, `cursor-up`, `cursor-down`,
  `start-of-line`, `end-of-line`, `back-to-indentation`, `next-word`,
  `next-word-end`, `previous-word`, `next-space`, `next-space-end`,
  `previous-space`, `top-line`, `middle-line`, `bottom-line`, `scroll-up`,
  `scroll-down`, `page-up`, `page-down`, `halfpage-up`, `halfpage-down`,
  `history-top`, `history-bottom`. `top-line`, `middle-line` and
  `bottom-line` go to the first column of the view's top, middle and bottom
  row. `start-of-line` and `end-of-line` cross wrapped rows, and words are
  runs of characters that are not blank, split where `word-separators` say.
  Under vi keys, `next-word-end` and `next-space-end` at the end of a line's
  last word go on to the next line, as in vi; in tmux they stay there;
- selecting: `begin-selection`, `clear-selection`, `select-line`,
  `select-word`, `rectangle-toggle`, `rectangle-on`, `rectangle-off`,
  `other-end`, `cancel`;
- copying: `copy-selection` (clears the selection), `copy-selection-no-clear`,
  `copy-selection-and-cancel`, `append-selection` (to the newest automatic
  buffer), `append-selection-and-cancel`, `copy-end-of-line` (from the cursor,
  no newline), `copy-end-of-line-and-cancel`, `copy-line` (the cursor's line,
  no newline; under vi keys, as in tmux, a line whose last row is blank keeps
  it, and so does any line while the rectangle setting is on) and
  `copy-line-and-cancel`. The `copy-pipe` names are
  accepted for the matching copy, without a command: `copy-pipe`,
  `copy-pipe-no-clear`, `copy-pipe-and-cancel`, `copy-pipe-end-of-line`,
  `copy-pipe-end-of-line-and-cancel`, `copy-pipe-line` and
  `copy-pipe-line-and-cancel`. A command after one is an error (`invalid
  argument "pbcopy" for send-keys`): the host clipboard is reached through
  `set-clipboard` instead;
- searching: `search-forward [PATTERN]` and `search-backward [PATTERN]`
  (also spelled `search-forward-text` and `search-backward-text`),
  `search-again` and `search-reverse`. `PATTERN` is 1 to 256 bytes of plain
  text with no control character. Without it, from a key, the search prompt
  asks for it; from the command line or a `choose-tree` template that is an
  error (`send-keys needs PATTERN`). `-N` repeats a search, each from the
  match before. The repeats share one search's 2 MiB: when it runs out after
  at least one match, the search succeeds at the last match it reached,
  short of the count.

The built-in tables bind these keys, each to `send-keys -X` and the command:

| Command | `copy-mode` keys | `copy-mode-vi` keys |
|---|---|---|
| `begin-selection` | `C-Space` | `Space` |
| `cancel` | `Escape`, `q`, `C-c` | `q`, `C-c` |
| `clear-selection` | `C-g` | `Escape` |
| `copy-selection-and-cancel` | `M-w`, `C-w` | `Enter`, `C-j` |
| `copy-end-of-line-and-cancel` | `C-k` | `D` |
| `append-selection-and-cancel` | | `A` |
| `cursor-left` | `Left`, `C-b` | `h`, `Left`, `BSpace` |
| `cursor-right` | `Right`, `C-f` | `l`, `Right` |
| `cursor-up` | `Up`, `C-p` | `k`, `Up` |
| `cursor-down` | `Down`, `C-n` | `j`, `Down` |
| `start-of-line` | `C-a`, `Home` | `0`, `Home` |
| `end-of-line` | `C-e`, `End` | `$`, `End` |
| `back-to-indentation` | `M-m` | `^` |
| `next-word` | | `w` |
| `next-word-end` | `M-f` | `e` |
| `previous-word` | `M-b` | `b` |
| `next-space` | | `W` |
| `next-space-end` | | `E` |
| `previous-space` | | `B` |
| `top-line` | `M-R` | `H` |
| `middle-line` | `M-r` | `M` |
| `bottom-line` | | `L` |
| `scroll-up` | `C-Up` | `C-y`, `C-Up`, `K` |
| `scroll-down` | `C-Down` | `C-e`, `C-Down`, `J` |
| `page-up` | `M-v`, `PPage` | `C-b`, `PPage` |
| `page-down` | `C-v`, `NPage`, `Space` | `C-f`, `NPage` |
| `halfpage-up` | `M-Up` | `C-u` |
| `halfpage-down` | `M-Down` | `C-d` |
| `history-top` | `M-<` | `g` |
| `history-bottom` | `M->` | `G` |
| `select-line` | | `V` |
| `rectangle-toggle` | `R` | `v`, `C-v` |
| `other-end` | | `o` |
| `search-forward` | `C-s` | `/` |
| `search-backward` | `C-r` | `?` |
| `search-again` | `n` | `n` |
| `search-reverse` | `N` | `N` |

As in tmux, the prefix key always wins, so with the default prefix `C-b`
(emacs `cursor-left`, vi `page-up`) is reached only after the prefix is
changed.

Copy mode has no jumps or marks yet: see
[Not supported yet](#not-supported-yet). A pane in copy mode holds its copy as
well as its live history, so it can take up to twice its history's memory
while output streams in.

### Targets

`-t` names a session, a window or a pane, from where the command runs. For a
key, that is the pane of the client that pressed it. For `flummux <command
line>`, it is the pane `$FLUMMUX_PANE` names, else the session you created or
attached to last.

| Target | Names |
|---|---|
| `$N` | The session with id `N` |
| `NAME`, `=NAME` | The session called `NAME`. Write `=NAME` for a name that starts with `$` or `=` |
| `@N` | The window with id `N` |
| `SESSION:INDEX` | The window at index `INDEX` of the session `SESSION` names. `SESSION:=INDEX` is the same |
| `:INDEX` | The window at index `INDEX` of the current session |
| `SESSION:` | The active window of `SESSION` (`:` alone: of the current session) |
| `%N` | The pane with id `N` |

A pane target may also be any window target, for that window's active pane. A
window target may also be any session target, for that session's active window.
In a window target, write `=NAME` for a name that starts with `@`, and in a
pane target for a name that starts with `@` or `%`: there, `@w` and `%w` are
ids, and an error. (In a window target, `%w` is only a session name.) A bare
number (`3`, `=3`) in a window or pane target is first a window index of the
current session, then a session name. So `select-window -t 3` selects window 3,
though sessions are named `0`, `1`, `2` by default. `flummux attach -t` takes a
session target only.

`new-window -t` takes a window target too, but as the place for a new window
rather than a window that exists. `SESSION` and `SESSION:` mean the lowest free
index of that session. `INDEX`, `:INDEX` and `SESSION:INDEX` mean that index,
which must be free: if a window has it, the command fails with `create window
failed: index 3 in use`. A bare number is always an index of the current
session here, never a session's name.

Differences from tmux:

- Names match exactly. There is no prefix or pattern matching.
- Windows are not found by name.
- There are no pane indexes (`.1`) and no special tokens (`{last}`, `!`,
  `+`, `-`).
- `%N` is not a window target (there, `%N` is a session name).
- A target is at most 128 bytes.

### Formats

A format is text with variables in it, in the language of tmux's formats. It
is used in these places:

- `-F FORMAT` sets the line `list-sessions`, `list-windows` and `list-panes`
  print for each row; each row's line ends with a newline.
- `display-message TEXT` shows `TEXT` as a format of a pane, and
  `display-message -p` prints it.
- `choose-tree -F FORMAT` sets the text after each line's name in the
  tree, expanded against that line's session, window or pane. With `-A` it is
  the whole text after the line's shortcut label.
- `-c DIR` of `new-window`, `split-window` and `respawn-pane` names the
  directory to start in.
- `flummux new -P -F FORMAT` prints the session, as a format of its pane: the
  first one of a new session, the active one of a session `-A` found.
- The five format options of the [status bar](#status-bar) are [status
  formats](#status-formats), which add time conversions and commands.

`#{name}` is the row's value of the variable `name`. The rest is printed as it
is. So `flummux list-panes -F '#{pane_id} #{pane_current_command}'` prints
lines such as `%3 vim`, and `flummux display -p '#S:#I.#P'` prints where the
active pane is, such as `work:1.0`.

| Variable | Value |
|---|---|
| `session_name` | The session's name |
| `session_id` | The session's id, `$N` |
| `session_windows` | How many windows the session has |
| `session_attached` | How many clients are attached to the session |
| `session_activity` | When the session was last used, in whole seconds since the Unix epoch: when a client last attached or moved to it, or last sent input while attached to it (a key, a paste, a mouse or a focus report); the time it was created if nobody has used it. `switch-client -t` counts even when the client shows the session already. While a prompt or an agent's question has the keys, only the mouse counts, not what is typed into it. Listing the session, output from its panes and a command from a shell or an agent that moves no client to it do not change it. Sessions used within the same second have the same value, as the two that a key switches between do |
| `session_format` | `1` on a session's row (a `list-sessions` line, a session line of `choose-tree`), else `0` |
| `window_format` | `1` on a window's row, else `0` |
| `pane_format` | `1` on a pane's row, else `0` |
| `window_index` | The window's index in its session |
| `window_id` | The window's id, `@N` |
| `window_name` | The window's name: the program its first pane started (`unnamed` if that has no name), then, while `automatic-rename` is on, its active pane's foreground command (made visible, at most 32 characters), until `rename-window` or a program's `ESC k` names it |
| `window_active` | `1` for the session's active window, else `0` |
| `window_flags` | `*` for the active window, else `-` for the session's last window, then `^` if the window is flagged for a highlight (see `window_highlight_flag`), then `Z` if a pane is zoomed |
| `window_panes` | How many panes the window has |
| `window_width`, `window_height` | The window's size in cells |
| `window_zoomed_flag` | `1` if a pane of the window is zoomed, else `0` |
| `window_highlight_flag` | `1` if `highlight-pane` highlighted one of the window's panes while the pane was not on show, and no client has shown the pane since (see `highlight-pane`); else `0`. For the active window it is `1` only for a pane behind the zoomed one. The default `window-status-format` and `window-status-current-format` draw such a window's entry in reverse |
| `window_agent_state` | The most urgent `pane_agent_state` among the window's panes, in the order `waiting`, `finished`, `working`, `idle`, `unknown`; empty if no agent runs in any of them |
| `pane_id` | The pane's id, `%N` |
| `pane_index` | The pane's place in its window's layout order, from `pane-base-index` |
| `pane_active` | `1` for the window's active pane, else `0` |
| `pane_width`, `pane_height` | The pane's size in cells |
| `pane_current_command` | The name of the pane's foreground process, as the kernel keeps it (see `if-pane-command`). When that cannot be read, because the process was the first program of a pipeline and has ended while the rest runs, as in `git log \| less`, or on macOS because it belongs to another user, as under `sudo`, it is the name of the program the pane started, usually its shell. Empty when neither can be read, as in a dead pane |
| `pane_current_path` | The directory the pane's foreground process is in now, with symbolic links resolved; it follows a `cd`. When that cannot be read, because the process belongs to another user, as under `sudo`, or was the first program of a pipeline and has ended while the rest runs, as in `git log \| less`, it is the directory of the program the pane started, usually its shell. Empty when neither can be read, as in a dead pane. A deleted directory shows its old path, on Linux with ` (deleted)` after it |
| `pane_pid` | The process id of the pane's program; empty before it starts |
| `pane_title` | The title the pane's program last set (OSC 0 or 2), at most 1,024 bytes; empty until it sets one |
| `history_size` | How many lines of history the pane holds: how far back `capture-pane -S` reaches |
| `pane_dead` | `1` for a dead pane (see `remain-on-exit`), else `0` |
| `pane_dead_status` | The exit status of a dead pane's program; empty otherwise |
| `pane_dead_signal` | The signal that killed a dead pane's program; empty otherwise |
| `pane_agent` | The name of the agent that runs in the pane, as its MCP client gives it, made visible and cut to 32 characters; with several there, that of the one connected longest. Empty if no agent runs there, or if it gave no name (`pane_agent_state` tells the two apart). This is not the agent that created the pane, which an agent's `list-panes` names |
| `pane_agent_state` | What that agent is doing: `waiting`, `working`, `finished`, `idle` or `unknown` (see [What an agent is doing](mcp.md#what-an-agent-is-doing)); empty if no agent runs in the pane. It is only what the agent claims |
| `pane_agent_since` | When that state began, in whole seconds since the Unix epoch; empty if no agent runs in the pane |
| `host` | The name of the host the server runs on, as `uname -n` prints it |
| `host_short` | `host` up to its first `.` |

Nine variables have tmux's one-letter aliases:

| Alias | Variable |
|---|---|
| `#D` | `pane_id` |
| `#F` | `window_flags` |
| `#I` | `window_index` |
| `#P` | `pane_index` |
| `#S` | `session_name` |
| `#T` | `pane_title` |
| `#W` | `window_name` |
| `#H` | `host` |
| `#h` | `host_short` |

Every listing has the session variables. `list-windows` and `list-panes` also
have the window variables, and only `list-panes` and `display-message` have the
pane variables. A variable a listing does not have, or its alias, is an error:
`list-sessions -F '#{pane_id}'` fails with `format variable pane_id is not
available in list-sessions`.

**Escapes.** `##` is a `#`, `#,` a `,` and `#}` a `}`, anywhere in a format.
Any other `#x` is an error, `unknown format sequence #x: write ## for a #`, and
so is a format that ends in a lone `#`. A `}` or `,` outside a `#{…}` is
printed as it is.

**Conditionals.** `#{?C,A,B}` is `A` when `C` is true, else `B`, and
`#{?C,A}` is `A` or nothing. `#{?C1,A1,C2,A2,…,D}` tries each pair in turn,
then gives `D`, or nothing when there is no unpaired last value. `C` is a
variable's name, a user option's `@name`, or a format that holds a `#`, which
is expanded and then judged. A value is true unless it is empty or `0`. Only
the branch chosen is expanded. A comma inside a nested `#{…}` does not split
the arguments, and `#,` is a comma inside one: `#{?pane_active,yes#, active,no}`
gives `yes, active` or `no`. A comma in a `#[STYLE]` does split them, so inside
a conditional separate a style's words with spaces:
`#{?pane_active,#[fg=red bold]*,}`. `#{?window_zoomed_flag,(zoomed),}` shows
`(zoomed)` in a zoomed window.

**Comparisons and logic.** `#{==:A,B}`, `#{!=:A,B}`, `#{<:A,B}`,
`#{>:A,B}`, `#{<=:A,B}` and `#{>=:A,B}` expand both sides as formats and
compare their text, byte by byte, giving `1` or `0`: `#{==:#S,work}`.
`#{||:A,B,…}` gives `1` when any of its formats is true and `#{&&:A,B,…}`
when all are, else `0`; each expands its formats left to right and stops once
the answer is known. `#{!:A}` is `1` when `A` is false, else `0`, and
`#{!!:A}` is `1` when `A` is true, else `0`.

**Styles.** `#[STYLE]` sets the colours and attributes of the text after it,
with the words of [Styles](#styles): `#[fg=red,bold]`, `#[noreverse]`,
`#[default]`. A `#` in a format starts a sequence, so a `#rrggbb` colour is
written `##rrggbb` there, `#[fg=##89b4fa]`, or comes from a user option,
`#[fg=#{@accent}]`. In a [message](#messages), `#[default]` returns to the message's
own style: the terminal's default colours in a box, reverse video on a line,
which `#[none]` or `#[noreverse]` leaves. Text output (the
listings and `display-message -p`) prints a style back as `#[STYLE]`, as
`tmux display -p` does, so a script can pass it on: each `#` is doubled and
whitespace between words is written as a space, so `#[fg=##89b4fa]` prints as
written and the output reads back as the same style; tmux prints the `#` once. A style is checked when the
format is read, `invalid style in format: unknown style "blod"`, unless it holds
something to expand, as `#[fg=#{@accent}]` and, in the config, `#[fg=$COLOUR]`
do: then it is checked once it is expanded,
`invalid style #[fg=nope]: unknown colour "nope"`. Such a style can hold a
user option, an [environment variable](#environment-variables) of the config, a
number (`#[fg=colour#{pane_index}]`) and a conditional that
chooses between words of the format, `#[fg=#{?pane_active,red,blue}]`, but no
`#{…}` variable whose value is text, which could come from a program:
`#[fg=#{pane_title}]` fails with `#{pane_title} is text, which a style cannot
hold`. A `#[` with
no `]` is `unclosed #[ in format`.

**User options.** `#{@name}` is the value of the user option `name` (see
[`[user-options]`](#user-options)), or nothing if there is none. A session can
have a value of its own, which comes first: see
[A session's own options](#a-sessions-own-options).
`#{E:@name}` expands that value as a format, in the place of the format that
names it: nothing if there is none, and the error `user option @name is not a
format: REASON` if its value does not read as one. Inside `E:`, a variable the
row does not have is empty: `list-sessions -F '#{E:@where}'` leaves the pane
variables of `where` out. `E:` nests at most 8 deep, so an option that expands
itself fails with `E: expansions nested more than 8 deep` instead of looping.
`E:` expands only a value from the config: where the session has its own, `E:`
inserts that one as text, as `#{@name}` does.

**Cutting and padding.** `#{=N:NAME}` is the first `N` cells of the value of
`NAME`, a variable's full name or a user option's `@name`, and `#{=-N:NAME}`
its last `N` cells; a wide character that would cross the limit is left out,
and an emoji made of several characters counts as one. The exception is an
emoji whose parts are joined by a zero-width joiner, such as a family: its
parts are counted and cut one by one, and each joiner is one cell.
`#{pN:NAME}` pads the value with spaces on the right to at least `N` cells, and
`#{p-N:NAME}` on the left, as tmux 3.8 does. `N` is 1 to 65535, else `a width
is 1 to 65535: #{=0:pane_title}`. `#{=21:pane_title}` keeps a long title from
crowding the status bar.

**How long ago.** `#{t/r:NAME}` is how long ago the time in `NAME` was, a
variable's full name or a user option's `@name` that holds seconds since the
Unix epoch, such as `pane_agent_since` or `session_activity`. It is written in
its two largest units, as tmux does: `4m`, `1h1m`, `2d3h`. A value that is
empty, `0`, no number or a time to come gives nothing. In the status bar it
moves on when the bar is expanded, so at each `status-interval`.

**Replacing.** `#{s/PATTERN/REPLACEMENT/:NAME}` is the value of `NAME` with
every match of the regular expression `PATTERN` replaced, and
`#{s/PATTERN/REPLACEMENT/i:NAME}` ignores case. In the replacement `\1` to `\9`
are what the pattern's groups matched, nothing for a group that took no part,
`\0` is the whole match and `\\` is a `\`. This shows the end of the pane's
directory, with `~` for the home directory:

```toml
[options]
status-right = '#{=-40;s!^$HOME(/|$)!~\1!:pane_current_path} '
```

- **Quoting.** In a TOML string in double quotes a `\1` is written `\\1`; in one
  in single quotes, as above, it is written as it is.
- **The delimiter** is the character after the `s`: any ASCII punctuation but
  `-`, `:`, `;`, `#` and `}`, nor `$` in the config, nor `%` in a [status
  format](#status-formats). It cannot appear in the pattern or the replacement,
  so the example uses `!`, since its pattern holds a `/` and a `|`. The last one
  may be left out when no `i` follows: `#{s/a/b:NAME}`.
- **Both texts are fixed.** They cannot hold a `#{…}`, a `#(…)`, an alias such as
  `#S` or a time conversion: `an s takes fixed text only, with ## for a # and, in
  a status format, %% for a %: #{session_name}`. Only `$NAME` is read in the
  config, as literal text: see [Environment variables](#environment-variables).
- **Escapes.** A `}` is written `#}` and a `#` is written `##`, so a repetition is
  `#{s/o{2#}/0/:window_name}`. A comma needs no escape, inside a conditional
  either, though `#,` is one too. In the pattern a `:` and a `;` are written as
  they are, as in `[[:alpha:]]`; in the replacement a `:` is written `#:`, and a
  `;` cannot be written. In a status format a `%` is written `%%`.
- **Chains.** A `;` joins modifiers, `#{s/a/b/;s/c/d/;=20;p20:NAME}`. Whatever the
  order they are written in, `t/r` runs first, then each `s`, from left to right,
  then the cut, then the padding; of two cuts or two paddings the last counts.
  Only `t/r`, `s`, `=N`, `=-N`, `pN` and `p-N` can be joined.
- **The result is a value** like the one it was made from: it is escaped in text
  output, and in a `#[STYLE]` it is allowed or refused as that value is, so
  refused for `#{s/a/b/:pane_title}` and allowed for a user option or a number.
- **The syntax** is that of [`regex-lite`](https://docs.rs/regex-lite), which
  differs a little from the POSIX extended expressions of tmux. Of two
  alternatives the first that matches is taken, not the longest: `a|ab` takes the
  `a` of `ab`. `\d`, `\w`, `\s` and `\b` work, for ASCII, and `i` ignores the case
  of ASCII letters only. A `\` escapes inside `[…]` too, where a plain `[` is
  written `\[`, and a pattern cannot refer back to its groups. `.` matches a
  newline as well.

A pattern that does not compile is an error when the format is read, `invalid
pattern in format: ^/Users/me(/: found open group without closing ')'`, and so
is a `\3` for a pattern without a third group, `the replacement names \3, a group
the pattern does not have`.

A value is never read as a format or a style. A pane's title that holds
`#[fg=red]` or `#{pane_id}` is printed, or shown, as it is, and it cannot
take part in a style. Only `E:` reads
text as a format, and only a user option's, which you wrote in the config.

Without `-F`, each listing prints its default line. As formats, they are:

| Listing | Default format |
|---|---|
| `list-sessions` | `#{session_name}: #{session_windows} windows (#{session_attached} attached)` |
| `list-windows` | `#{window_index}: #{window_name}#{window_flags} (#{window_panes} panes) [#{window_width}x#{window_height}] #{window_id}` |
| `list-windows -a` | `#{session_name}:#{window_index}: #{window_name}#{window_flags} (#{window_panes} panes) [#{window_width}x#{window_height}] #{window_id}` |
| `list-panes` | `#{pane_index}: [#{pane_width}x#{pane_height}] [history #{history_size}] #{pane_id}` |
| `list-panes -s` | `#{window_index}.#{pane_index}: [#{pane_width}x#{pane_height}] [history #{history_size}] #{pane_id}` |
| `list-panes -a` | `#{session_name}:#{window_index}.#{pane_index}: [#{pane_width}x#{pane_height}] [history #{history_size}] #{pane_id}` |

**Escaping.** A value can hold text from outside flummux: a pane's foreground
command is a name any program can give itself, its directory can have any name
a program gave one, a pane's title is whatever its program sets, and a window
takes the name of the program it started with. A
listing, or `display-message -p`, goes to a terminal, where a control
character would act as part of an escape sequence, or to a script, where a
newline would split a row in two. So each control character in a value (C0,
DEL and C1) is printed as a backslash and the three octal digits of each of
its UTF-8 bytes: a newline is `\012` and an escape `\033`. A backslash in a
value is printed the same way, as `\134`, so a script can tell `\012` the
escape from a value that holds a backslash and the digits 012. Nothing else in
a value is changed, and the format's own text is never escaped. The text of a
style, which may hold values, is written back in format syntax instead, each
`#` doubled and each whitespace character written as a space, so it reads back
as the same style (a valid style holds no backslash and no other control
character). In a message values are not escaped: a control character shows as
a space on a line and as U+FFFD in a box, where a linefeed starts a new row.
Comparisons and conditions
see values as they are. An agent's `list-panes` tool does not escape: in a
pane's title and command name it gets each control, bidi formatting and
zero-width character as U+FFFD.

**Bounds.** A format is at most 1024 bytes, and a `#{` or `#[` nests at most
16 deep in others (`format nested more than 16 deep`). One expansion takes at
most 16,384 steps, one for each piece of the format it visits, each condition
it tests and each operand it judges (`format takes more than 16384 steps to
expand`), and writes at most 65,536 bytes, the sides of comparisons included
(`format expands to more than 65536 bytes`). A listing has at most 4096 rows,
its rows take at most 524,288 steps to expand together, and its text is at
most 4 MiB (4,194,304 bytes). Past any bound the command fails and prints, or
shows, that error and nothing else, rather than print a listing cut short that
would look whole to a script. The error names the limit and how to list less:
`listing too long: more than 4096 rows; list less with -t`, `listing too
costly: its rows take more than 524288 steps to expand; list less with -t, or
use a shorter -F`, or `listing too large: more than 4194304 bytes of text;
list less with -t, or use a shorter -F`. `list-sessions` has no `-t`, so its
first error stops after the limit and the others end `use a shorter -F`.

An `s` has bounds of its own. Its pattern takes at most 8,192 bytes once it is
compiled, about 250 plain characters, or 168 letters with `i` (`compiled regex
exceeded size limit`), and the value it searches is at most 4,096 bytes long (`a
value of more than 4096 bytes is too long for an s`). It takes a step, one more
for each piece of the replacement at each match and, before each search for a
match, as many as the search could need: for each byte left in the value and one
more, a step for each 256 bytes, rounded up, of the compiled pattern. The groups
of the pattern make a search slower, so they add to those steps in proportion:
16 groups double them. The bytes it writes count too. A path or a title stays
far inside the bounds, but a pattern that matches very often in a long value can
pass them, since each match starts a new search: one that matches every
character does in a value of about 180.

A listing asks each pane for its foreground process only when the format may show
`pane_current_command`, and for its directory only when it may show
`pane_current_path`; a format with an `E:` may show both. The longest listing
the bounds allow holds the server for about 75 ms: about 16 ms for each of the
two over 4096 panes, up to about 40 ms to expand its rows, and the rest to
build them. The longest expansion takes about 1.3 ms (Apple M2, release
build). These times were measured without session options, which add a lookup
to each step that reads a user option.

On macOS, reading a directory on a network mount that does not answer holds the
server until it does. This can happen to a listing, a message, a tree, the
line `new-session -P` prints or a start directory (the `-c` of `new-window`,
`split-window` and `respawn-pane`) when its format may show `pane_current_path`, and
to a [status bar](#status-bar) whose formats reach it. On Linux the read does
not wait.

**Differences from tmux.**

- An unknown `#x` is an error that says how to write a `#`, not text printed as
  it is: `display-message "PR #29"` fails with `unknown format sequence #2:
  write ## for a #`.
- A `#rrggbb` colour in a format's `#[STYLE]` is written `##rrggbb`, as in
  `#[fg=##89b4fa]`. tmux's `#[fg=#89b4fa]` fails with `unknown format sequence
  #8`, and a colour that starts with a letter of an alias reads the alias:
  `#[bg=#FFFFFF]` holds `#F`, the window's flags, and fails once it is
  expanded, with `#{window_flags} is text, which a style cannot hold`. Text
  output prints such a style as `#[fg=##89b4fa]`, where `tmux display -p`
  prints `#[fg=#89b4fa]`.
- An unknown variable is an error, `unknown format variable: NAME`, not empty
  text.
- A variable of a narrower object than the listing's rows (a pane variable in
  `list-windows`) is an error, not empty text.
- A value is never read for styles: a program that sets its pane's title cannot
  restyle what shows it.
- `E:` expands only user options. On a variable it is an error, since a
  variable's value can be text a program sets: `#{E:pane_title}` fails with
  `E: expands only user options, such as #{E:@name}: #{E:pane_title}`. A value
  a session was given with `set-option` is inserted as text too, where tmux
  expands it.
- Comparisons compare text only; tmux's numeric comparison (`#{e|<|:…}`) is not
  built.
- In an `s`, every match is replaced and `^` matches only at the start of the
  value. tmux replaces only the first match when the pattern starts with `^`, so
  its `#{s/^"|"$//:@q}` strips only the opening quote. With any other pattern,
  such as `x*`, it skips an empty match at the start of the value, and a `^`
  later in the pattern matches again after each match. A group that matched
  nothing inserts nothing, where tmux writes its digit.
- The pattern and the replacement of an `s` are fixed text. tmux expands both as
  formats, and reads a `##` in them twice: it drops one at the end and reads
  `##D` as `#D`, the alias. Here a `##` is a `#` wherever it stands.
- A plain `:` or `;` in the pattern of an `s` is part of it. In tmux it ends the
  `s` there, which mostly leaves an empty text.
- A pattern that does not compile, a flag other than `i`, a missing replacement
  (`#{s/a/:@v}`) and a `\N` without a group are errors when the format is read.
  tmux ignores the first three and writes the digit for the last.
- The other modifiers (`#{t:…}` in every form but `t/r`, `#{m:…}`, `#{e|…|:…}`,
  `#{T:…}`, the `S:`, `W:` and `P:` loops, `l:`, `q:`, `b:`, `d:`, `n:`, `w:`
  and `;` chains of anything but `t/r`, `s`, `=N` and `pN`), the marker form
  `#{=/N/…:…}`, `t/r:`, `s`, `=N:` and `pN:` on anything
  but a variable's full name or a user option and commands (`#(…)`) outside
  the [status formats](#status-formats) are not built. Each is an error that
  names it, such as `not supported in a format: #{t:session_name}`.
- The default lines leave out tmux's conditional parts, such as
  ` (attached)` and ` (active)`: the session line counts attached clients,
  and `-F` with `#{pane_active}` marks the active pane.
- `pane_title` is empty until the pane's program sets a title. tmux starts it as
  the host name.
- `pane_current_command` is the name of the program the pane started, usually
  its shell, when the foreground process's name cannot be read. tmux gives the
  command the pane was started with, then its shell. On macOS tmux can also
  name another user's process, such as `top`, where flummux gives the shell.
- `pane_current_path` is refused in `set-titles-string`, since no title is sent
  when a program changes directory. tmux allows it there.
- `pane_current_path` is the directory of the program the pane started, usually
  its shell, when the foreground process's directory cannot be read. tmux does
  this on Linux only; on macOS it gives an empty path.

#### Status formats

`status-left`, `status-right`, `window-status-format`,
`window-status-current-format` and `window-status-separator` are status
formats: formats with every variable of a pane, and two additions, as tmux
passes these options through strftime(3) and runs their commands.

**Time conversions.** In a status format's own text, `%` starts a time
conversion: `%%` is a `%`, and `%a %A %b %B %d %D %e %F %h %H %I %j %k %l %m
%M %p %R %s %S %T %u %w %y %Y %z %Z` are those of strftime(3), with English
names whatever the locale. Any other `%x` is a config error, `unknown time
conversion %x: write %% for a %`, and so is a format that ends in a lone `%`.
In every other format `%` is plain text, and so is a `%` in a user option
that a status format expands with `E:`.

Conversions read the local time of the bar's latest tick (every
`status-interval` seconds), in the system's time zone: `TZ` if it is set in
the server's environment, else the system's own.

**Commands.** `#(command)` inserts the last line printed by the latest run of
`command` (see [Commands in the status bar](#commands-in-the-status-bar)). The
command is the text up to the matching `)`, parentheses nesting, run as it is
written: it is not expanded as a format or converted, and it may not hold a
`#` (`a #(command) is run as written and cannot hold a #: #(…)`). As in tmux,
a quoted `)` still ends the command. Unlike tmux, the commas and braces of a
command inside a `#{…}` belong to the command: `#{?pane_active,#(printf
a,b),}` runs `printf a,b`. `#()` is `a
#() needs a command`, and a `#(` with no `)` is `unclosed #( in format`. The
five status formats hold at most 16 different commands together (`at most 16
#() commands in the status formats`, at the option where the 17th appears). A
command's output is text, like any value: it is never read as a format or a
style, so a `#(…)` inside a `#[…]` fails to load, `#(…) output is text, which
a style cannot hold: #(command)`, and never runs. In every other format `#(`
stays `not supported in a format: #(`.

**Status line words.** tmux's status line style words (`align=`, `fill=`,
`list=`, `range=`, `norange`, `nolist`, `push-default` and `pop-default`) are
not built. In a style they are an error that says so: `invalid style in
format: align=right is not supported`.

A status format's error is a config error at its option: `[options]
status-left: unknown time conversion %Q: write %% for a %`.

#### Commands in the status bar

Each tick of the [status bar](#status-bar) starts every `#()` command of the
status formats that is not still running from an earlier tick. A command runs
with `/bin/sh -c` in the directory of the session whose bar shows it, the one
its new panes start in, or in the home directory, then `/`, if that one cannot
be used. `PWD` names the directory. As in tmux, `#(pwd)` does not follow a `cd`
in a pane. Sessions in the same directory share a run
and its output; for each other directory with a client attached the command
runs on its own. When a client attaches to a session in a directory where a
command has not run yet, it starts without waiting for the tick. Its
environment is the server's plus `FLUMMUX` (as in panes; there is no
`FLUMMUX_PANE`: one the server was started with is removed, so a `flummux`
command there that names no target acts on the session you created or attached
to last), without what the session took from a client (see
[The environment of panes](#the-environment-of-panes)), as in tmux. It runs
with its input and its errors on `/dev/null`, in a process group of
its own, without holding up the server. Its output is read up to 64 KiB. The
last line is kept: a final newline ends it, and a final line without one counts
once the output ends. At most 1,024 bytes of it are kept, cut at a character
boundary, with invalid UTF-8 replaced. A run that has not ended 10 s after it
started, or that has printed 64 KiB, has its process group killed at once, and
the complete lines it printed count; a process that left the group is not
killed. Until a command's first run ends it inserts nothing, and a run that
printed no line keeps the output of the run before it. A run whose command a
reload dropped goes on to its end, and its line is ignored, even if a later
reload names the command again; until then its command does not start again,
and it counts toward the 16 runs that can go on at once.
A command that a tick cannot start because 16 runs are going on starts as
soon as it can, even with `status-interval = 0`: when one of them ends, if
the bar is still on and a client attached to a session in its directory, or
else when a client attaches to one or a reload turns the bar back on.

```toml
[options]
status-interval = 5
status-right = "#(uptime | sed 's/.*load/load/') "
```

Differences from tmux: the command is run as written, where tmux first expands
it as a format, so a program that sets its pane's title cannot put text in a
command. Its output is not read for styles. Before its first run it shows
nothing, where tmux shows a placeholder. tmux passes on a `$TMUX_PANE` that its
server was started with, which names a pane of another server.

#### Environment variables

In a format of the config, `$NAME` and `${NAME}` are the value of an
environment variable:

```toml
[options]
status-left = "#[fg=green]${USER}#[default] [#S] "
status-left-length = 30

[bindings]
"m" = "display-message '#{?#{==:#{pane_current_path},$HOME},at home,#{pane_current_path}}'"
```

**Where.** They are read in:

- `set-titles-string`, `status-left`, `status-right`, `window-status-format`,
  `window-status-current-format` and `window-status-separator`;
- each value of [`[user-options]`](#user-options);
- in a command line of `[bindings]`, `[root-bindings]` or `[key-tables.NAME]`,
  the text of `display-message`, the `-F` of `choose-tree` and the `-c` of
  `new-window`, `split-window` and `respawn-pane`, also inside a
  branch of `if-pane-command` or a template of `choose-tree`.

No other text is expanded: not the rest of a command line, nor any other path, a style
option or a command in `[options]`. A format given to `flummux` on the command
line or by an agent, and a value given to a session with `set-option`, keep
every `$` as it is and never read the server's environment.

**Names.** A name is an ASCII letter or `_`, then letters, digits and `_`, and
`$NAME` takes the longest one: write `${USER}x` for the value followed by an
`x`. `$$` is a `$`, so `$$NAME` is the text `$NAME`. A `$` before anything else
is a `$` too, as in `$5` or `(/|$)`. A `${` that is not a whole `${NAME}` is a
config error: `invalid environment variable ${NAME:-x}: write ${NAME}, or $$
for a $`. In a binding, single quotes and `\$` do not protect a `$`: only `$$`
does.

**The value is text.** Nothing in it starts or ends anything: a `#`, `%`, `,`,
`}` or `$` in a value is shown as it is. It is escaped where every value is
(see "Escaping" under [Formats](#formats)). In a `#[STYLE]` it may hold style
words and a plain `#rrggbb`, and a value that makes no style there is an error
when the format is expanded. The 1024 bytes a format may have are those of its
text as written.

**In an `s`.** In the pattern of a `#{s/…/…/:…}` the value matches as literal
text, so a `.` in it is only a `.`, and a `*` or `+` after it repeats all of it.
In the replacement it is inserted as it is: a `\1` in it is no group. A `$` at
the end of the pattern, or before a `)`, is a plain `$`; write `$$` for one
before a letter, `_`, `{` or `$`. A variable cannot stand in `[…]` or right
after a `\`, where it could not be literal text: `in an s, an environment
variable cannot follow a \ or stand in [...]: \$HOME`. A value that makes the
pattern too large does not keep the config from loading; the format fails when
it is expanded, `the pattern of an s is too large with its environment
variables`.

**What is not text.** Names are not expanded, such as the variable or the
condition of a `#{…}`: `#{?$NAME,a,b}` is `unknown format variable: $NAME`. To
test a variable, compare it: `#{?#{!=:$NAME,},a,b}` is `a` when `NAME` has a
value. The command of a `#(command)` is left as written, `$$` included, since
the shell that runs it expands its own variables.

**Unset variables.** A variable that is not set gives nothing, and the config
loads with a warning that names the place: `[options] status-left: environment
variable NOPE is not set`. One that is set to nothing gives no warning. A
variable whose value is not UTF-8 counts as unset.

**Whose environment.** The values are those of the server, whose environment is
that of the command that started it. A reload reads the same ones: it does not
see a variable you set later, nor those of the shell that asked for it. Anyone
who can run `flummux` can read a value the config puts in a user option, so
keep secrets out of the config's formats.

**Differences from tmux.**

- `$$NAME` is the text `$NAME`. In tmux it is a `$` and then the value.
- `$$` is the only way to protect a `$`. In tmux single quotes and `\$` do it;
  here they cannot, since TOML does not tell flummux which quotes a string had.
- A value is never read as a format. tmux reads one that holds
  `#{session_name}` as a format.
- The command of a `#(…)` is never expanded before its shell runs it. tmux
  expands it with the rest of the string.

### Capturing a pane

`capture-pane -p` prints lines of a pane, each followed by a newline. Lines are
numbered as in tmux: 0 is the screen's first row, and negative numbers reach
back into the history, -1 being the line just above the screen. `-S` is the
first line printed and `-E` the last, both included. `-S -` is the oldest line
of history and `-E -` the screen's last row. The defaults are `-S 0` and the
screen's last row, so `capture-pane -p` prints the screen. A number past either
end is kept to the history and the screen, and if the end is above the start
the two swap. So `capture-pane -p -S -` prints the whole history and the
screen, and `capture-pane -p -S -10 -E -1` the last ten lines of history.

As in tmux, trailing spaces are dropped, and a long line the pane wrapped is
printed as the rows it fills, not joined. A wide character is printed once,
and combining marks follow their character, as do the further characters of an
emoji. A pane one column wide shows a wide character as `?`, but it is printed
as itself.

`-e` adds the escape sequences for colours and attributes. At each change of
style it writes one SGR sequence that resets, then sets the whole style:
`ESC [ 0`, then `;N` for each of bold (1), dim (2), italic (3), underline (4),
blink (5), reverse (7), hidden (8) and strike (9), then the foreground and
background colours, then `m`. A line that ends in a style other than the
default ends with `ESC [ 0 m`, so each line stands alone. With `-e`, only
blanks of the default style are dropped from the end of a line.

A pane on the alternate screen (a full-screen program such as `vim` or
`less`) has no history in flummux, so `-S -` gives only its screen. The
capture reads the live screen and history whatever the pane's view shows: a
view scrolled back into history, or held by a program's synchronized update,
does not change it.

**Bounds.** A capture reads at most 2,097,152 cells (its lines times the pane's
columns), which admits the whole default history and screen of the widest pane,
and makes at most 4 MiB (4,194,304 bytes) of text. The longest capture they
allow holds the server for about 20 ms (Apple M2, release build). Past either
bound the command fails and prints nothing, with an error that names the limit
and `-S` and `-E`, such as `capture too large: more than 4194304 bytes of text;
choose fewer lines with -S and -E`.

### Layouts

`select-layout` arranges the panes of a window as one of tmux's seven preset
layouts, at the window's current size. The first pane in the window's layout
order (the order `list-panes` prints) is the main pane of the main layouts, so
`swap-pane` and `rotate-window` are how you choose it. Layout names match
exactly, with no prefixes.

| Layout | Panes |
|---|---|
| `even-horizontal` | Side by side, full height |
| `even-vertical` | Stacked, full width |
| `main-horizontal` | The main pane on top, `main-pane-height` rows high; the others side by side below it |
| `main-horizontal-mirrored` | The others on top, the main pane below them |
| `main-vertical` | The main pane on the left, `main-pane-width` columns wide; the others stacked to its right |
| `main-vertical-mirrored` | The others on the left, the main pane to their right |
| `tiled` | Rows of equal columns |

`next-layout` (`Space` by default) goes through them in this order, wrapping,
and `previous-layout` the other way. Each window remembers the last layout
applied to it, through splits, swaps, rotations and closed panes. With none
remembered, `next-layout` applies `even-horizontal` and `previous-layout`
applies `tiled`, and `select-layout` with no name changes nothing but the
zoom. A window of one pane keeps its layout whatever is asked.

The cells left after the separators are shared as in tmux. In the even layouts
and in the row or column of the others in a main layout, the remainder goes one
cell each to the first panes: five panes in 81x24 are 16, 16, 15, 15, 15
columns wide side by side. A main pane that would leave the others less than one
row or column is cut to leave them one. `tiled` starts with one row and one
column and, while rows times columns is less than the number of panes, adds a
row, and if that is not enough a column: a full row
has equal columns with the remainder in its last column, the rows are equal with
the remainder in the last row, and a last row with fewer panes gives each pane
but the last the width of a column and the last pane the rest. A window too
small to give every pane a cell grows to the smallest size that does.

A later resize of the window scales the panes in proportion, as it does
whatever their layout; it does not apply the layout again. Every layout
command, swap and rotation unzooms its window first.

`swap-pane` gives each pane the other's place in the layout order and its
rectangle, and moves no other pane. Unless `-d`, the `-t` pane becomes the
active pane, even when neither pane was. With `-d` the active pane stays the same
pane wherever it moved; tmux's man page says that too, but tmux makes the other
pane active when `-t` is the active one. `rotate-window` keeps the active
place, as tmux does: the pane that arrives in it becomes active, whichever pane
that is. When the active pane changes, the previous one becomes the last pane.
A swap of a pane with itself, as in tmux, only unzooms its window: the active
pane stays as it is, so it needs no `pane.focus`.
`swap-pane` without `-s` uses the current pane, where tmux would use a marked
pane.

**Differences from tmux.**

- `select-layout -E` and `-o`, layout strings (`select-layout '{...}'`) and
  `-Z` on `swap-pane` and `rotate-window` are not supported.
- `swap-pane` works within one window: panes of two windows are refused with
  `%1 and %4 are not in the same window`.
- `main-pane-width` and `main-pane-height` are integers, not percentages.
  `other-pane-width` and `other-pane-height` do not exist.
- The mirrored main layouts put the main pane last in the layout order, as it is
  on screen, so `list-panes` and `select-pane -t :.+` reach it last. The next
  layout puts the last pane first again. If a pane was closed or split since the
  mirrored layout was applied, the last pane may not be the one tmux would pick
  as the main pane.
- `resize-pane` on a border inside a row of a preset layout moves it against the
  rest of the row, which shares the change in proportion, where tmux moves only
  the two panes beside it.

### Key names

Names follow tmux:

- a single character
- `C-a` to `C-z`, `C-Space` and `C-@ C-\ C-] C-^ C-_ C-?`; `M-x` for any
  character
- `Up Down Left Right Home End PPage NPage IC DC`, `F1` to `F12`, `BTab Space
  Enter Tab BSpace Escape`; `PageUp`, `PageDown`, `Insert` and `Delete` are
  aliases
- `C-`, `M-` and `S-` in any order on named keys

Ctrl on a character folds into the control byte, so `C-m` is `Enter`, `C-[` is
`Escape`, `C-@` is `C-Space` and `C-?` is `BSpace`. Binding two of them is the
same "key bound twice" error as any other pair of spellings.

`BSpace` is the byte DEL, and also the erase character of the terminal you
attach from (`erase` in `stty -a`), which is read when you attach. Where that is
`^H`, Backspace and Ctrl-H are one key, `BSpace`: a binding on `C-h` does not
run, and the pane gets DEL if `BSpace` is not bound, as in tmux.

`Escape` can be bound after the prefix. A lone Escape is told apart from the
start of a key sequence by waiting `escape-time`; see below.

**Differences from tmux.**

- DEL is `BSpace` on every terminal, also where the erase character is another
  byte. tmux then passes DEL to the pane, but runs no binding for it, and its
  prompt ignores it.

### The prefix

`prefix` and `prefix2` must each be a one-byte key (a character or `C-letter`);
`prefix2 = "none"` disables the second one. `prefix = "C-Up"` or `"none"` is an
error.

A focus report, or a mouse report that carries on a gesture (motion, a drag, a
release), arriving between the prefix and its key leaves the prefix pending. A
button press or a wheel turn ends it, as in tmux. A sideways turn of the wheel
or a press of buttons 8 to 11 is also swallowed as it ends it: no key is bound
to them there, in tmux either, so the program under the pointer is not told of
it. In the repeat window after a repeatable key it ends the window and is told
to that program, if it asked for the mouse.

With `mouse = false` no mouse report ends the prefix, a key table or the repeat
window: each goes to the program under the pointer, if that asked for the
mouse, as in tmux.

Choose a control key. A printable prefix that also occurs inside terminal
escape sequences (`[`, `O`, `;` and the digits) breaks the arrow and function
keys in panes, because those keys send sequences that contain it.

The prefix is also bound after itself: pressing it twice runs `send-prefix`,
whose default key is whatever `prefix` is. `send-prefix` is applied after every
other default, so it always wins a clash: with `prefix = "n"`, `"c"` or `"z"`,
say, the prefix key sends itself and the action it replaced loses its default
key. Loading the config prints a warning for each one, such as `prefix "c" is
also the default key of [actions] new-window, so pressing it twice sends the
prefix; set [actions] new-window to keep it`. Setting that action to a key
keeps it. Keys you bind yourself always win over the defaults, so binding the
prefix key to something else replaces `send-prefix` there, as in tmux.
`[actions] send-prefix = "C-a"` sends the prefix on `C-a` after the prefix
instead.

`send-prefix -2` sends `prefix2` instead of `prefix`. It is an error unless
`prefix2` is set. To let `C-w C-w` reach Vim while `C-w` is `prefix2`, bind
`"C-w" = "send-prefix -2"`.

### repeat-time

After a repeatable binding fires, further keys are accepted without the prefix
until `repeat-time` milliseconds after the last repeat key. A key that is not a
repeatable binding ends repeat mode and goes to the pane. `repeat-time = 0`
turns repeating off.

The window is checked when the next input arrives, not by a timer.

### escape-time

Terminals send arrow keys, function keys and Meta keys as sequences that start
with the byte Escape, so after the prefix a lone Escape cannot be told from
the start of one until nothing more arrives. flummux holds it for `escape-time`
milliseconds (default 10, at most 10000), then treats it as the `Escape` key:
it runs the binding on `Escape` after the prefix, or, in repeat mode, reaches
the pane. Bytes that arrive in the same read are always one sequence.
`escape-time = 0` holds it for 1 ms, the least it is ever held.

A key sequence that stopped part way (the start of a mouse report, say) is
always held for at least 1 ms, even when `escape-time` is 0. While input is
decoded (a `[root-bindings]` entry, `mouse` or `focus-events`, or a prompt, a
`choose-tree` tree, a warning's box, the pane numbers or a dead pane that a key
closes, or, for a client whose terminal has been asked for mouse reports, by
`mouse = true` or by a program, or for focus reports, by `focus-events = true` or
for [notifications](#notifications), from then until it detaches, or for a client
whose terminal has an erase character other than DEL), a lone Escape
typed without the prefix is held in the same way. This is so that a key or
report split across two reads, as
happens over SSH, is still one. A sequence cut off after the prefix is given up
on in the same way: the prefix is spent then, and what is typed next is typed
as usual. Over a slow connection that splits an arrow key by more than
`escape-time`, raise it.

When you attach, and when you resize the terminal more than 30 seconds after it
was last asked, flummux asks the terminal for its colours. Until the terminal has
answered, for 5 seconds at most, a lone Escape is held for up to 500 ms whatever
`escape-time` is, as in tmux, because it may be the start of the answer. A key
you type in that time joins it: Escape, then `j`, is `M-j`. Most terminals answer
at once, and then nothing is held.

### mouse

With `mouse = true` the client asks the host terminal to report the mouse
(button-event tracking, SGR encoding, and all pointer motion while a pane on
show asks for it (mode 1003)) and the server acts on it:

- A left click in a pane makes it the active pane.
- Pressing the left button on a border and dragging moves the border to follow
  the pointer. Releasing ends the drag.
- A left click on a window's entry in the status bar's window list makes it
  the active window. The wheel over an entry goes to the previous window (up)
  or the next (down), by index, wrapping, as `previous-window` and
  `next-window` do. A click or the wheel anywhere else on the bar
  (`status-left`, `status-right`, a separator, the `<` and `>` markers) does
  nothing and reaches no pane, and so does a click while a message on a line
  covers the bar, or a box covers the entry.
- While a `choose-tree` tree is up, the wheel moves its selection and a left
  click selects a line. Over the tree's preview the wheel does the same, and a
  click does nothing. In the view of an agent's activity the wheel scrolls, and
  a click does nothing. The tree takes every mouse event but those on the
  status bar, which works as usual.
- A pane whose program asked for mouse reporting also receives the events
  inside it, with coordinates relative to the pane, in SGR form if the program
  asked for it, in the UTF-8 form (mode 1005) if it asked for that, and in the
  older X10 form otherwise (X10 cannot report coordinates past 222, the UTF-8
  form past 2014). That includes the click that focused the pane, the
  mouse wheel, also turned sideways, and buttons 8 to 11 (8 and 9 are the back
  and forward thumb buttons).
  A program that asked for all motion is also told where the
  pointer moves over its pane with no button held. Such a program gets the
  presses, drags, releases and the wheel, and nothing is selected over it: to
  select there, enter copy mode first (`prefix [`) or use your terminal's own
  selection (often Shift-drag).
- Nothing else acts on the sideways wheel or on buttons 8 to 11. Over any other
  pane, a pane in copy mode, a border or the status bar, turning it or pressing
  one of them types, scrolls and selects nothing, and neither ever changes the
  active pane.
- Pressing the left button in any other pane and dragging puts the pane in
  [copy mode](#copy-mode) and selects from the cell pressed to the cell under
  the pointer.
  In copy mode with the rectangle setting on, the rectangle begins at the cell
  pressed also past the end of a line's text; otherwise the selection begins in
  the text.
  The cell under the pointer follows `mode-keys` as the keys'
  cursor does: under vi keys it is included, under emacs keys the selection
  stops before it. A drag outside the pane it began in (over a border, another
  pane or beyond the window) selects to the nearest cell of that pane.
- In copy mode, a drag that begins on a selection adjusts it instead, as in
  tmux: the end nearer the cell pressed, in reading order, follows the pointer
  and the other end stays. From a cell midway, the end the selection began at
  moves, or the top end of selected lines. The cells of both ends count, also
  the one emacs keys do not copy, and in a rectangle every column from one side
  to the other. A selected word or line is adjusted by character, or as a
  rectangle after `rectangle-toggle`. Selected lines end at the cell just after
  the last one's text: the blanks beyond it do not count. Nor does the right half
  of a wide character whose left half is the selection's last column. A drag
  that begins anywhere else starts a new selection.
- Releasing the button copies the selection as `copy-selection-and-cancel`
  does: into a new buffer and to your terminal's clipboard unless
  `set-clipboard = "off"`, and copy mode ends. A click with no drag copies
  nothing and does not enter copy mode.
- A double click selects a word and a triple click a line, each press within
  300 ms of the one before in the same pane. The selection is copied 300 ms
  after the last click, or at once when you press again before then, unless
  that press is the third click of a triple.
- A drag along the top or bottom row of the part of the pane your terminal
  shows selects from that row and scrolls nothing, even past the end of its
  text. A drag that comes to one of those rows from another row, or goes beyond
  it, scrolls: a line at once, then a line every 50 ms until the pointer moves
  along the row or leaves it for the rows between, the button comes up or the
  copy has no more lines that way. So does a drag that begins on such a row if
  your terminal first reports it on the cell you pressed. Above or below the
  row (over another pane, a border or the status bar) moving sideways does not
  stop the scrolling. Unlike here, a drag along the row in tmux scrolls once it
  passes the end of the text and, under vi keys, at each sideways move after it
  came to the row from another. When your terminal shows none of the pane,
  because another client moved the part it shows, the pane's own top and bottom
  rows count.
- A gesture belongs to whoever took its press: the program that heard a press
  hears its release, even if its pane entered copy mode meanwhile, unless the
  pane was hidden (even if it is shown again before the release), closed or
  respawned meanwhile, a `choose-tree` tree opened, `mouse` was turned off or
  the client left. A program never hears a drag or release whose press copy mode
  took.
- Otherwise the wheel over a pane scrolls its history by 3 lines a turn. On the
  alternate screen, where programs such as `less` and Vim draw, a turn sends 3
  Up or Down arrow keys instead, unless the program turned alternate scroll
  (mode 1007) off, in which case the wheel does nothing there. A pane scrolled
  back shows `[offset/history]` in its top-right corner. Scrolling forward to
  the bottom, or typing into the pane, returns it to live output.
- In a zoomed window only the zoomed pane can be hit.
- A mouse event that arrives while your terminal still shows the window
  another client has just switched away from is dropped: it focuses nothing,
  reaches no program and moves no selection or border, and a selection
  scrolling at a pane's edge stops until a later drag starts it again. The
  release that ends a drag in progress still ends it, and a program still on
  show that heard the press hears it. The next event, once your terminal shows
  the new window, acts as usual.

Turning `mouse` on makes the server decode input into keys, and an Escape is
held for `escape-time` as for root bindings.

With `mouse = false`, the default, flummux does nothing with the mouse itself,
but a program that asks for it still gets it, as in tmux. While the program in
the active pane asks for mouse reports (mode 1000, 1002 or 1003, as Neovim does
with `mouse=a`), the client asks the host terminal for the same kind, and stops
when the program turns that off, its pane closes, another pane becomes active,
the pane enters copy mode, or a prompt, a `choose-tree` tree, a warning's box or
the pane numbers cover it. An ordinary message leaves it alone. A report goes
to the program under the pointer, if that program asked, in its pane's
coordinates: another pane whose program asked too hears a click on it, and stays
inactive. Nothing is selected, scrolled, resized or focused. A gesture stays
with the program that heard its press, as above.

Once a client's terminal has been asked for mouse reports, by `mouse = true` or
by a program in the active pane, that client's input is decoded until it
detaches, so a report that arrives late is never typed into a shell. This holds
after a reload that turns `mouse` off too. The mouse makes no difference to the
input of a client whose terminal was never asked: see [Bindings](#bindings) for
what else has it decoded.

### focus-events

With `focus-events = true` the client asks the host terminal to report when it
gains or loses focus. The report goes to the active pane. When the active pane
changes (a pane or window is selected, or the active one closes), or a client
attaches, detaches or moves to another session, the pane that lost the user's
focus is told so and the one that gained it is told too. A terminal that has
reported losing focus counts as not looking until it reports gaining it. A pane
is told only if its program asked for focus reports (mode 1004), as Vim and
Neovim do to reread files on return. With `focus-events = false` no pane is told.

Asking makes the server decode the client's input into keys until it detaches,
and an Escape is held for at least 1 ms, as with `mouse`. With
`focus-events = false` the terminal is still asked once an agent has connected,
or from when the client attaches, with `allow-programs = true` and `terminal` or
`command` set, if [notifications](#notifications) depend on its focus. A
terminal that was never asked and sends such a report all the same has it typed
into the pane.

## Options

| Option | Meaning |
|---|---|
| `prefix`, `prefix2` | See above |
| `repeat-time` | See above |
| `escape-time` | See above |
| `mouse` | See above |
| `focus-events` | See above |
| `history-limit` | Lines of scrollback kept by each pane, up to 1000000 (default 2000). It applies to panes created after it is set; the wheel scrolls the history with [`mouse = true`](#mouse), and the view stays on its line while the pane prints. A resize keeps the line at the top of the view there as far as the history allows: with too few rows left under it, the view returns to the live screen. Once the history is full the view holds its line until it reaches the oldest line. Each line of history takes about 90 bytes plus 24 bytes for each column up to its last non-blank cell: a full 80-column line about 2 KB, a full 200-column line about 4.9 KB. So for text without combining marks the default, 2000 lines at 80 columns, takes about 4 MB per pane, and 1000000 lines at 200 columns about 4.9 GB per pane (about 1 GB when lines average 40 characters). Each cell that carries combining marks or the further characters of an emoji costs another 16 bytes plus 4 per mark (at most 16 marks), so decomposed text with a mark on every character takes nearly twice as much. A resize briefly needs about 32 bytes per column for every line |
| `message.type` | `type` under `[options.message]`: `"box"` (default) shows a [message](#messages) in a box over the panes, `"line"` on one row, as in tmux |
| `message.position` | `position` under `[options.message]`: where a message's box goes: `"top-left"`, `"top"`, `"top-right"` (default), `"center"`, `"bottom-left"`, `"bottom"` or `"bottom-right"`. It is checked but not used when `type` is `"line"` |
| `message.display-time` | `display-time` under `[options.message]`: milliseconds a message stays on a client's screen (default 750, at most 4294967295); `0` keeps it until that client types a key. A key takes a line down sooner, as in tmux, but not a box. Warnings ignore it |
| `prompt.position` | `position` under `[options.prompt]`: where the confirmation, rename and search prompts go, with the values of `message.position` (default `"center"`). A prompt that does not fit there is centred |
| `prompt.close-question-in-view` | `close-question-in-view` under `[options.prompt]`: whether the box of an agent's [question](mcp.md#asking-you-a-question) closes once its client shows the agent's pane, where the agent then asks instead (default `true`). `false` keeps a box that is up until it ends another way. A question asked while you can see the pane shows no box either way |
| `notifications.terminal` | `terminal` under `[options.notifications]`: the sequence that shows a [notification](#notifications) on each attached client's terminal: `"osc9"`, `"osc99"`, `"osc777"`, or `"off"` (default) for none |
| `notifications.command` | `command` under `[options.notifications]`: a list of strings, a program and its first arguments, that the server runs once for each notification, with the title and the text as two more arguments. `[]` (default) runs nothing. A list whose first string is empty is an error |
| `notifications.bell` | `bell` under `[options.notifications]`: whether a notification about an agent rings the terminal of each attached client (default `true`), whatever `bell-action` and `visual-bell` say. One from a program never does |
| `notifications.when` | `when` under `[options.notifications]`: `"unfocused"` (default) notifies you only while no attached client's terminal has said that it has focus, `"always"` whatever has focus |
| `notifications.allow-programs` | `allow-programs` under `[options.notifications]`: whether a program in a pane may send you a [notification](#notifications) with OSC 9, OSC 99 or OSC 777 (default `false`) |
| `base-index` | Number given to a new session's first window (at most 2147483647); applies to every window created after it is set |
| `renumber-windows` | When a window closes, renumber the session's windows from `base-index` in index order |
| `default-shell` | Shell for new panes; empty means `$SHELL`, else `/bin/sh`. With an empty `default-command` a new pane runs it as a login shell, as tmux does: its argv[0] is `-` and the shell's file name (`-zsh`), so it reads your login files (`.zprofile`, `.bash_profile`, `.profile`) and gets the `PATH` a new terminal window gets. `ps` shows `-zsh`; window names and `#{pane_current_command}` still say `zsh`. A pane started with a command of its own is not a login shell |
| `default-command` | Empty runs `default-shell` as a login shell (see `default-shell`); otherwise runs `default-shell -c <command>`, which is not a login shell. `default-command = "exec zsh"` gives a shell that is not a login shell |
| `default-terminal` | `TERM` in panes; not empty. Whatever it names, flummux answers a program's secondary device attributes query (`CSI > c`) as tmux does, with `CSI > 84 ; 0 ; 0 c`, because it sits where tmux sits, so a program that picks its behaviour from that reply picks what it picks under tmux (programs that look for `$TMUX` or a tmux `TERM` do not see tmux). A program that asks for the name and version (XTVERSION, `CSI > q`) is told `flummux` and its version. One that asks for the foreground or background colour (`OSC 10 ; ?`, `OSC 11 ; ?`) is told that of the terminal of a client attached to its session, the one that connected first of those whose terminal has told flummux that colour; with none it gets no answer |
| `pane-border-style`, `pane-active-border-style` | Styles, see below |
| `pane-border-lines` | `single`, `double`, `heavy` or `simple` |
| `pane-highlight-colour` | Border colour of a pane an agent created, steady for as long as the pane lives, and of a pane an agent is typing into, for 3 s |
| `pane-highlight-pulse` | The effects of the pulse those panes start with, a list of `"colour"`, `"brightness"` and `"ripple"` (default all three); `[]` keeps the border steady instead. `"ripple"` applies only to `highlight-pane`: see `highlight-ripple-depth` |
| `highlight-pane-colour` | The border colour of a pane `highlight-pane` pulses (default `magenta`), a colour as in Styles. The pulse uses the `pane-highlight-pulse` effects. An agent's typing pulse is drawn over it in `pane-highlight-colour` while it runs |
| `highlight-ripple-depth` | With `"ripple"` in `pane-highlight-pulse`, a pane `highlight-pane` pulses also ripples: once each pulse, for as long as it pulses, a wave in `highlight-pane-colour` moves from the pane's edge, one ring a tick, in the direction `highlight-ripple-direction` sets, and stops this many rings from it, from 1 to 10 (default 4). It changes only the cells' background, never their text, and the inward wave works on a pane with no borders too, such as the only or zoomed pane. An agent's typing pulse never ripples |
| `highlight-ripple-width` | Rings the ripple tints at once, from 1 to `highlight-ripple-depth` (default 2): the front in `highlight-pane-colour` and a trail fading behind it. Where the pane's background or the colour is not an RGB colour, the front takes the colour and the trail is dimmed instead. A cell on the terminal's default background counts as not RGB, so there the trail shows as dim text |
| `highlight-ripple-direction` | Which way the ripple moves from the pane's edge (default `"in"`): `"in"` across the pane's own cells, `"out"` across the cells of the panes around it, starting beyond the pane's border and never tinting a border, and `"both"` the two at once, moving apart. Depth and width apply to each direction. Where two panes' waves overlap, both tints apply, in pane order. A pane that fills its window, such as the only or zoomed pane, has nothing around it, so `"out"` shows nothing there. Scroll position markers and floating panes are drawn over the ripple |
| `set-clipboard` | Who may set the host terminal's clipboard: `"external"` (the default) lets `set-buffer -w` set it, `"on"` lets a program in a pane set it too, with OSC 52, and `"off"` lets nothing set it. See [Paste buffers and the clipboard](#paste-buffers-and-the-clipboard) |
| `buffer-limit` | Automatic paste buffers kept, from 1 to 1000 (default 50). Adding one past it deletes the oldest. A lower limit after a reload takes effect when the next automatic buffer is added |
| `main-pane-width`, `main-pane-height` | Columns of the main pane of the `main-vertical` layouts (default 80) and rows of the main pane of the `main-horizontal` layouts (default 24): integers from 1 to 65535, read each time a layout is applied. A string such as tmux's `"60%"` is an error |
| `automatic-rename` | Whether a window nobody has named takes the name of its active pane's foreground command (default `true`). See [Window names and titles](#window-names-and-titles) |
| `allow-rename` | Whether a program in a pane may name its window with `ESC k` (default `false`) |
| `set-titles` | Whether each client's terminal title is set (default `false`) |
| `set-titles-string` | The format the title is made from (default `#{session_name}:#{window_index}:#{window_name} - "#{pane_title}"`). It is a [format](#formats) with pane scope, checked at every load whether or not `set-titles` is on: an invalid one fails the load at `[options] set-titles-string`, and so does one that names `#{pane_current_command}`, directly or through the user options its `#{E:@name}` expand (an `E:` of an option that does not reach it is fine), since with `automatic-rename` on `#{window_name}` follows the active pane's command. `#{pane_current_path}` is refused in the same way, since no title is sent when a program changes directory; a shell can put its directory in `#{pane_title}` |
| `remain-on-exit` | What happens to a pane whose program exits: `off` (default) closes it; `on` and `key` keep it; `failed` and `failed-key` keep it unless the program exited with status 0. A kept pane is *dead*: its screen keeps the program's last output, with `Pane is dead (status N)`, `Pane is dead (signal N)` or `Pane is dead` written on its last row, and it has no process (`pane_pid`, `pane_current_command` and `pane_current_path` are empty, `if-pane-command` matches nothing). Its terminal is closed, as when a pane closes, so a program left running in the background can no longer read or write it. It keeps its session alive and counts against its agent's `pane-limit`. Typing or pasting into it is refused with `pane %N is dead`; under `key` and `failed-key`, what a person types into it closes it instead (bound keys still run, and a paste from the terminal is typing), and `paste-buffer`, which is not a key, does not. `respawn-pane` starts a program in it again (one that cannot start leaves it dead, with why on its last row); `kill-pane` and the other kills close it whatever this says. The value at the moment of the exit decides, and a reload does not close panes already dead |
| `bell-action` | Which windows' bells reach the session's clients: `any` (default) every window's, `none` no window's, `current` only the active window's, `other` every window's but the active one. However many bells ring, each client is alerted at most once per frame; bells in a session no client is attached to are dropped |
| `visual-bell` | How a client is alerted: `off` (default) rings its terminal's bell, `on` shows `Bell in current window` or `Bell in window N` as a [message](#messages) instead, `both` does both |
| `pane-base-index` | Number of the first pane of each window, in layout order (at most 2147483647; default 0): what `pane_index` and `display-panes` show |
| `display-panes-time` | Milliseconds `display-panes` keeps the numbers up unless the client types a key first (default 1000); `0` keeps them until a key |
| `display-panes-colour`, `display-panes-active-colour` | Colours of the numbers `display-panes` draws over the other panes (default `blue`) and the active pane (default `red`); a colour as in [Styles](#styles). A pane at least 5 rows tall and wide enough shows its number in big digits painted in the colour, a smaller one in plain digits. They also colour the labels in the preview of `choose-tree`: the first those of the other panes and windows, the second that of the active one |
| `default-size` | Size of a session created detached (`flummux new -d`, the agent `new-session` tool), and of every new session under `window-size = "manual"`, as `COLSxROWS`: 1 to 512 columns and 1 to 256 rows (default `80x24`). A session created attached starts at its client's size. It applies to sessions created after it is set |
| `window-size` | How a session's size follows the clients attached to it, per dimension: `smallest` (default) the smallest of them, `largest` the largest, `latest` the client used or attached last (a key, the prefix, a paste or a mouse button is a use; a focus report or pointer motion is not), `manual` never. A client smaller than the session sees the part around the active pane's cursor, and its mouse follows that part; a client larger than it sees `·` in `pane-border-style` beyond the window's edge. A reload that changes it refits every session |
| `aggressive-resize` | Accepted only as `true` (the default), which is what flummux always does: a window is fitted only while it is on show, and only to the clients that show it. `false` is an error |
| `mode-keys` | `"emacs"` (the default) or `"vi"`: which table, `copy-mode` or `copy-mode-vi`, a pane in copy mode reads keys from, and whether, with no rectangle selected, the cursor may rest one cell past a line's end (emacs) or on its last character (vi). Any other value is an error naming both. See [Copy mode](#copy-mode) |
| `mode-style` | The style of the selection in copy mode (default `"bg=yellow,fg=black"`): its colours and attributes replace the cells' own. An invalid style is an error naming `mode-style` |
| `word-separators` | The characters that end a word for copy mode's word movements, besides blanks (default tmux's, ``!"#$%&'()*+,-./:;<=>?@[\]^`{\|}~``); at most 256 bytes |
| `status` | `"on"` shows the [status bar](#status-bar), `"off"` hides it. tmux's `2` to `5` are not supported |
| `status-position` | `"bottom"` or `"top"`: the terminal row the bar takes |
| `status-interval` | Seconds between the bar's ticks, `0` to `86400`; `0` ticks once |
| `status-style` | The bar's style (see [Styles](#styles)) |
| `status-left`, `status-right` | Status formats drawn at the bar's left and right |
| `status-left-length`, `status-right-length` | The most cells `status-left` and `status-right` take, `0` to `32767` |
| `window-status-format`, `window-status-current-format` | Status formats of a window's entry in the bar's window list; the session's active window uses the second |
| `window-status-separator` | Status format drawn between two entries of the window list |
| `wrap-search` | Whether a copy-mode search that reaches one end of the copy goes on from the other, back to where it began (default `true`); with `false` it fails at the end. See [Copy mode](#copy-mode) |
| `copy-mode-match-style` | The style of the search matches on show in copy mode (default `"bg=cyan,fg=black"`): its colours and attributes replace the cells' own, and the selection is drawn over it. An invalid style is an error naming `copy-mode-match-style` |
| `copy-mode-current-match-style` | The style of the search match at the copy-mode cursor (default `"bg=magenta,fg=black"`), as `copy-mode-match-style`. An invalid style is an error naming `copy-mode-current-match-style` |

**Output cost.** A pane's output is fed to the terminal in turns of bounded
work, the longest about 1.5 ms at 500×200 in a release build. Panes, keystrokes
and commands share the server and take turns, so expensive output (for example
`CSI n b`, REP, repeated) holds anything else up for at most a turn at a time,
while its own pane takes as many turns as it needs. The program is held back by
its terminal: at most one read (64 KiB) per pane waits to be fed. Memory stays
bounded. See
[terminal emulation](architecture.md#terminal-emulation-flummux-term-behind-our-own-trait).

### The environment of panes

A pane starts with the server's environment, which is that of the command that
started the server, plus `TERM`, `PWD`, `FLUMMUX` and `FLUMMUX_PANE`. Five
variables come from you instead: `SSH_AUTH_SOCK`, `SSH_CONNECTION`, `DISPLAY`,
`WAYLAND_DISPLAY` and `XAUTHORITY` are those of the client that created the
session or attached to it last. So after you log in again over SSH and run
`flummux attach`, `git push` in a new window reaches the new login's SSH agent.

- A client that `switch-client -t`, `next-agent` or a choice in `choose-tree`
  moves to another session attaches to it, and gives it the variables it was
  started with.
- A variable that this client does not have is not set in the pane, even if the
  server has it. An empty one is empty.
- Each session has its own. They hold for every pane, window and respawn from
  then on, and stay when the client detaches.
- A program that is already running keeps the values it started with.
- A command that neither creates a session nor attaches a client changes nothing,
  such as `flummux new-window` from another shell, or `flummux new -A -d` for a
  session that exists.
- A session that an agent created has the server's values until a person
  attaches to it.

This is tmux's `update-environment` with a fixed list.

### Messages

`display-message`, an error of a key binding, a reload's result, a bell under
`visual-bell`, the line of `flummux new -P` and the config's warnings all show
as messages on a client's screen. `[options.message]` says how:

```toml
[options.message]
type = "box"
position = "bottom-right"
display-time = 2000
```

**Upgrading.** `display-time` used to be an `[options]` entry. It is now under
`[options.message]`, and a config that still has it under `[options]` fails to
load with ``unknown field `display-time` ``. Move the line to fix it.

`display-message` can change each of the three for one message, with `-T`, `-P`
and `-d`, and so can an agent, for at most a minute (see
[the MCP guide](mcp.md)). A message from an agent says so, in its box's title or
at the start of its line:

```sh
flummux display-message -T box -P bottom-left -d 5000 "Build done"
```

**Boxes.** With `type = "box"` a message shows in a box titled `Message`, drawn
over the panes at `position`. The box is at most half as wide as the terminal,
or 24 columns if that is more, and wraps its text at words; it is wider only
when it would otherwise be too tall. Text past 1024 characters is cut and ends
in `…`. Every position but `center` keeps clear of the status bar; `center` is
the middle of the whole terminal, the bar included. The box takes no input:
what you type and paste reaches the pane or runs its binding as if the box were
not there, the cursor stays where it was, and typing does not close the box. It
goes when `display-time` is over. With `display-time = 0` it says
`any key closes` on its bottom edge, and the next key or paste closes it and
still does what it does without the box.

Each position has its own stack of boxes, touching edge to edge. The newest
sits at the top or bottom edge you chose. Older boxes follow below it at the
top and above it at the bottom. At `center` the newest box is centred on the
whole terminal and older boxes follow below it. Each box keeps its own time.
When one closes, the others close the gap. No key closes a timed box. A key
or paste that closes an untimed ordinary box closes all such boxes together.

**Lines.** With `type = "line"` a message shows as in tmux: on one row, in
reverse video, cut at the terminal's width. The row is the status bar's, or the
bottom one when there is no bar. `position` is then ignored. The next key or
paste takes the line down, even before `display-time` is over, and still does
what it does without the line. Escape and the prefix count as keys; host focus
reports and mouse events do not, for a box or a line. A new line can replace
an older ordinary line. A visible warning keeps the line until it is
dismissed.

**When there is no room.** Each client can show up to eight message boxes,
including warnings, across all positions. When a stack is too tall, the
oldest ordinary box there goes first. At the eight-box limit the oldest
ordinary box anywhere goes first. Only another warning can push out the
oldest warning. If warnings leave no room for a new ordinary message, all
the boxes stay and the new message falls back to the line.

A box too large to fit on its own also falls back to the line. After a
resize or a change to the status bar, it keeps the rest of its display time.
If the boxes still fit individually but the stack is too tall, older ordinary
messages go away first and displaced warnings fall back to the line.

The line is separate from the eight boxes. A message can take it if it is
free or holds an older ordinary message. An ordinary message sent to the
line, directly or as a fallback, is dropped if a warning holds the line.
Where they overlap, boxes cover an ordinary line and a warning line covers
the boxes.

**Warnings.** What the config warns about shows on the first client that
attaches to a new server, and on the client that reloaded the config with a key
or confirmed an agent's reload. It has the same `type` and `position` but stays
until a key, whatever `display-time` is. Warning boxes are drawn over ordinary
messages, even where two stacks overlap. Each key closes one warning box,
newest first, and does nothing else. The prefix alone leaves the box up, and
the key after it closes the box without running its binding. A paste is
swallowed whole and leaves the box up; the mouse passes. A warning shown as a
line lets its dismissal key through to the pane or binding. Up to eight more
warnings can wait for the line. The newest waiting warning gets it next.

**Prompts.** The confirmation, rename and search prompts are drawn over messages
and get what you type first, so a message neither hides a prompt nor holds one
back. One shows at a time, and the others wait for it to end. They go where
`position` under `[options.prompt]` says, or in the middle when they do not fit
there. Prompts, messages and an agent's
[questions](mcp.md#asking-you-a-question) are drawn over a `choose-tree` tree
too. A prompt or a question over it takes the keys until it ends, and the tree
is then as you left it. For half a second after the prompt or question goes,
however it ended, the tree does nothing with the keys it takes, so a key meant
for the box above never chooses a line. Keys after the prefix, and in a table
entered with `switch-client -T`, still run their bindings, and the mouse works
as before. After a question that you did not end yourself, such as one the agent
withdrew, what you type goes nowhere, not to a tree either, until you have typed
nothing for half a second. A warning's box or a prompt that is up meanwhile
still takes its keys. Once you close the last warning box over a tree,
the next key goes to the tree. The mouse passes a prompt
and a warning's box, but a tree under either still takes it, and does nothing
with it until the box is gone. Under any other message the tree gets its keys
and the mouse as if the message were not there.

### Notifications

flummux can tell you, outside its own screen, that an agent waits for you or has
finished, and, if you allow it, what a program in a pane wants to tell you. There
are three ways, in any combination, and by default only the bell
is on. For example, to have WezTerm, foot or Ghostty show a desktop notification
in place of the bell:

```toml
[options.notifications]
terminal = "osc777"
bell = false
```

- `terminal`: each attached client writes one escape sequence to its terminal,
  which shows a desktop notification.
- `command`: the server runs a program, once for each notification, however many
  clients are attached, or with none.
- `bell`: each attached client's terminal rings, for news of agents only.
  `bell-action` and `visual-bell`
  are about the bells of windows and change nothing here.

Only the config file sets these options. An agent cannot change them, not with
`set-option` either.

**Which sequence.** Choose one that your terminal supports. flummux never sends
two, because some terminals would show the notification twice.

| `terminal` | Terminals |
|---|---|
| `"osc9"` | iTerm2, WezTerm, kitty, Ghostty, foot. It has no title of its own, so the title comes before the text: `TITLE: TEXT` |
| `"osc99"` | kitty, foot |
| `"osc777"` | WezTerm, foot, Ghostty |

Alacritty shows none of them: use `command`. Inside tmux none of them reaches
your terminal: use `command` or the bell. In `osc9` and `osc777` a `;` in the
title or the text is written as `,`, because terminals cut the text at it. A
client whose terminal has stopped reading keeps the latest 8 notifications.

**What you are told.** For news of an agent the title is `An agent waits for you`
or `An agent has finished` (for a program, see below). The text names the agent and the window of its pane, and
for a wait what the agent asks:

```
agent 3 claude in work:1 asks: Where should this build go?
agent 3 claude in work:1 asks to run pane.kill
```

The number is the one the server gave the agent, and the name and the question
are the agent's own words. The second line is a
[confirmation](#agent-policy), which names the [kinds](#kinds-and-their-defaults)
only. An agent that said that it waits, or has finished, is named with nothing
after it. With several agents in a pane, such a report names the one connected
longest, as [`pane_agent`](#formats) does, even if another of them made it; a
question or a confirmation names the agent that asks. The text is one line of at
most 256 characters: a longer one is cut and ends in `…`, a control character is
a space, and any other hidden character is U+FFFD.

**When.** You are notified of an agent when it begins to wait for you: it asks a
[question](mcp.md#asking-you-a-question), you have to confirm what it does, or it
[reports](mcp.md#what-an-agent-is-doing) `waiting`. An agent that waits already
gives no second notification. You are also notified when it reports `idle` after
`working` or `waiting`, whether or not you can see its pane, or, if a question or
a confirmation of it is still open then, when that ends. An agent that
disconnects has not finished.

A question asked while you can see the agent's pane in flummux gives no
notification, even if you are in another application. flummux
[answers it `pane-visible`](mcp.md#asking-you-a-question) at once and no box
opens: the agent is told to ask in its own session, and you are told that it
waits only if it then reports `waiting`.

A question or a confirmation that comes while no client is attached, or is too
long to show, gives no notification either: it ends at once, and the agent is
told why. So while you are detached, `command` runs only when an agent reports
that it waits or has finished or, with `allow-programs`, when a program notifies
you.

With `when = "unfocused"`, nothing is sent in any way while the terminal of an
attached client, whatever session it shows, has said that it has focus. What was
held back is not sent later. A terminal that has not said does not hold anything
back. Many say it only when it next changes, so the first notification can come
while you look, and a terminal that never does notifies you every time. Inside
tmux, flummux hears of focus only with tmux's own `focus-events` on.
`when = "always"` notifies you whatever has focus.

To know the focus, flummux asks each client's terminal to report it once the
first agent has connected to the server, if `when` is `"unfocused"` and any of
the three ways is on. With `allow-programs = true` and `terminal` or `command`
set, it asks from when the client attaches, without an agent. The client's input is then decoded into keys until it
detaches, and an Escape is held for at least 1 ms (see
[escape-time](#escape-time)). `focus-events` still decides whether panes are
told.

**Programs in panes.** A program can ask its terminal for a desktop notification
with an escape sequence. By default flummux drops these, as tmux does. With
`allow-programs = true` it passes them on through `terminal` and `command`, so
set at least one of the two:

```toml
[options.notifications]
allow-programs = true
terminal = "osc777"
```

It reads three sequences, each ended by BEL or `ESC \`. `terminal` need not name
the one the program uses.

| Sequence | What is read |
|---|---|
| `ESC ] 9 ; TEXT` | The text. If its only or first field, up to a `;`, is a whole number (`9;4;1;50`, `9;12`), it is a ConEmu command, such as a progress report, and is ignored |
| `ESC ] 777 ; notify ; TITLE ; TEXT` | The title, up to the next `;`, and the text, which may be missing |
| `ESC ] 99 ; METADATA ; TEXT` | kitty's. Parts, base64, title and body are read. Buttons, icons, sounds and the other keys are ignored, and a query gets no answer |

The title you see is always `A program notifies you`. The text names the window,
then gives the program's title and text, cleaned and cut as an agent's is:

```
program in work:1: Build: 5 tests failed
```

`when` applies as it does to agents. No bell rings: a program that wants one
sends it, and [`bell-action`](#options) decides about that. Each pane sends at
most 5 notifications in any 60 s, and the rest are dropped.

Turn it on only if you accept that anything a pane shows can then notify you with
words of its choosing, a file you print and a remote host's output included.
[`[agents]`](#agent-policy) does not judge it. An agent's host that sends
notifications of its own then adds them to those flummux sends about the agent.

**The command.** The title and the text are its last two arguments, after those
you wrote. No shell reads them, so nothing an agent or a program says can run. For a script,
have the shell take them as `"$1"` and `"$2"`, and never put them into the script
itself:

```toml
[options.notifications]
command = ["sh", "-c", 'printf "%s: %s\n" "$1" "$2" >> notifications.log', "sh"]
```

The program is looked up in the server's `PATH` and runs in your home directory.
Its environment is that of a [command in the status
bar](#commands-in-the-status-bar). Its output is discarded, and one that cannot
start is in the server's log. Its process group is killed 10 s after it started,
once it has printed 64 KiB, or when the server stops. That includes a process it
left in the background, for as long as that holds the command's standard output,
so one meant to stay sends its output elsewhere. While the command runs, other
users of the machine may be able to see its arguments, an agent's question or a
program's text included.

**Over SSH** the command runs on the machine where the flummux server runs, so
`osascript` or `notify-send` there does not reach your own desktop. The bell or a
sequence does, if your terminal supports it.

The config guide has [recipes](config-guide.md#tell-me-when-an-agent-needs-me)
for macOS and Linux.

### Window names and titles

A window is named after the program its first pane started. While
`automatic-rename` is on, a window nobody has named then takes the name of its
active pane's foreground command (what `pane_current_command` reads), made
visible: letters, digits, ASCII punctuation and spaces stay, every other
character becomes U+FFFD, and the name is at most 32 characters. A name that
cannot be read, or is empty, leaves the window's name as it is. The command is
looked up 500 ms after the window's active pane prints or the active pane
changes, and again at most every 500 ms while it keeps printing; while nothing
prints the server does no work for this. `rename-window`, from a key, the
command line or an agent, turns it off for that window for good, unless
`allow-rename` is on and a program sends an empty `ESC k` name (below), and
`automatic-rename = false` stops every window changing name by itself. A
reload that turns it on again resumes it for the windows nobody named.

`prefix ,` and `prefix $` (or any key bound to `rename-window` or
`rename-session` with no `NAME`, in `[actions]`, `[bindings]`, `[root-bindings]`
or an `if-pane-command` branch) open a prompt on the client that pressed the
key: a box titled `Rename window` or `Rename session`, holding the current name,
with the cursor after it. Type to add characters (at most 64 bytes; control,
bidirectional and zero-width characters are never inserted), Backspace removes
the last, `C-u` clears the line, Enter renames and Escape, `C-c` or `C-g`
cancel. While the prompt is up every key is decoded, so a key or character split
across two reads still reaches it whole, and a lone Escape cancels once
`escape-time` has passed. Keys that arrive in the same read after the Enter or
the cancel act as if typed on their own; a `choose-tree` tree under the prompt
does nothing with those it takes (see "Prompts" under [Messages](#messages)).
Arrow keys and other escape sequences are ignored, and so is a character the box
would have no room for on the screen. Nothing typed reaches a pane and no
binding runs while the prompt is up, a paste is swallowed whole, and the mouse
and focus reports pass as for every prompt, though a `choose-tree` tree under it
still takes the mouse, which then does nothing. The box goes where `position`
under `[options.prompt]` says. The prompt has no time limit and ends, renaming
nothing, when its client detaches or the screen has no room for it when it opens
or after a resize. When there is no room, a [message](#messages) says `the
screen is too small for the rename prompt`, and for a prompt opened while there
are already eight prompts and trees, shown and waiting, it says `too many boxes
are waiting for the rename prompt`; the search prompt says the same with `the
search prompt`. Enter with text renames the window or session the prompt was
opened for (what `-t` named, or what the client was looking at), as you, even if
the window you are looking at has changed since; a refusal (a duplicate or
invalid session name, a target that has gone) shows as a message. Enter with an
empty line renames nothing. The copy-mode search prompt is the same box (see
[Copy mode](#copy-mode)), which starts empty and searches on Enter; these are
the only prompts flummux has; there is no general `command-prompt`.

`allow-rename = true` lets a program name its window: `ESC k NAME ESC \` (or
ended by BEL) renames the window of the pane that wrote it, made visible as
above, and turns `automatic-rename` off for it; an empty name turns it back on.
Whatever `allow-rename` says, flummux never prints a name string (a divergence
from the alacritty baseline: see [terminal
emulation](architecture.md#terminal-emulation-flummux-term-behind-our-own-trait)),
and at most 1,024 bytes of one are kept. A stray `ESC k` with no end hides the
output after it until the next escape sequence. `OSC 0` and `OSC 2` set only
the pane's title (`#{pane_title}`), never the window's name.

`set-titles = true` has the server send each attached client the title its
terminal should show: `set-titles-string` for the pane that client is looking
at, with values escaped as `-F` escapes them, every bidirectional or zero-width
character made U+FFFD, and at most 1,024 bytes. It is sent when it changes. The
client saves the terminal's own title (`CSI 22 ; 0 t`) before setting the
first, sets titles with `OSC 0`, and restores the saved one (`CSI 23 ; 0 t`)
when it leaves. Saving and restoring use xterm's title stack: a terminal that
keeps none ignores both, and the last title flummux set stays. A client that is
never sent a title touches none of this.

### The cursor's shape

A program chooses the shape of its cursor (block, underline or bar) and
whether it blinks with `CSI Ps SP q`, as Neovim, fish and shells in vi mode do
to tell insert mode from normal mode, and the blink alone with `CSI ? 12 h` and
`CSI ? 12 l`. Your terminal shows what the active pane's program asked for, and
its own cursor for a pane that asked for nothing, in copy mode and in the
rename and search prompts. When the client leaves it gives the terminal its
default cursor back, if it ever changed it. A program that ends without
restoring the cursor leaves its shape in the pane, as in tmux, even across
`reset` and `respawn-pane`, which end only its blink; `printf '\033[0 q'`
brings the default back.

### Styles

Comma- or space-separated words, as in tmux: `fg=C`, `bg=C`, `default`,
`none`, `bold`, `dim`, `italics`, `underscore`, `blink`, `reverse`, `hidden`,
`strikethrough`. A colour is `default`, one of the eight names (`black`, `red`,
`green`, `yellow`, `blue`, `magenta`, `cyan`, `white`), `bright<name>`,
`colourN` or `colorN` (0 to 255), or `#rrggbb`. An unknown word is an error.
`no` before an attribute word clears it (`noreverse`, `nobold`). The same words
make a format's `#[STYLE]` (see [Formats](#formats)), where a `#` starts a
sequence: a `#rrggbb` colour is written `##rrggbb` there.

### Border lines

| Value | Characters |
|---|---|
| `single` | `│─┼├┤┬┴┌┐└┘` |
| `double` | `║═╬╠╣╦╩╔╗╚╝` |
| `heavy` | `┃━╋┣┫┳┻┏┓┗┛` |
| `simple` | `\|-+`, `+` at every junction |

### [user-options]

A table of named strings, which formats read as `#{@name}` and expand as
formats with `#{E:@name}` (see [Formats](#formats)). A name is 1 to 64 ASCII
letters, digits, `-` or `_`; a value is a string of at most 1024 bytes; there
are at most 256. Breaking a rule is a config error at `[user-options] NAME`
(`a user option name is 1 to 64 letters, digits, - or _`, `longer than 1024
bytes`), or at `[user-options]` for `at most 256 user options`. A value need
not be a valid format (`#1e1e2e` is a colour); only an `E:` of it fails.
`$NAME` in a value is replaced when the config is read (see [Environment
variables](#environment-variables)); the 1024 bytes are those of the value as
written. A reload replaces the table whole.

```toml
[user-options]
accent = "#89b4fa"
where = "#[fg=#{@accent}]#S#[default]:#I.#P"
```

#### A session's own options

`set-option` gives one session a user option of its own, or turns its
`destroy-unattached` on, while the server runs, from a shell, a key or an agent.
A script can tag the sessions it creates and find them again in a listing:

```sh
flummux set-option -t '$3' @picker-ephemeral 1
flummux list-sessions -F "$(printf '#{session_name}\t#{@picker-ephemeral}')"
```

The listing prints `1` after the tab for session `$3` and nothing for the
others.

- **Which value shows.** Every format that shows something of a session (the
  listings, `display-message`, `choose-tree`, the status bar and
  `set-titles-string`) reads the session's own value first, then the one of
  `[user-options]`, then nothing. An empty value is a value, so it hides the
  config's. `set-option -u @NAME` removes the session's value, and the config's
  shows again. There is no form that sets a value for every session: that is
  `[user-options]`.
- **Names and values.** A name follows the rule above, else `invalid user option
  name "@a.b": 1 to 64 letters, digits, - or _ after the @`. A value is at most
  1024 bytes, else `the value of @x is longer than 1024 bytes`, and is kept
  exactly as given: it is never expanded as a format, not even by `E:`. A
  session holds at most 256, counted apart from the config's, else `a session
  holds at most 256 user options`. A refused command changes nothing.
- **How long it lasts.** The options belong to the session: they stay when it is
  renamed and when the config is reloaded, and go when it ends. A new session
  starts with none, also under the name of one that had some. A pane moved to
  another session with `join-pane` or `break-pane -s` shows that session's.
  Nothing is written to disk.
- **In a style.** A value used in a `#[…]`, as in `#[fg=#{@accent}]`, must make
  a valid style there. It may hold more style words: `red,bold,bg=blue` also
  sets the attribute and the background. A value that makes no valid style (here
  `nope`, or the empty value) is an error when the format is expanded: `invalid
  style #[fg=nope]: unknown colour "nope"`. A listing then fails whole and
  prints nothing, for the other sessions too.
  `flummux list-sessions -F '#{session_name} #{@accent}'` shows which session
  holds the value.

In a binding the name and the value's length, and that `destroy-unattached` is
`on` or `off`, are checked when the config loads, so this is refused:

```toml-invalid
[bindings]
"T" = "set-option status off"
```

##### destroy-unattached

`set-option [-u] [-t SESSION] destroy-unattached on|off` makes `SESSION`, or
the current one, end as `kill-session` does once no client shows it. Its value
is `on` or `off`, and the default is off. `-u` turns it off, as `off` does.
Any other value is an error: `destroy-unattached must be on or off, not "yes"`,
and a missing one is an error too, where tmux toggles. There is no form for
every session and no `[options]` entry: `new -d` and every agent's session are
detached when they start, so they would all end at once.

- **When it ends the session.** When its last client detaches, hangs up, is
  dropped for not reading, or moves to another session (`switch-client -t`,
  `next-agent` or a choice in `choose-tree`), and at once when
  `on` is set for a session nobody shows. A last client that detaches prints
  `[detached (from session NAME)]`; one that moves is told nothing. A client that leaves while another still shows the
  session leaves it as it is.
- **Not counted.** The option does not count towards the 256 of a session's
  user options.
- **Not taken from tmux.** `keep-last` and `keep-group` are not taken, as
  flummux has no session groups.
- **Before anyone can attach.** `new -d` followed by `set-option …
  destroy-unattached on` ends the session before anyone can attach to it.
- **Agents.** An agent's `on` is also checked as `session.kill`, and so is an
  agent's detaching a client of such a session or moving one to another
  session. When the session
  would end, the agent's setting is checked again, and the session stays if
  the answer is not a plain yes. A setting you made, or confirmed, is yours:
  nobody can be asked once the last client has left.
  When your policy asks about the detach or the move but allows
  `session.kill`, the prompt still says that the session ends, on the line of
  the last client to leave. It does not say so when another client would still
  show the session, or when the agent's setting would no longer end it.

For a picker that runs as the terminal's command, see the recipe in the
[config guide](config-guide.md#an-ephemeral-session).

### Status bar

With `status = "on"`, every attached client shows a status bar on one row of
its terminal: the last (`status-position = "bottom"`) or the first (`"top"`).
The panes are laid out in the rest. A session is sized from its attached
clients' terminals less that row, as `window-size` says, so a program in a
full-window pane on an 80×24 terminal sees 80×23. A client whose terminal has 1 row shows no
bar and keeps the row for the window. With `status = "off"` the panes have the
whole terminal.

The bar's row holds, left to right:

- `status-left`, cut to `status-left-length` cells (or the terminal's width);
- the window list, in the columns between the two sides;
- `status-right`, cut to `status-right-length` cells (or the columns the left
  leaves), ending at the last column.

Every cell the three leave is a space in `status-style`. Each part's text
starts in `status-style`, and `#[default]` in it returns to that style.

The window list has one entry per window of the session, by index: the
session's active window expanded from `window-status-current-format`, every
other from `window-status-format`, with `window-status-separator` between two
entries. When the list is wider than its columns, it is shifted just far
enough to keep the current window's entry in view, and a `<` takes the list's
first cell when entries are hidden on the left, a `>` its last cell when they
are hidden on the right. A wide character cut at the edge of a part or of the
list shows as a space.

`status-left` and `status-right` are expanded against the active pane of the
session's active window, each window's entry against that window's active
pane, and the separator against the session's active pane, so every
[format variable](#formats) is available. All clients of a session see the
same bar, each laid out at its own width. The five format options are
[status formats](#status-formats).

The bar reads directories only when one of its formats names
`pane_current_path`, itself or through the user options its `#{E:@name}` expand;
an `E:` of an option that does not reach it reads none. When it does, the bar
reads the directory of the active pane of every window of the session each time
it is expanded. On macOS a directory on a network mount that does not answer
holds the server until it does, so leave the variable out of the bar if you work
on such mounts.

A part whose expansion fails (past a bound, an `E:` of a user option that is not
a format, or a user option that makes no valid style) shows the error's text
instead, in `status-style`. The parts of one bar share 65,536 steps; past them,
the parts left show `format expansions take more steps together than their
budget`. They also share 262,144 bytes; past them, `format expansions write more
bytes together than their budget`.

**When it is drawn.** The bar is expanded again, and drawn if it changed,
whenever a command has run, a `#()` command has finished, the local time has
been read, the config has been reloaded, the program in another window's active
pane has changed a title that `window-status-format` shows, an agent has come to
a pane, left it or changed its state there while one of the five formats names
`pane_agent`, `pane_agent_state`, `pane_agent_since` or `window_agent_state`
(directly or through an `E:`), or the session is redrawn anyway (a shown pane prints, a client resizes). Besides, while the bar
is on and a client is attached, the server ticks: at once when the first client
attaches or the config is reloaded, then every `status-interval` seconds (`0`:
the first tick only). Each tick reads the local time and starts the
[`#()` commands](#commands-in-the-status-bar). A change that redraws nothing,
such as `history_size` growing in a window that is not on show, shows when the
bar is next expanded for another reason: at the next tick at the latest, unless
`status-interval` is `0`.

**Messages.** While the bar is on, a [message](#messages) shown as a line takes
the bar's row, over the bar, as in tmux. Boxes, a message's or a prompt's, keep
clear of the bar at every position but `center`, which is the middle of the
whole terminal, the bar included. `choose-tree`'s tree fills the rest of the
terminal and leaves the bar in sight.

**Mouse.** With [`mouse = true`](#mouse) and the bar at the top, pointer
positions are moved up a row, so clicks, drags and the wheel hit what is drawn
under the pointer. A left click on a window's entry selects that window and
the wheel over one steps to the previous or next window (see [mouse](#mouse));
any other press, a motion, or the wheel elsewhere on the bar's row does
nothing. A press there ends any drag. A drag or a release on the bar's row
is acted on at the nearest window row, so a border drag or a program's grab
ends normally. With `mouse = false` nothing on the bar takes the mouse, and
positions are still moved up a row for the programs.

**Reloading.** A reload applies every status option at once. Turning the bar
on or off, or moving it, refits every session with an attached client (its
panes are told their new size) and redraws every client in full. It restarts
the ticks and forgets the output of `#()` commands no format names any more.

**Agents** see nothing of the bar: it is drawn in clients' frames only, and no
tool reads it. A tool can change what its formats show, such as a window's name
or an option of the session (`set-option`), but not the formats: only the config
file sets the status options, and an agent's `source-file` always asks a person
first (see [Agent policy](#agent-policy)), so no agent can put a `#()` in the
bar.

**Differences from tmux.**

- `status` is `"on"` or `"off"`; the extra rows of `2` to `5` and
  `status-format` are not built, nor are `status-justify` and the
  `status-left-style`, `status-right-style` and `window-status-*-style`
  options. Style an entry with `#[…]` in its format.
- The current window's entry is not underlined by default (tmux sets
  `window-status-current-style` to `underscore`).
- The default `status-right` shows the pane's title, in quotes, only when the
  pane's program has set one; tmux starts a title as the host name and also
  shows a marker from `window_bigger`, which flummux does not have.
- Window bell and activity flags (`#`, `!`, `~`) are not built.

## Paste buffers and the clipboard

The server keeps paste buffers, as tmux does: text waiting to be pasted into a
pane. They are the server's, not a session's, so they survive detaching,
reattaching and `source-file`, and go when the server stops. Copy mode fills
them from what you select (see [Copy mode](#copy-mode)), `set-buffer` writes
them, and so, under `set-clipboard = "on"`, does a program in a pane.

- A buffer is automatic, named `buffer0`, `buffer1` and so on in the order
  they are added (skipping a name in use), or named with `-b` by whoever wrote
  it. A name follows a window name's rules: 1 to 64 bytes, with no control,
  bidirectional or zero-width character. A name that breaks them is refused
  with `invalid buffer name: "..."`. `set-buffer -b buffer7 ...` makes a named
  buffer, though its name looks automatic.
- Buffers are ordered by their last write, newest first. A command that names
  no buffer (`paste-buffer`, `delete-buffer`, `set-buffer -a` and
  `set-buffer -n`) uses the newest automatic buffer. With none, `paste-buffer`
  does nothing, `set-buffer -a` adds one, and the others fail with `no
  buffer`. A name that is not a buffer's is `unknown buffer: NAME`, except to
  `set-buffer` without `-n`, which makes it. Writing an automatic buffer's
  text with `-b` keeps it automatic. Renaming makes a buffer a named one and
  leaves its place in the order.
- A buffer holds UTF-8 text of at most 1 MiB (1,048,576 bytes). A write or an
  append past it fails with `buffer too large: N bytes, at most 1048576` and
  changes nothing. At most `buffer-limit` automatic buffers are kept: adding
  one past it deletes the oldest. Named buffers do not count, and there are
  at most 256 of them: making the 257th fails with `too many named buffers:
  at most 256; delete one with delete-buffer`. One agent may hold at most 64
  of them, counted by the agent that wrote each: an agent's 65th fails with
  `too many named buffers for one agent: an agent may hold at most 64;
  delete one with delete-buffer`, so that no agent can take every name from
  people and other agents. Agents together may hold at most 192 named
  buffers written by an agent, counted over every agent that wrote one,
  connected or not, so that 64 names are always left for people: an agent's
  write past it fails with `too many named buffers written by agents: agents
  may hold at most 192, the other 64 are kept for people; delete one with
  delete-buffer`. A buffer counts as written by an agent until a person
  writes text to it, set or appended, or renames it, and then it is the
  person's (see [Policy](#kinds-and-their-defaults)), so a person's command
  never adds to what agents hold. A write that raises neither count, such as an agent
  rewriting its own buffer, never fails on them. A person's commands keep
  the full 256.
- `prefix ]` pastes the newest automatic buffer (`paste-buffer -p`) and
  `prefix -` deletes it (`delete-buffer`). `list-buffers` is a read, so no
  key can run it.

**Pasting.** `paste-buffer` types the buffer as typing does: through the
pane's input queue, so a pane whose queue cannot take all of it refuses it
whole with `pane %N is busy`, keeping the buffer even with `-d`, and a pane
scrolled back into its history returns to live output. A paste that would
type nothing, such as a buffer of linefeeds pasted with an empty separator,
does nothing, sending no bracket markers either, and keeps the buffer even
with `-d`: `-d` deletes only a buffer whose text was queued. Each linefeed is typed
as a carriage return, the Enter key, unless `-s` or `-r` says otherwise. With
`-p`, when the pane's program has turned on bracketed paste (mode 2004), the
text is sent between `ESC [200~` and `ESC [201~`, so the program can tell a
paste from typing.

Each other C0 control character and DEL in the text is typed as visible text,
as in tmux: `^` and a letter or sign, so `^[` for an escape, `^C` for Ctrl-C and
`^?` for DEL. Tab, carriage return, bell, backspace and the C1 control
characters (U+0080 to U+009F) are typed as they are, also as in tmux. So text
that an agent or a program put in a buffer cannot send an escape or Ctrl-C, and
cannot end a bracketed paste early and have the rest run as typed commands.
Where the paste is not bracketed, the characters typed as they are still act
as keys, and a line end still runs a command. `-S` types the other control
characters as they are too, an `ESC [201~` in the text included, which then
ends a bracketed paste early; a linefeed is still replaced unless `-r` is
given. The separator is typed as given, with or without `-S`.

**The host clipboard.** flummux sets the clipboard of the terminal you run it
in with OSC 52 (`ESC ] 52 ; c ; BASE64 BEL`). Most terminals support it, some
only once it is turned on in their settings, and one that does not ignores
it. `set-clipboard` says who may set it:

| `set-clipboard` | `set-buffer -w` | A program in a pane |
|---|---|---|
| `"external"` (the default) | sets it | is ignored |
| `"on"` | sets it | sets it, and adds a buffer |
| `"off"` | writes the buffer only | is ignored |

`set-buffer -w` sends the buffer's whole text, after an append everything it
holds. From a key it goes to the client that pressed the key, and from the
command line to the client `display-message` would show on (none attached:
nothing is sent, and the buffer is still written). An agent's goes to the
attached client you used most recently, or, when you are asked to confirm it,
to the client you confirm it on; it fails with `no client attached` when
there is none, and needs `client.clipboard`, which is denied by default. When
several reach a client faster than it can write them, it writes only the
newest.

Under `on`, a program in a pane sets the clipboard by writing
`ESC ] 52 ; SEL ; BASE64`, ended by BEL or `ESC \`, as Neovim's OSC 52
clipboard does. The
text becomes the newest automatic buffer, written by nobody, so `prefix ]`
pastes it, and goes to the host clipboard of every client attached to the
pane's session whose current window holds the pane. `SEL` is accepted and not
acted on: the host is always sent `c`. A query (`?`) is never answered, so a
program cannot read what you copied. An empty payload, one that is not base64
or not UTF-8, and one that fills the 64 KiB flummux reads of an OSC sequence,
which may have been cut short, are ignored: at most 49,149 bytes of text get
through. `on` lets anything a pane shows set your clipboard and what your next
`prefix ]` pastes: a program you run, one an agent started, a file you print,
a remote host's output. See
[What the policy does not cover](#what-the-policy-does-not-cover).

**Differences from tmux.**

- A buffer name follows a window name's rules; tmux takes any string.
- A buffer holds at most 1 MiB, and there are at most 256 named buffers.
- `set-buffer -n` with `DATA`, `-a` or `-w` is an error naming the conflict,
  not ignored.
- A paste that would type nothing sends nothing, not even bracket markers,
  and `-d` keeps its buffer; tmux sends the markers around nothing and
  deletes the buffer.
- OSC 52 is always sent to the host: flummux reads no terminfo, so there is no
  `Ms` capability to look up.
- A program's OSC 52 query is never answered, and its selection parameter is
  not passed on.

## Agent policy

`[agents]` decides what AI agents may do through the agent interface, the MCP
bridge, `flummux mcp` ([how to set it up](mcp.md)), and refuses their processes
the `flummux` command line, which would get round it. It is not a sandbox: see
[What the policy does not cover](#what-the-policy-does-not-cover).

- A kind is a capability, spelled `object.verb`: the objects are `session`,
  `window`, `pane`, `client`, `config`, `server`, `buffer` and `agent` (`pane.zoom`,
  `pane.focus`, `config.reload`, `server.list`). A kind is not a command
  line. A command, key, mouse action or agent tool exercises one kind, and
  sometimes a second as a side effect;
  [the table below](#kinds-and-their-defaults) says which. A denial
  starts with the kind exactly as the lists spell it. Each kind's rule is the
  list it appears in (`allow`, `request` or `deny`), else its default: safe
  kinds are allowed, dangerous kinds (controlling a client, moving a human's
  focus, reading a pane the agent did not create, changing or closing such a
  pane or a window or session holding one, asking you a question, stopping the
  server, reading or
  changing a paste buffer it did not write, setting the system clipboard,
  reading what agents did) are
  denied. So
  `request` and `deny` can also tighten safe kinds.
- `flummux attach` without a name picks the session you created or attached to
  most recently. A session an agent creates counts as the least recent, so a
  bare attach does not land you in it while another session is alive. If it is
  the only session, a bare attach picks it.
- An agent is one bridge connection, and the server numbers agents in the order
  they first call a tool. A restarted bridge is a new agent and does not own its
  predecessor's panes. Every command an agent runs is logged at info level with
  the agent, its label, the kind, the target and whether it was allowed, denied
  (and why) or failed. `flummux list-agent-activity` shows the latest of it
  ([What agents did](#what-agents-did)). The label is the MCP client's own name, cut to 32
  characters, with every character that is not alphanumeric, ASCII punctuation
  or a plain space replaced by U+FFFD. An agent's `list-panes` shows each pane's
  creator and, while that agent is connected, its label.
- An unknown name is an error naming the name and listing the valid kinds. A
  kind in more than one list is an error naming both lists.
- `request` means the user must confirm. The agent's action puts a prompt on the
  client you used last (any input, or attaching), on any session. The prompt
  names the agent and the whole action, never cut. `y` allows that action
  once. An action too long to show in full in a prompt, or a prompt that does
  not fit your screen, is refused without asking. `n` or Escape refuses it,
  and so does no answer within `confirm-timeout`. With no client attached the
  action is refused at once. Prompts come one at a time, in the
  order the agents asked. The action is checked again when it runs, so a reload
  that now denies the kind, or a pane that has closed, refuses it, and so does
  a paste, or an append that sets your clipboard, whose buffer no longer holds
  the text its prompt showed, and a buffer command whose buffer name now
  names a different buffer (one that took the name while the prompt was
  up). A `display-message` or `detach-client` leaves out a client that has
  left the session by then, and fails if none of those you were asked about
  still shows it. The agent is
  told only that you refused, did not answer, or could not be asked. A paste
  never answers a prompt.
- `pane.input` is governed by `input`, not the lists; naming it in a list is an
  error. `input` is `"own-panes"` (the default), `"confirm"` (own panes allowed,
  others put a confirmation prompt on your client, as `request` does) or
  `"any"`. An agent types with the `send-keys` and `paste-buffer` tools. One call is judged once and
  typed whole, or refused with nothing typed. A refusal names the setting, like
  `([agents] input = "own-panes")`. A call may hold only so many items, and
  the bytes it types may not exceed what a pane's input queue holds: the bound
  is on the bytes typed, so a key counts as the bytes it sends, and the error
  for a call over either bound names it. A pane whose queue is full is busy:
  nothing was typed, and the call can be retried.
- `command-line` is `"deny"` (the default) or `"allow"`. Under `"deny"` the
  server refuses every `flummux` command, those that only read, `new` and
  `attach` included, from:
  - any process in a pane an agent created, even after the agent has gone.
    What you type there yourself is refused too, since it cannot be told from
    what the agent types, and so are programs there that call `flummux`, such
    as an editor plugin that moves between panes;
  - an agent's own processes in the pane it runs in, from its first tool call
    until its bridge ends. Your shell in that pane still works, but what the
    agent runs for you, such as a command after Claude Code's `!`, does not.

  The command fails with `command line refused: this process belongs to an
  agent's pane (%3); use the flummux MCP tools ([agents] command-line =
  "deny")`, or `this process belongs to agent 0`, and is logged without its
  arguments. A process the server cannot identify is refused while an agent
  has a pane or runs in one. Which process asks decides it, not
  `$FLUMMUX_PANE`. Keys work in every pane, and so does
  `flummux mcp`. If you start your agent from a shell inside a shell, or from
  inside another program such as an editor, that shell or program counts as the
  agent's while it is connected, and so do the commands an editor's plugins run.
  So does the shell where you run `flummux mcp` at a prompt by hand, and one
  whose job control was off (`set +m`) when you started the agent there, even if
  you turn it back on: only job control tells the agent from the shell. `"allow"`
  lets those processes run any command as you, and produces a warning.
- `config.reload` is denied by default and can only be put in `request`, never
  in `allow`: reloading can change the policy, so agents must never run it
  unconfirmed. Listing it in `allow` is an error. In `request` it is
  confirmed by the user each time, and the prompt shows the full
  path of every file it may read. Listing it in `deny` is accepted. It never produces a warning.
- `pane-limit` (default 32) is the most panes one agent may have created and
  still open at once. At the limit `session.new`, `window.new` and
  `pane.split` are denied with `agents may not own more panes at once than
  [agents] pane-limit allows` until it closes one. It bounds sessions and
  windows too, since each holds a pane. The count is per agent, and an agent
  is one bridge connection: each connection starts a new count, and the panes
  of an agent that has gone keep running. So it guards against one runaway
  agent, not against a host that reconnects or runs several bridges. `0` lets
  agents create none. The lists do not lift it, and no value means unlimited:
  to lift it in practice, set a large number such as `pane-limit = 1000`.
- An agent may start at most 5 highlights (`highlight-pane`, kind
  `pane.highlight`) in any 60 seconds, counted per agent, and so per bridge
  connection. A sixth is refused before any prompt
  with `agents may highlight at most 5 panes a minute`; the lists do not lift
  it, and refused or failed calls do not count.
- `confirm-timeout` (default 30000) is how many milliseconds you have to answer
  a confirmation prompt. The time starts when the prompt shows on your client,
  not when the agent asks, so a prompt waiting its turn behind another prompt
  is not timed until then; a message or a `choose-tree` tree holds none back. No
  answer in time refuses the action. It must be from 5000 to 600000 (5 seconds
  to 10 minutes).
- A kind in `allow` that is dangerous on any pane, `input = "any"` or
  `command-line = "allow"` produces
  a warning each time the config is loaded. Those kinds are every dangerous
  kind and the own-pane kinds (`pane.resize`, `pane.zoom`, `pane.scroll`,
  `pane.break`, `pane.join`, `pane.kill`, `pane.read`, `pane.highlight`, `session.kill`,
  `window.kill`, `session.rename`, `window.rename`, `window.layout`,
  `pane.swap`, `session.option`) and own-buffer kinds (`buffer.write`, `buffer.read`). For
  example `agents may run dangerous
  actions: pane.focus, client.detach (set warning = false in [agents] to hide
  this)`. `warning = false` turns it off. It is shown to you, and on screen it
  stays until you type a key (see [Messages](#messages)): a reload shows `Reloaded PATH; warning: …` on the client that
  ran it (or on the client that confirmed an agent's reload),
  `flummux source-file` prints each warning to stderr as `flummux: warning: …`
  and still exits 0, and when a server starts, the first client to attach to it
  shows `warning: …`. The client that starts a server also prints it to
  stderr, and the server logs it at start and on every reload.

### Kinds and their defaults

| Kind | Reached by | On a pane the agent created | On any other pane |
|---|---|---|---|
| `session.new` | `flummux new`, `flummux` with no command | safe: allowed | safe: allowed |
| `client.attach` | `flummux attach`, `flummux new` unless `-d`, also to a session `-A` found, `flummux` with no command, `switch-client -t` (`switchc`), choosing anything in another session in `choose-tree`, `next-agent` to a pane in another session | dangerous: denied | dangerous: denied |
| `client.detach` | `detach-client` (`detach`), the `detach-client` action, a client going away | dangerous: denied | dangerous: denied |
| `client.resize` | a client attaching, or its terminal changing size | dangerous: denied | dangerous: denied |
| `pane.input` | `send-keys` (`send`), `send-prefix`, the `send-prefix` action, `paste-buffer` (`pasteb`), the `paste-buffer` action, typing, the wheel in a full-screen program, mouse and focus reports passed to a program | governed by `input`, not by the lists | governed by `input` |
| `pane.split` | `split-window` (`splitw`), the `split-window` actions | safe: allowed (focusing also needs `pane.focus`; unzooming a pane the agent did not create also needs `pane.zoom`) | safe: allowed (same) |
| `window.new` | `new-window` (`neww`), the `new-window` action | safe: allowed (focusing also needs `window.focus`) | safe: allowed (same) |
| `pane.focus` | `select-pane` (`selectp`), `last-pane` (`lastp`), the `select-pane` actions, a click on a pane, a `split-window` that focuses the new pane, a `resize-pane -Z -t PANE`, a `join-pane` that focuses, `next-agent` to another pane | dangerous: denied | dangerous: denied |
| `window.focus` | `select-window` (`selectw`), `next-window` (`next`), `previous-window` (`prev`), `last-window` (`last`), the `select-window` actions, a `new-window` or `break-pane` that focuses its window, a `join-pane` that focuses, a click or the wheel on a window in the status bar, `next-agent` to another window | dangerous: denied | dangerous: denied |
| `pane.resize` | `resize-pane -U\|-D\|-L\|-R` (`resizep`), the `resize-pane` direction actions, dragging a border | safe: allowed | dangerous: denied |
| `pane.zoom` | `resize-pane -Z` (`resizep -Z`), the `resize-pane` `zoom` action, the `zoom-pane` agent tool, and a `split-window`, `resize-pane`, `kill-pane`, `break-pane` or `join-pane` that would unzoom (checked on each window it would unzoom) | judged by the panes the zoom hides or reveals, not by the pane it zooms. Zooming in: allowed when the agent created every pane the zoom hides (in a one-pane window, that pane). Zooming out: allowed when it created the zoomed pane | otherwise dangerous: denied |
| `pane.kill` | `kill-pane` (`killp`), the `kill-pane` action | safe: allowed | dangerous: denied |
| `pane.break` | `break-pane` (`breakp`), the `break-pane` action | safe: allowed (focusing the pane's window also needs `window.focus`) | dangerous: denied |
| `pane.scroll` | the mouse wheel over history, the `scroll-pane` agent tool, `copy-mode`, `send-keys -X`, the `copy-mode` actions, selecting with the mouse, a search in copy mode (also `pane.read`) | safe: allowed (the wheel scrolls history; it only moves the view) | dangerous: denied |
| `client.message` | `display-message` (`display`) without `-p`, `display-panes` (`displayp`), the `display-panes` action, `choose-tree`, the `choose-tree` actions, `flummux new -P` unless `-d`, for a session it created | dangerous: denied (text on a human's screen could pass for flummux's own) | dangerous: denied |
| `config.reload` | `source-file` (`source`), the `source-file` action | confirm-only: denied; may be put in `request`, never in `allow` | confirm-only: denied; same |
| `session.kill` | `kill-session`, `set-option destroy-unattached on` | safe: allowed when the agent created every pane in the session | dangerous: denied |
| `window.kill` | `kill-window` (`killw`) | safe: allowed when the agent created every pane in the window | dangerous: denied |
| `session.rename` | `rename-session` (`rename`), the `rename-session` action | safe: allowed when the agent created every pane in the session | dangerous: denied |
| `window.rename` | `rename-window` (`renamew`), the `rename-window` action | safe: allowed when the agent created every pane in the window | dangerous: denied |
| `server.kill` | `kill-server` | dangerous: denied | dangerous: denied |
| `server.list` | `list-sessions` (`ls`), `list-windows` (`lsw`), `list-panes` (`lsp`), `has-session` (`has`), `display-message -p`, the `list-sessions`, `list-windows` and `list-panes` agent tools | safe: allowed (ids, names, sizes, pane titles, foreground command names, process ids, history sizes and the agent that created each pane, not the text a pane shows) | safe: allowed (same) |
| `pane.read` | `capture-pane` (`capturep`), the `capture-pane` and `wait-for-output` agent tools, a search in copy mode | safe: allowed | dangerous: denied (a pane can show secrets) |
| `client.switch` | `switch-client -T` (`switchc`) | dangerous: denied | dangerous: denied |
| `buffer.write` | `set-buffer` (`setb`), `delete-buffer` (`deleteb`), the `delete-buffer` action, a `paste-buffer -d`, a copy in copy mode | safe: allowed on a paste buffer the agent wrote, and on a new buffer it names | dangerous: denied (a new automatic buffer is what `prefix ]` pastes) |
| `buffer.read` | `list-buffers` (`lsb`), `paste-buffer` (`pasteb`), the `paste-buffer` action | safe: allowed on a paste buffer the agent wrote (`list-buffers`: when it wrote every buffer, or there is none) | dangerous: denied (a buffer can hold what you copied, a password included) |
| `pane.join` | `join-pane` (`joinp`), `move-pane` (`movep`) | safe: allowed, beside any pane (focusing the moved pane also needs `pane.focus` and `window.focus`) | dangerous: denied |
| `window.layout` | `select-layout` (`selectl`), `next-layout` (`nextl`), `previous-layout` (`prevl`), `rotate-window` (`rotatew`), the `select-layout` and `rotate-window` actions, the `select-layout` and `rotate-window` agent tools | safe: allowed when the agent created every pane in the window (`rotate-window` also needs `pane.focus`, and unzooming a pane the agent did not create also needs `pane.zoom`) | dangerous: denied |
| `pane.swap` | `swap-pane` (`swapp`), the `swap-pane` actions, the `swap-pane` agent tool | safe: allowed when the agent created both panes (making the target active also needs `pane.focus`) | dangerous: denied |
| `pane.respawn` | `respawn-pane` (`respawnp`), the `respawn-pane` agent tool | safe: allowed (with `-k`, stopping a program that runs also needs `pane.kill`) | dangerous: denied (same) |
| `pane.highlight` | `highlight-pane`, the `highlight-pane` agent tool | safe: allowed (an agent may start at most 5 highlights a minute) | dangerous: denied (drawing your eye is yours to grant) |
| `session.option` | `set-option` (`set`), the `set-option` agent tool | safe: allowed when the agent created every pane in the session | dangerous: denied (an option can steer your scripts and shows in your status bar) |
| `client.prompt` | the `prompt-user` agent tool | dangerous: denied (a question takes your keys until you answer or dismiss it) | dangerous: denied (same) |
| `agent.activity` | `list-agent-activity` | dangerous: denied (the entries say what other agents and their panes do) | dangerous: denied (same) |
| `agent.state` | the `report-state` agent tool | safe: allowed (an agent reports only for the pane it runs in, whoever created it) | safe: allowed (same) |
| `client.clipboard` | `set-buffer -w`, a copy in copy mode | dangerous: denied (the system clipboard reaches every program on your machine) | dangerous: denied |

Keys, the mouse and your own command line run as you, and the kinds are never
checked for them (whether an agent's processes may use the command line, see
`command-line` above): the "Reached by" column says what an agent's tool would be doing. An agent tool has
the name of the command, plus `zoom-pane`, `scroll-pane`, `wait-for-output`,
`prompt-user`, `report-state`, and `await-prompt` and `withdraw-prompt`, which have no kind and
are always allowed;
`client.attach`, `client.resize`, `client.switch` and `agent.activity` have no
tool, so granting one of them changes nothing yet. The
`display-message` and `detach-client` tools reach every client attached to a
session, and the policy judges each one. The `source-file` tool always needs your confirmation. The
session and window kinds are judged by every pane inside, as `pane.zoom` is
judged by the panes it hides or reveals: one pane the agent did not create makes
them dangerous.

An agent's `split-window`, `resize-pane`, `kill-pane`, `break-pane`,
`join-pane`, `select-layout`, `swap-pane` or `rotate-window` that would unzoom
a window is checked as `pane.zoom` on the zoomed pane, for each window it would
unzoom. An agent's
`respawn-pane -k` of a pane whose program runs is also checked as `pane.kill`
on that pane, since it stops that program: `pane.respawn` alone only starts a
program in a dead pane. A denied `pane.kill` refuses it, and a requested one
asks first. An agent's `set-option destroy-unattached on` is also checked as
`session.kill` on the session, since it ends the session once no client shows
it, and so are its `detach-client` and a move of a client to another session
from a session that has it on. A program
exiting in a hidden pane unzooms its window, as in tmux, and the policy does
not govern a program exiting. Selecting another pane of a zoomed window unzooms
it too, as in tmux, but is checked only as `pane.focus`, so allowing
`pane.focus` also lets an agent unzoom any window.

A kind that is safe on an agent's own panes is dangerous on others: listing it
in `allow` grants it on every pane and warns; `deny` refuses it on every pane,
and `request` asks about it on every pane, the agent's own included.
`allow = ["pane.kill"]` lets agents close any pane, yours included, and
`allow = ["pane.read"]` lets them read what any pane shows and keeps in its
history. It also lets them wait on what any pane prints, as the
`wait-for-output` tool does. A wait given an output cursor (`after`) also
reads what the pane printed before the call, from that cursor on, out of the
latest 64 KiB of raw output the server keeps for a pane once an agent's
`send-keys` or `paste-buffer` has returned a cursor for it; that can hold what
a full-screen program showed or `clear` erased.
`send-keys` and `paste-buffer` return that cursor only where `pane.read` is
allowed outright; where it is denied or under `request`, they still type and
return `null`.
Under `request` a wait asks first and starts
after your `y`. A reload judges the waits already running again and keeps
only those the new policy allows outright. One it refuses is answered with
the denial a new wait would get. One it would ask about is ended without a
prompt, with `pane.read denied:` and a reason telling the agent to call
again.

`allow = ["client.prompt"]` lets agents ask you questions in a box that takes
your keys, with the [`prompt-user`](mcp.md#asking-you-a-question) tool. The
answer goes to the agent. With `request = ["client.prompt"]` you are asked each
time whether the agent may ask: a confirmation shows the whole question, and
after your `y` the question itself shows. You are not asked about a question the
agent has already withdrawn, one asked
[while you can see the agent's pane](mcp.md#asking-you-a-question), one with a
part over its limit, nor a fifth while
the agent has four unfinished ones. A reload that takes the kind out of `allow`
ends the questions already asked, on screen or waiting, with an error that
starts with `client.prompt denied:`. If the kind is then in `request`, the error
tells the agent to call again. A question that no call of the agent's has waited
for in 30 seconds [is taken down](mcp.md#a-question-that-outlives-its-call).

`agent.state` lets an agent say [what it is doing](mcp.md#what-an-agent-is-doing)
in the pane it runs in. That is only what the agent claims: flummux does not
check it.

The buffer kinds treat paste buffers as the pane kinds treat panes. A buffer's
writer is the agent that wrote it, or nobody when you or a pane's program
did. Replacing a buffer's text makes it the replacer's, appending keeps it the
agent's only when the same agent appends. An agent's rename keeps its
writer, and your rename, like your write, makes the buffer yours: the agent
that wrote it can no longer read or change it as its own. Empty text is no
write: setting or appending it changes nothing, the writer included. A
new automatic buffer counts as not the agent's, because it is what your
`prefix ]` pastes next, while a new buffer the agent gives a name only adds
one. So by default an agent can write a buffer it names and paste it into its
own pane, but can neither read nor change yours, nor choose what you paste
next. `set-buffer -n` is judged by both the buffer it renames and the one it
would replace. A `delete-buffer` or `paste-buffer -b` of a buffer that does
not exist is judged as one that is not the agent's. `paste-buffer` is typing, governed by `input`
on the pane, and also needs `buffer.read` on the buffer it types, and
`buffer.write` on it with `-d`. `set-buffer -w` also needs `client.clipboard`.
A copy in copy mode (`send-keys -X copy-selection` and the other copies) is
also checked as `buffer.write` on a new automatic buffer, or on the newest one
for an append, and as `client.clipboard` when it goes to a client. A denied
copy changes nothing, and the pane stays in copy mode.

### What agents did

`flummux list-agent-activity` prints a line for each thing agents did through
flummux, oldest first:

```
2026-12-29 14:02:11 agent 3 "claude": pane.split %4: allowed
2026-12-29 14:02:15 agent 3 "claude": pane.read %4: allowed (x6)
2026-12-29 14:03:40 agent 3 "claude": pane.kill %1: denied: agents may not close a pane they did not create unless allowed in [agents] allow
2026-12-29 14:05:02 agent 5 "codex": pane.kill %2: confirmed
```

A line is the time, who and what. The time is the server's local time. The
number is the one the server gave the agent, and the quoted name is the agent's
own claim, its label, with `"` and `\` written `\"` and `\\`. An agent without a
label is `agent 3` alone, and `unknown agent` stands for one the server could
not tell. `(x6)` says that the same thing happened six times in a row, the last
of them at that time.

What an agent did is one of these:

| Text | Meaning |
|---|---|
| `KIND TARGET: RESULT` | A command, by its [kind](#kinds-and-their-defaults), and the pane, window, session or client it acts on, if it acts on one |
| `connected in %0`, `connected` | The agent called its first tool, from the pane it was started in, or from outside every pane |
| `disconnected` | Its connection closed |
| `question ended: HOW` | A question it asked you was over: `chosen`, `dismissed`, `timed out` and so on |
| `COMMAND: command line refused: REASON` | A process of its was refused the `flummux` command line. `COMMAND` is the command's name, or `unknown command` |

| Result | Meaning |
|---|---|
| `allowed` | The policy let it run |
| `confirmed` | You were asked and allowed it |
| `denied: REASON` | The policy refused it, or you could not be asked, did not answer in time, or the prompt closed before you answered. `denied for KIND: REASON` when it was refused for another kind it also needs |
| `refused by the user` | You were asked and refused it |
| `waiting for the user's answer` | You are being asked, or are about to be |
| `not answered: HOW` | The question to you went away: the agent cancelled or left, or the pane closed |
| `failed` | It was let through but could not be carried out |

`-a 3` prints only agent 3, by its number. `-d` prints only what was denied,
refused by you, or refused the command line. With both, both hold. When no entry
matches, none is printed and the exit status is 0.

Inside flummux, `a` on a line of [`choose-tree -A`](#bindings) shows the same
lines, newest first, for one pane: what every agent started in it did, also one
that has left. `d` there does what `-d` does. What an `unknown agent` was refused,
and what agents started outside every pane did, is only in the command's output.

An agent's reports of [what it is doing](mcp.md#what-an-agent-is-doing)
(`agent.state`) come often, so they are left out when the policy lets them
through. One that was denied or failed, or that you were asked about, is in it.

The server keeps at most 200 entries for one agent and 2,000 for all. When older
ones were dropped, the first line says how many, over all agents, whatever the
flags: `older entries dropped: 301 (all agents)`. The entries are in the server's
memory only and end with it; the log file is the lasting record. They never hold
what was typed, written, asked or answered, and nothing clears or changes them.

Agents may not read them (`agent.activity`), and no agent tool offers them. The
command cannot be bound to a key. No agent can open the view in `choose-tree -A`
on your screen: only a key you type there does.

It shows what agents do through flummux. What an agent's own shell does, and what
the programs in its panes do, is not in it. It is a record, not a security
boundary.

### What the policy does not cover

`[agents]` governs what an agent does through the agent interface, its
flummux tools (the MCP bridge, `flummux mcp`), and whether its processes may
run `flummux` commands. It is not a sandbox. What it does not govern,
`list-agent-activity` does not show either.

It does not govern what a pane runs. Creating a pane starts a program as you:
your default shell (or `default-command`), or the program an agent names in
`split-window`'s `command`. So an agent that may create panes, which the
defaults allow, can run any program as you without typing a key.

Nor does it govern what a pane prints. Under `set-clipboard = "on"`, a
program in any pane, one an agent started included, sets your clipboard and
the buffer your next `prefix ]` pastes by writing OSC 52, and so does any text
it shows (a file it prints, a remote host's output). `client.clipboard` and
the buffer kinds govern the agent's tools only. The default, `"external"`,
ignores OSC 52 from panes.

`allow-rename = true` lets any program in a pane rename its window by writing
`ESC k NAME ESC \`. That is not an agent request, so `[agents]` never sees it
and cannot refuse it: a program an agent started in a pane can name its window
whatever it likes (the name is made visible, at most 32 characters). It is off
by default.

`allow-programs = true` under `[options.notifications]` lets any program in a
pane, and any text a pane shows, send you a [notification](#notifications) with
OSC 9, OSC 99 or OSC 777, at most 5 in 60 s for each pane. `[agents]` never sees
that either. The title and the beginning of the text are flummux's, so you can
tell it from news of an agent. It is off by default.

`command-line = "deny"` goes by the process that asks: its parents and its
session. That stops an agent's shell, and what it starts in a pane, from
running `flummux` as you. It does not stop:

- a process whose tie to the agent through its parents is cut, because one of
  them has exited and init or launchd took over what it had started. In a pane
  an agent created, and in one whose own program is the agent, it must also have
  left the pane's session. In a pane where the agent is a job of your shell, the
  usual case, it need not: nothing tells it from a background job of yours;
- a process started from elsewhere: through `ssh localhost`, `launchctl`,
  `systemd-run`, `at` or `cron`, or inside a tmux or a second flummux server
  that runs in the pane;
- an agent in the pane it runs in before its first tool call, or after its
  bridge has ended;
- an agent whose host runs outside every flummux pane, such as a desktop app;
- a command to another flummux server than the one whose pane the process is in
  (`flummux -L NAME`): each server knows only its own panes and agents. So the
  shell of an agent that runs in a pane of one server, with its bridge on
  another (`flummux -L NAME mcp`), is refused by neither;
- some processes of an agent host that is itself its pane's program: when it
  starts its bridge through a wrapper that has a process group of its own but
  not a session, only the wrapper's processes count as the agent's;
- a process that outlives the program of its agent's pane. Once the pane has
  closed, is dead or was respawned, nothing ties the process to it: a program
  that ignores the hang-up, for the up to 1 second it is given to end, and,
  with no time limit, a job that nothing kills, such as `nohup job &` in a
  shell that then exits;
- an agent that types into your shell, which `input = "any"` allows, and
  `"confirm"` once you say yes: the command is then your shell's;
- a program an agent starts in a pane of yours with `respawn-pane`, which
  `pane.respawn` in `allow` lets it do, and in `request` once you say yes (while
  the pane's program runs, it needs `pane.kill` as well): the pane is still
  yours, so the program counts as yours.

What gets through runs any command as you: it can close or read your panes,
type into them, set your clipboard, and run `flummux source-file`, so the rule
that agents never reload unconfirmed holds only as far as this does. Under
`command-line = "allow"` all of an agent's processes can.

What the agent's shell may run is decided by the agent's own permission system.
Any process running as you that can reach the socket can send it commands,
without the `flummux` binary too. The only hard limit is a sandbox that denies
the agent's shell the socket.
A server's socket is `DIR/NAME`: `NAME` is `default` unless you started it with
`-L`, and `DIR` is `$XDG_RUNTIME_DIR/flummux`, else `$TMPDIR/flummux-UID`, else
`/tmp/flummux-UID` (an empty variable counts as unset). In a pane, `$FLUMMUX` is
the path of that pane's server's socket, a comma and the server's process id.
Each server has its own socket, and one started with other values of these
variables has it in another `DIR`. Keep the agent's shell away from every `DIR`
your servers use, not only from one socket.
Isolating the agent's shell does
not cover a program the agent starts in a pane: the server starts it, as you,
with the socket in its environment. See also
[SECURITY.md](../SECURITY.md#what-it-does-not-promise).

## Reloading

`source-file` reads the server's own config file: the one `-f` named, else
[the default file](#where-the-file-is), which it looks for again each time.
`source-file PATH` reads another (`~/` is expanded, and the path must be
absolute). The file is read off the server's main loop, so a slow disk does not stall it. What the
new file warns about is shown to whoever reloaded it, or for an agent's reload to the person who
confirmed it (see [Agent policy](#agent-policy)).

If no default file exists, every setting goes back to its
default, `[agents]` included, and flummux says so: `PATH not found: using the
defaults`, with every path it tried. On screen that stays until you type a key. From the command line it
is a warning on stderr, and the exit status is 0. A missing `-f` file, or a
missing PATH, is an error instead, and changes nothing.

Reload is declarative: afterwards the configuration is that file over the
defaults, not the old configuration plus the file (tmux accumulates). Every
client's input is reset, so a half-typed prefix or a repeat is dropped (a mouse
report that has arrived only in part is still read whole), and
every client is redrawn. New options affect new windows and panes; existing
windows keep their indices, and agents keep the panes they own. The options a
session was given with `set-option` are state of the session, not
configuration, so a reload leaves them (see
[A session's own options](#a-sessions-own-options)). [Environment
variables](#environment-variables) in formats keep the values the server
started with. If the file is
bad, nothing changes, and the error is shown to whoever asked for the reload
and logged.

## The command line

`flummux <command line>` (for example `flummux select-pane -L`) runs one
command in the running server as you, whichever pane it names. From an agent's
processes it is refused, unless `[agents] command-line` is `"allow"` (see
[Agent policy](#agent-policy)). It writes the command's output, if
any, to stdout, then exits 0 or 1 with any error on stderr. A warning, such as one
`source-file` reports, goes to stderr as `flummux: warning: …` and does not
change the exit status. A reader that stops
early (`| head`) is not an error. Inside a pane it finds the server through
`$FLUMMUX` and the pane through `$FLUMMUX_PANE`; there is no auto-start.
If the server accepts the connection but does not greet the client within 5
seconds, the command is not run and fails with `the server on PATH did not
answer within 5 seconds` (see [The basics](config-guide.md#the-basics) for what
to do). Once greeted, the client waits for the command, however long it takes.
`send-prefix` and `switch-client -T` are refused. A command
that acts on a client takes, as tmux does, the client used most recently of
those attached to one session. A key, the prefix, a paste, a mouse button and
the wheel are uses, and so is attaching, being moved to the session or being
told by `switch-client -t` to show the session it shows already; a focus
report and pointer motion are not. tmux differs in four of these: it counts a
focus report and the pointer motion its terminal reports, and does not count
`switch-client -t`, whether it moves the client or names the session it shows
already. `display-message`, `display-panes` and `choose-tree`
look in the target session (the session of `display-message`'s `-t` pane, if it
has one). `switch-client -t` looks in the session the command runs in (the
session of `$FLUMMUX_PANE`, else the one you created or attached to last),
whichever session `-t` names, and so does `next-agent`. These five,
`display-message` with `-p` excepted, fail with `no client attached` if the
session they look in has no client. `detach-client` without `-s` looks in the
session the command runs in too, but if that has no client it takes the one used
most recently in any session, as tmux does. `detach-client -s` detaches every
client of the session it names, and does nothing if that has none while another
session has one. With or without `-s`, `detach-client` fails with `no client
attached` when the server has no client at all. `-s` with a session that does
not exist fails with `can't find session: NAME`, where tmux says nothing and
succeeds. A key always acts on the client that pressed it, except
`detach-client -s`. `flummux kill-server` stops the server even
when it has no session, and exits 0 once the server has answered.

`flummux --help` lists every command. `flummux help COMMAND` and
`flummux COMMAND --help` print how to use one, by its name or its short name
(`flummux help lsp`). `-h` works too, except in `split-window`, `join-pane` and
`move-pane`, where it splits side by side. Help needs no server and does not
read the config. A help word after a command's first argument, or after `--`,
is an ordinary argument: `flummux send-keys less --help` types it.

The reads, `list-sessions`, `list-windows`, `list-panes`, `has-session`,
`capture-pane`, `display-message -p`, `list-buffers` and `list-agent-activity`,
print to stdout, so a script can read them: `flummux
has-session -t work` exits 1 with `can't find session: work` when there is no
session `work`. They cannot be bound to a key: a binding to one, in either
branch of an `if-pane-command` too, fails the config load with `list-panes
prints to the command line, so it cannot be bound to a key`. A server with no
sessions (one an MCP bridge keeps running) prints nothing for `list-sessions`,
`list-windows -a` and `list-panes -a`, which exit 0, and so does
`list-agent-activity` when agents did nothing. The other reads there,
`list-windows` and `list-panes` without `-a`, `has-session`, `capture-pane` and
`display-message -p`, fail with `no sessions`.

`flummux new [-AdP] [-F FORMAT] [-s NAME] [-- COMMAND...]` creates a session,
and starts a server if none runs, except in a pane without `-L` (see below).
`-A` uses the session named `NAME` if there is one, compared whole and not as
a target, else creates it. The server decides in one step, so launchers that
race get one session. Without `-s` it is the session you created or attached to
last.
`COMMAND` is ignored for an existing session. With `-d` an existing session is
left as it is (tmux attaches). `-P` prints `#{session_name}:`, or `FORMAT`: to
stdout with `-d`, for a session found by `-A` too; without `-d` on the client,
as a [message](#messages), for a created session only, unless a warning is there. The line of a created
session is made once its first process has started, so `#{pane_pid}` has a
value, as in tmux; without `-d` the client attaches at once and the line shows
when it is made, if the client is still attached to that session. `-A -d` waits
too when the first process of the session it finds is still starting, and fails
as the `new -d` that created it does if that process cannot start. `#{pane_pid}`
is empty for a process that exited before its start was reported, and for a
found session whose active pane is another one still starting. `-F` needs `-P`.
A format that does not parse creates nothing. One that passes a bound as it
expands (see [Formats](#formats)) fails after the session is there: with `-d`,
`new` exits 1 and the session stays; without it, the client attaches and the
error is shown as the line would be.
`new` without `-d` and `attach` are refused inside a pane when the server they
would use is the pane's own, the one `$FLUMMUX` names: without `-L`, or with
`-L` naming it. `flummux -L other attach` works there. The outer server still
takes the prefix key first, so with the same prefix in both, press it twice to
send it to the inner one. An empty or malformed `$FLUMMUX` counts as unset, so
`FLUMMUX= flummux -L NAME attach` forces nesting.
Without `-L`, `new -d` in a pane uses the pane's own server; if that one is
gone, it fails with `no server running on PATH` and starts none (tmux starts
one).
`new` without `-d` and `attach` also need stdin and stdout to
be a terminal, and otherwise fail with
`open terminal failed: not a terminal`.

Paste buffers are the server's, so `set-buffer`, `delete-buffer` and
`list-buffers` work with no session, except `set-buffer -w`, which needs a
session for its clipboard, and `paste-buffer`, which needs a pane: both fail
with `no sessions` there. `set-buffer -w` sends the text to the client
`display-message` would show on; with none attached, it writes the buffer and
sends nothing.

## Not supported yet

- In copy mode: jumps (`jump-*`),
  marks, brackets, paragraphs, `goto-line`, `scroll-middle`, `scroll-top`,
  `scroll-bottom`, digit counts (`5j`; use `-N`), `refresh-from-pane`,
  `stop-selection`, `pipe`, `copy-pipe` with a command, `copy-mode -q`,
  `-H`, `-M`, `-S`, `-d` and `-s`,
  `copy-mode-mark-style`, line numbers and the position indicator's format.
  A resize does not reflow the copy. Searching is plain text only: no
  regular expressions, no incremental search
  (`search-forward-incremental`, `search-backward-incremental`; `C-s` and
  `C-r` open the same prompt as `/` and `?`), no search for the word under
  the cursor (vi `*` and `#`), no match count in the position indicator and
  no search format variables (`pane_search_string`, `search_present`,
  `search_match`, `search_count`); a search that stops at its budget does not
  go on by itself
- The status bar options [listed under it](#status-bar) as not built
- `show-buffer`, `save-buffer`, `load-buffer`, `choose-buffer`,
  `list-buffers -F`, `set-buffer -t` and buffer format
  variables; reading the host clipboard (`get-clipboard`), so a program's OSC
  52 query is never answered
- Mouse key bindings (`MouseDrag1Pane`, `DoubleClick1Pane`, …),
  `send-keys -M`, `copy-mode -M`, extending a double or triple click by
  dragging, and middle-click paste
- `select-layout -E` and `-o`, layout strings, `-Z` on `swap-pane` and
  `rotate-window`, percentages in `main-pane-width` and `main-pane-height`, and
  `other-pane-width` and `other-pane-height`
- `swap-pane` between windows, and marked panes
- `list-commands` (`flummux --help` lists them) and `list-keys`
- `automatic-rename-format`: a window is named after its active pane's command
  alone
- Per-window `automatic-rename`: it is one option for every window; only
  `rename-window` or a program's `ESC k` stops one window following its pane
- `allow-set-title`: a program's `OSC 0` and `OSC 2` always set the pane's
  title, which only listings and `set-titles-string` show
- A general `command-prompt`: the rename and search prompts are the only
  prompts, and take a single line with no cursor movement, history or completion
- `set-option` sets the user options of one session only: no `-g` (use
  `[user-options]`), `-a`, `-F`, `-o`, `-q`, `-s`, `-w` or `-p`, and no option of
  `[options]`. It also sets `destroy-unattached`, again of one session only.
  `keep-last`, `keep-group` and `detach-on-destroy` are missing. There is no
  `show-options` or `set-window-option`, and `E:` does
  not expand a session's own value
- The options `cursor-style`, `cursor-colour`, `prompt-cursor-style` and
  `prompt-cursor-colour`, and the cursor's colour (`OSC 12`): a pane whose
  program asks for no shape shows the terminal's own cursor
- Hyperlinks: the text of an `OSC 8` link is shown without its link
- The rest of kitty's notifications (`OSC 99`): queries, buttons, icons, sounds,
  urgency, and closing or updating one. An update is a notification of its own
- Progress reports (`OSC 9;4`), tmux's `pane_pb_state` and `pane_pb_progress`
- The title stack: a program that saves and restores its title (`CSI 22 t`,
  `CSI 23 t`) is ignored, so the last title it set stays
- `update-environment`, `set-environment` and `show-environment`, and `-e` and
  `-E` of the commands that have them in tmux: see
  [The environment of panes](#the-environment-of-panes)
