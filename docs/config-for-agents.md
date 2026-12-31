# flummux config: reference for AI agents

You are an AI agent. A user asked you to read, write or fix their flummux
config. This page is what you need, in the order you need it. Facts here are
checked against the code. The long-form reference is
[configuration.md](configuration.md); the task-based guide for people is
[config-guide.md](config-guide.md). How an agent host runs flummux's tools is
in [mcp.md](mcp.md).

## Rules you must follow

1. Never give yourself, or agents in general, more power unless the user
   explicitly asks for that. The settings that do this are `[agents] allow`
   entries, `input = "any"` and `command-line = "allow"`. Do not add them to fix an error, to make a task
   easier or "for convenience".
2. If the user does ask for a grant, make that change and nothing wider. Then
   tell the user exactly what you changed, and whether the existing
   `[agents] warning` is `false`, because then no warning will appear.
3. Never set `warning = false` on your own initiative. The warning is how the
   user sees what agents are allowed to do.
4. `config.reload` (the `source-file` command) is denied to agents by default
   and can only be put in `request`, never in `allow` (that is an error). Do
   not add it to `request` unless the user asks. Do not try to reload the
   config as an agent.
5. Change only what the user asked about. Do not reformat or "tidy" the rest.
   Keep their comments.
6. Validate every edit before telling the user it works (see
   [Validating a change](#validating-a-change)). Report the real result.
7. Do not invent keys, options, kind names or command lines. If something is
   not in this page, it is not supported (see
   [Not supported](#not-supported)).
8. Do not use the `flummux` command line, from a shell or as the `command` of a
   pane you create, to control flummux. By default it is refused in a pane you
   created, and to your shell when you run in a flummux pane, with
   `command line refused: …`. That means: use your flummux MCP tools. Do not look
   for a way round it, such as a process detached from its parents. See
   [What the policy does not cover](#what-the-policy-does-not-cover).

## Where the file is

| Order | Location |
|---|---|
| 1 | The path after `-f` on the command line. Must exist. |
| 2 | `~/.config/flummux/config.toml` (also on macOS) |
| 3 | `~/.config/flummux/flummux.toml` |
| 4 | `~/.flummux.toml` |

Only the first file that exists is read, so before creating one, check that none
stands above it. If `$XDG_CONFIG_HOME` is absolute, it takes the place of
`~/.config` in rows 2 and 3. No file in 2 to 4 means the defaults; a reload that
finds none restores the defaults, `[agents]` included, and tells the user `PATH
not found: using the defaults`, with every path it tried. Only regular files up
to 1 MiB are read. The server reads the file at start and on `source-file`. `-f` is ignored
when a server is already running.

## The merge rules

These are the rules agents most often get wrong.

| Rule | Detail |
|---|---|
| Set values override, unset values keep defaults | An empty file is the defaults. Write only what changes. |
| An action variant replaces its default keys | `horizontal = "\|"` removes `%`. Write `["%", "\|"]` to keep both. |
| Unmentioned variants keep their defaults | Setting `horizontal` leaves `vertical` alone. |
| `[]` unbinds an action | `detach-client = []` |
| `"none"` unbinds a key | `[bindings] "d" = "none"` |
| Two spellings of one key conflict | `"C-i"` and `"Tab"` are one key; so are `"C-m"` and `"Enter"`. The error names both places. |
| A key bound twice by the user is an error | Two actions, an action and a binding, or two bindings. Overriding a default is not. |
| Unknown tables and keys are errors | Typos are never ignored. Option names use hyphens: `repeat-time`. |
| `prefix` and `prefix2` must be one byte | A character or `C-letter`. `"C-Up"` and `"none"` are errors for `prefix`. `prefix2 = "none"` is valid. |
| Choose a control-key prefix | A printable prefix that occurs inside terminal escape sequences (`[`, `O`, `;`, digits) breaks arrow and function keys in panes. |
| `send-prefix` can take a default key from another action | Its default key is the `prefix`. It is applied after `new-window` (`c`) and `detach-client` (`d`), so `prefix = "c"` or `"d"` takes that action's default key. For every other default key the action keeps the key and `send-prefix` has none. Keys the user binds always win. |
| `[actions]` and `[bindings]` are in the prefix table | They fire after the prefix. For keys without the prefix (`bind -n`), use `[root-bindings]`. |
| `[key-tables.NAME]` declares a key table | `switch-client -T NAME` bound to a key enters it for one key (more with `repeat = true`). `prefix` and `root` are not valid names. |
| A reload is declarative | After `source-file`, the config is the file over the defaults. |

## Schema

TOML. Names are exact.

### `[options]`

| Key | Type | Default | Allowed values |
|---|---|---|---|
| `prefix` | string | `"C-b"` | a one-byte key |
| `prefix2` | string | `"none"` | a one-byte key, or `"none"` |
| `repeat-time` | integer | `500` | milliseconds; `0` turns repeat off |
| `escape-time` | integer | `10` | milliseconds a lone Escape, or a key sequence that stopped part way, is held before it is a key of its own or goes to the pane (after the prefix, after `switch-client -T` and in copy mode it is swallowed); either is held at least 1, even at `0`; at most 10000; just after attaching, and after a resize more than 30 s after the terminal was last asked for its colours, a lone Escape is held up to 500 ms whatever this is, until the terminal has told them, for 5 s at most, and a key typed meanwhile joins it (`M-j`) |
| `mouse` | boolean | `false` | click focuses a pane, clicking a window in the status bar selects it and the wheel over one steps windows, left-drag on a border resizes, apps that ask get mouse events (the sideways wheel and buttons 8 to 11 included, which do nothing else), otherwise the wheel scrolls history (arrow keys on the alternate screen unless the app turns mode 1007 off), drag selects, or in copy mode adjusts the selection it begins on, and copies on release (entering copy mode), double/triple click copy a word/line, and in `choose-tree` the wheel moves the selection and a click selects a line (in the view of an agent's activity the wheel scrolls and a click does nothing); with `false` flummux itself does nothing with the mouse, and while the active pane's program asks for it, events go to the program under the pointer, if that one asked too |
| `focus-events` | boolean | `false` | tell panes whose program asked (mode 1004) when the terminal gains or loses focus and when the active pane changes |
| `history-limit` | integer | `2000` | lines of scrollback each new pane keeps; at most 1000000; panes already open keep theirs; each line costs about 90 bytes plus 24 per column up to its last non-blank cell, and a cell with combining marks or the further characters of an emoji another 16 bytes plus 4 per mark (1000000 full lines at 200 columns without marks: about 4.9 GB per pane) |
| `message.type` | string | `"box"` | `type` under `[options.message]`: `box` (a box over the panes; keys and pastes pass it to the pane), `line` (tmux's: one row, cut at the terminal's width, that any key takes down); a box that does not fit shows as a line |
| `message.position` | string | `"top-right"` | `position` under `[options.message]`, where a message's box goes: `top-left`, `top`, `top-right`, `center`, `bottom-left`, `bottom`, `bottom-right`; ignored with `type = "line"` |
| `message.display-time` | integer | `750` | `display-time` under `[options.message]`: milliseconds a message stays, from 0 to 4294967295; `0` keeps it until the client types any key, the prefix and Escape included (focus reports and mouse events do not count). A key takes a line down sooner, but not a box. In both cases the key still does what it does without the message. A config warning ignores this and stays until a key, which its box takes |
| `prompt.position` | string | `"center"` | `position` under `[options.prompt]`, where the confirmation, rename and search prompts go; the values of `message.position`; a prompt that does not fit there is centred |
| `prompt.close-question-in-view` | boolean | `true` | `close-question-in-view` under `[options.prompt]`: the box of an agent's question closes (`pane-visible`) once its client shows the agent's pane; `false` keeps a box that is up; a question asked while the pane is in view shows no box either way |
| `notifications.terminal` | string | `"off"` | `terminal` under `[options.notifications]`, how a client's terminal shows a notification, that an agent waits or has finished or, with `allow-programs`, one of a program: `off`, `osc9` (iTerm2, WezTerm, kitty, Ghostty, foot), `osc99` (kitty, foot), `osc777` (WezTerm, foot, Ghostty); Alacritty shows none |
| `notifications.command` | array of strings | `[]` | `command` under `[options.notifications]`: a program and its first arguments, run by the server once for each notification with the title and the text as two more arguments, no shell; for a script `["sh", "-c", 'notify "$1" "$2"', "sh"]`; the first string must not be empty; killed after 10 s; it runs on the server's machine, so over SSH it does not reach the person's desktop |
| `notifications.bell` | boolean | `true` | `bell` under `[options.notifications]`: a notification about an agent rings each attached client's terminal, whatever `bell-action` and `visual-bell` say; a program's never rings |
| `notifications.when` | string | `"unfocused"` | `when` under `[options.notifications]`: `unfocused` (nothing is sent while an attached client's terminal has said that it has focus; once an agent has connected, or from attaching on with `allow-programs` and `terminal` or `command` set, terminals are asked to report it and input is decoded) or `always` |
| `notifications.allow-programs` | boolean | `false` | `allow-programs` under `[options.notifications]`: any program in a pane, and any text a pane shows, may notify the person with OSC 9, 99 or 777, at most 5 in 60 s for each pane; needs `terminal` or `command` set |
| `base-index` | integer | `0` | an integer from 0 to 2147483647 |
| `renumber-windows` | boolean | `false` | |
| `default-shell` | string | `""` | `""` means `$SHELL`, else `/bin/sh` |
| `default-command` | string | `""` | `""` runs the shell as a login shell (argv[0] `-<name>`, as tmux); else `default-shell -c <command>`, not a login shell; `"exec zsh"` gives a non-login shell |
| `default-terminal` | string | `"xterm-256color"` | not empty; whatever it is, XTVERSION (`CSI > q`) gives `flummux` and its version, and an OSC 10 or 11 query the colour of the terminal of a client attached to the pane's session, or no answer without one that knows it |
| `pane-border-style` | string | `"default"` | a style |
| `pane-active-border-style` | string | `"fg=green"` | a style |
| `pane-border-lines` | string | `"single"` | `single`, `double`, `heavy`, `simple` |
| `pane-highlight-colour` | string | `"yellow"` | a colour; the border of a pane an agent created (steady) or is typing into (3 s) |
| `pane-highlight-pulse` | array of strings | `["colour", "brightness", "ripple"]` | any of `"colour"`, `"brightness"`, `"ripple"`; `[]` keeps the border steady instead of pulsing. `"ripple"` applies only to `highlight-pane` |
| `highlight-pane-colour` | string | `"magenta"` | the border colour of a pane `highlight-pane` pulses, a colour as in Styles; typing pulses are drawn over it in `pane-highlight-colour` |
| `highlight-ripple-depth` | integer | `4` | from 1 to 10: how many rings of cells, counted from the pane's edge in each direction it moves, the `highlight-pane` ripple crosses before it stops; it runs once each pulse, in `highlight-pane-colour`, and changes only the cells' background |
| `highlight-ripple-width` | integer | `2` | from 1 to `highlight-ripple-depth`: the rings the ripple tints at once, its front and a fading trail |
| `highlight-ripple-direction` | string | `"in"` | `"in"`, `"out"`, `"both"`: the ripple moves in across the pane's own cells, out across the cells of the panes around it (never over a border), or both ways at once |
| `set-clipboard` | string | `"external"` | `"on"`, `"external"`, `"off"`: who may set the host terminal's clipboard with OSC 52. `"external"`: the user's `set-buffer -w`; `"on"`: also any program in a pane, whose OSC 52 becomes a paste buffer; `"off"`: nothing |
| `buffer-limit` | integer | `50` | automatic paste buffers kept, from 1 to 1000; adding one past it deletes the oldest |
| `main-pane-width` | integer | `80` | an integer from 1 to 65535: the columns of the main pane of the `main-vertical` layouts, read each time one is applied; a string such as `"60%"` is an error |
| `main-pane-height` | integer | `24` | an integer from 1 to 65535: the rows of the main pane of the `main-horizontal` layouts, likewise |
| `automatic-rename` | boolean | `true` | a window nobody named takes its active pane's foreground command as its name; `rename-window` or a program's `ESC k` stops it for that window |
| `allow-rename` | boolean | `false` | programs may name their window with `ESC k name ESC \`; any program in a pane can, and `[agents]` does not govern it |
| `set-titles` | boolean | `false` | set each client's terminal title from `set-titles-string` |
| `set-titles-string` | string | `"#{session_name}:#{window_index}:#{window_name} - \"#{pane_title}\""` | a format with pane scope, checked at every load; `#{pane_current_command}` and `#{pane_current_path}` are refused, directly or through the user options its `#{E:@name}` expand (an `E:` of an option that does not reach them is fine): `#{window_name}` already follows the active pane's command, and no title is sent when a program changes directory |
| `remain-on-exit` | string | `"off"` | `off`, `on`, `failed`, `key`, `failed-key`; whether a pane whose program exits stays, dead (`failed`: only when it did not exit with status 0; `key`, `failed-key`: a person's typing then closes it) |
| `bell-action` | string | `"any"` | `any`, `none`, `current`, `other`; which windows' bells alert the session's clients (`current`: only the active window's; `other`: all but it) |
| `visual-bell` | string | `"off"` | `off` (ring the terminal), `on` (show `Bell in ...` as a message instead), `both` |
| `pane-base-index` | integer | `0` | an integer from 0 to 2147483647; the number of a window's first pane |
| `display-panes-time` | integer | `1000` | milliseconds `display-panes` shows the pane numbers; `0` keeps them until a key |
| `display-panes-colour` | string | `"blue"` | a colour; the numbers of panes other than the active one, and the labels of such panes and windows in the preview of `choose-tree` |
| `display-panes-active-colour` | string | `"red"` | a colour; the active pane's number, and the label of the active pane or window in the preview of `choose-tree` |
| `default-size` | string | `"80x24"` | `COLSxROWS`, 1 to 512 columns and 1 to 256 rows; the size of a session created detached (every new session under `window-size = "manual"`) |
| `window-size` | string | `"smallest"` | `smallest`, `largest`, `latest`, `manual`; which attached clients a session's size follows |
| `aggressive-resize` | boolean | `true` | only `true`; `false` is an error |
| `mode-keys` | string | `"emacs"` | `"emacs"` or `"vi"`: which built-in table, `copy-mode` or `copy-mode-vi`, a pane in copy mode reads keys from |
| `mode-style` | string | `"bg=yellow,fg=black"` | a style: the selection in copy mode |
| `word-separators` | string | ``"!\"#$%&'()*+,-./:;<=>?@[\\]^`{\|}~"`` | the characters, besides blanks, that end a word for copy mode's word movements; at most 256 bytes |
| `status` | string | `"on"` | `"on"` or `"off"`; shows the status bar on one row of each client (not `2` to `5`) |
| `status-position` | string | `"bottom"` | `"top"` or `"bottom"` |
| `status-interval` | integer | `15` | seconds between ticks, which run the `#()` commands; `0` ticks once; at most 86400 |
| `status-style` | string | `"bg=green,fg=black"` | a style |
| `status-left` | string | `"[#S] "` | a status format |
| `status-left-length` | integer | `10` | cells; at most 32767 |
| `status-right` | string | `'#{?pane_title,"#{=21:pane_title}" ,}%H:%M %d-%b-%y'` | a status format |
| `status-right-length` | integer | `40` | cells; at most 32767 |
| `window-status-format` | string | `"#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }"` | a status format, for each window but the active one |
| `window-status-current-format` | string | `"#{?window_highlight_flag,#[reverse],}#I:#W#{?window_flags,#{window_flags}, }"` | a status format, for the session's active window |
| `window-status-separator` | string | `" "` | a status format, between two windows |
| `wrap-search` | boolean | `true` | whether a copy-mode search that reaches one end goes on from the other |
| `copy-mode-match-style` | string | `"bg=cyan,fg=black"` | a style: the search matches on show in copy mode |
| `copy-mode-current-match-style` | string | `"bg=magenta,fg=black"` | a style: the search match at the copy-mode cursor |

A status format is a format of a pane (see Formats in
`docs/configuration.md`) in which `%` starts a strftime(3) time conversion
(`%H`, `%M`, `%d`, `%b`, …; `%%` is a `%`; any other `%x` is an error) and
`#(command)` inserts the last line printed by a command run on each tick (run
as written, no `#` in it, at most 16 commands across the five). Conversions
read the local time of each tick, in the system's time zone (`TZ` if set).
Every format also takes `#{=N:NAME}`/`#{=-N:NAME}` (first/last `N` cells) and
`#{pN:NAME}`/`#{p-N:NAME}` (pad on the right/left), `N` from 1 to 65535, on a
variable's full name or a `@name`. `#{s/PATTERN/REPLACEMENT/:NAME}` (`/i:` to
ignore case; most other ASCII punctuation can take the place of `/`)
replaces every match of a `regex-lite` pattern, with `\1` to `\9` for its groups,
`#{t/r:NAME}` is how long ago the Unix time in the value was (`4m`, `1h1m`),
and `;` joins modifiers: `#{=-40;s!^$HOME(/|$)!~\1!:pane_current_path}`. The two
texts are fixed, with `#}` for a `}`, `##` for a `#`, `#:` for a `:` in the
replacement and, in a status format, `%%` for a `%`; write the format in a TOML
string in single quotes, or double each `\`.

In every format of the config, `$NAME` and `${NAME}` are the value of a variable
of the server's environment, inserted as text; an unset one gives nothing and a
warning. `$$` is a `$`, a `$` before anything but a letter, `_`, `{` or `$` is a
plain `$`, and a `${` that is not a whole `${NAME}` is a config error. They are
not read in a `#(command)`, in the rest of a binding's command line, in other
options, or in any format given on the command line or by an agent.

### `[actions]`

A value is one key (string) or a list of keys. `[]` unbinds.

| Action | Command | Default keys |
|---|---|---|
| `new-window` | `new-window` | `c` |
| `detach-client` | `detach-client` | `d` |
| `send-prefix` | `send-prefix` | the value of `prefix` |
| `source-file` | `source-file` | none |
| `rename-window` | `rename-window` | `,` |
| `rename-session` | `rename-session` | `$` |
| `split-window.horizontal` | `split-window -h` | `%` |
| `split-window.vertical` | `split-window -v` | `"` |
| `select-window.next` | `next-window` | `n` |
| `select-window.previous` | `previous-window` | `p` |
| `select-window.last` | `last-window` | `l` |
| `select-window.0` to `.9` | `select-window -t :=N` | the digit. Any non-negative integer is a variant; `N` above 9 has no default key. |
| `select-pane.up`, `.down`, `.left`, `.right` | `select-pane -U\|-D\|-L\|-R` | `Up`, `Down`, `Left`, `Right` |
| `select-pane.next` | `select-pane -t :.+` | `o` |
| `select-pane.previous` | `select-pane -t :.-` | none |
| `select-pane.last` | `last-pane` | `;` |
| `resize-pane.up`, `.down`, `.left`, `.right` | `resize-pane -U\|-D\|-L\|-R` (1 cell, repeats) | `C-Up`, `C-Down`, `C-Left`, `C-Right` |
| `resize-pane.up-fast`, `.down-fast`, `.left-fast`, `.right-fast` | `resize-pane -U 5` and so on (repeats) | `M-Up`, `M-Down`, `M-Left`, `M-Right` |
| `resize-pane.zoom` | `resize-pane -Z` | `z` |
| `paste-buffer` | `paste-buffer -p` | `]` |
| `delete-buffer` | `delete-buffer` | `-` |
| `select-layout.even-horizontal`, `.even-vertical`, `.main-horizontal`, `.main-horizontal-mirrored`, `.main-vertical`, `.main-vertical-mirrored`, `.tiled` | `select-layout NAME` | `M-1`, `M-2`, `M-3`, `M-6`, `M-4`, `M-7`, `M-5` |
| `select-layout.next` | `next-layout` | `Space` |
| `select-layout.previous` | `previous-layout` | none |
| `swap-pane.up`, `.down` | `swap-pane -U`, `swap-pane -D` | `{`, `}` |
| `rotate-window.up`, `.down` | `rotate-window`, `rotate-window -D` | `C-o`, `M-o` |
| `display-panes` | `display-panes` | `q` |
| `choose-tree.sessions` | `choose-tree -s` | `s` |
| `choose-tree.windows` | `choose-tree -w` | `w` |
| `copy-mode` | `copy-mode` | `[` |
| `copy-mode.page-up` | `copy-mode -u` | `PPage`. Write it as `[actions.copy-mode]` `page-up = "PPage"`; TOML cannot hold that table and `copy-mode = "["` at once, so change the other one with `[bindings]` |

Write the grouped ones as sub-tables:

```toml
[actions]
new-window = "c"

[actions.split-window]
horizontal = "|"
```

### `[bindings]`

Key to command line. Three value forms:

| Form | Example | Meaning |
|---|---|---|
| string | `"\|" = "split-window -h"` | bind the key to the command line |
| string `"none"` | `"z" = "none"` | unbind the key |
| table | `"C-Up" = { command = "resize-pane -U", repeat = true }` | bind, and make it repeatable |

Quote keys that are not bare TOML keys: `"|"`, `"C-Up"`.

### `[root-bindings]`

Like `[bindings]`, with the same value forms, but the keys fire without the
prefix (tmux's `bind -n`). A key may be bound in both tables. `repeat` is
accepted and does nothing. Keep the table empty unless needed: while it has an
entry, every input byte is decoded, and an Escape that a binding could start
with is held for `escape-time`.

### `[key-tables.NAME]`

A key table of your own (tmux's `bind-key -T NAME`), with the same value forms
as `[bindings]`. Two names are reserved for built-in tables with keys of their
own: `copy-mode` and `copy-mode-vi`, copy mode's keys under `mode-keys =
"emacs"` and `"vi"` (the defaults are listed under Copy mode in
`docs/configuration.md`). `[key-tables.copy-mode]` and
`[key-tables.copy-mode-vi]` lay keys over those defaults, `"none"` unbinds
one, and a key a pane in copy mode does not bind there is dropped, never
typed. Nothing enters it by itself: bind a key to `switch-client -T
NAME` in `[bindings]` or `[root-bindings]` (or in another key table), and the
next key typed is looked up in `NAME`.

```toml
[bindings]
r = "switch-client -T resize"

[key-tables.resize]
h = { command = "resize-pane -L 5", repeat = true }
l = { command = "resize-pane -R 5", repeat = true }
Escape = { command = "switch-client -T root", repeat = true }
```

- `NAME` is 1 to 32 bytes of ASCII letters, digits, `-` and `_`. `prefix` and
  `root` are errors: write `[bindings]` and `[root-bindings]`.
- A key bound twice in one table is an error, two spellings of one key
  included. The same key in two tables is fine.
- A `switch-client -T` that names a table that is not `prefix`, `root` or
  declared is an error, in an `if-pane-command` branch too.
- A key that is not bound in the table is swallowed and ends it. After a
  `repeat = true` binding it ends the repeat and goes on to the root table, then
  to the pane.
- The prefix key always leaves for the prefix table, so binding it in a key
  table does nothing.
- `docs/configuration.md` has the full rules.

### `[agents]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| `allow` | array of kind names | `[]` | agents may run these |
| `request` | array of kind names | `[]` | need the user's confirmation: a prompt is put on their client. |
| `deny` | array of kind names | `[]` | agents are refused these |
| `input` | string | `"own-panes"` | `"own-panes"`, `"confirm"` or `"any"` |
| `command-line` | string | `"deny"` | `"deny"`: every process in a pane you created, and your own processes when you run in a flummux pane, are refused all `flummux` commands. `"allow"`: they run any command as the user, which triggers a warning |
| `pane-limit` | integer | `32` | the most panes you may have created and still open at once, counted per bridge connection (see [the policy, from your side](#the-policy-from-your-side)). 0: you may create none |
| `confirm-timeout` | integer | `30000` | milliseconds the person has to answer a prompt about your request, counted from when it shows on their client; no answer refuses it. 5000 to 600000 |
| `warning` | boolean | `true` | warn when the config grants dangerous actions, `input = "any"` or `command-line = "allow"` |

### `[user-options]`

| Key | Type | Default | Meaning |
|---|---|---|---|
| any name | string | none | a value that formats read as `#{@name}` and expand as a format with `#{E:@name}` |

A name is 1 to 64 ASCII letters, digits, `-` or `_`. A value is at most 1024
bytes. At most 256 entries. Breaking a rule is a config error. A value that is
not a valid format is accepted (`#1e1e2e`); only an `E:` of it fails. `$NAME`
and `${NAME}` in a value are replaced from the server's environment, and `$$` is
a `$`.

`set-option` overrides an entry for one session while the server runs. That
value is not in the file: a reload keeps it, and `set-option -u` brings the
file's back. `E:` inserts it as text instead of expanding it.

`set-option -t SESSION destroy-unattached on` is the one other option: it ends
the session once no client shows it, so it is also checked as `session.kill`,
and again when it would end the session. A session you create is detached, so
turning it on there ends it at once.

## Grammars

### Key names

```
key      = char | named | modified
char     = any single character           e.g. "a", "|", "%", '"'
modified = ("C-" | "M-" | "S-")+ named    any order, on named keys
         | "C-" letter                    "C-a" to "C-z"
         | "C-Space"
         | "M-" char
named    = Up | Down | Left | Right | Home | End | PPage | NPage | IC | DC
         | F1 .. F12 | BTab | Space | Enter | Tab | BSpace | Escape
alias    = PageUp (PPage) | PageDown (NPage) | Insert (IC) | Delete (DC)
```

- `C-m` is `Enter`, `C-i` is `Tab` and `C-[` is `Escape`. `C-@` is `C-Space`
  and `C-?` is `BSpace`. Binding two spellings of one key is an error.
- `BSpace` is DEL and the erase character of the terminal a client attaches
  from. Where that is `^H`, a binding on `C-h` never fires; bind `BSpace`.
- `C-\`, `C-]`, `C-^` and `C-_` are valid keys. In TOML a backslash key is
  written `"C-\\"`.
- `Escape` is bindable. After the prefix it fires once `escape-time` ms pass
  with nothing following it. `M-[` and `M-O` are bindable too and, with or
  without the prefix, fire after the same wait, because their bytes also start
  arrow and function keys.

### Command lines

```
line    = word (blank+ word)*                 a ';' outside quotes is an error
word    = (bare | '...' | "...")+             adjacent parts join
'...'   : nothing is special
"..." and bare : \a \b \e \f \n \r \s \t \v, \001-\177, \uXXXX, \UXXXXXXXX,
          any other \0-\7, \u or \U is an error,
          \ before any other char is that char, \ before a blank or at the end is \
flags   = several, any order, each once; -hd = -h -d; -t V or -tV; a resize-pane direction may omit V; end at the first argument or --
```

A command line that is an argument (an `if-pane-command` branch) is one quoted
word, parsed by these rules, to any depth. From `flummux <command line>` in a
shell, each argument is one word as is; only a trailing `;` is reserved
(`'a\;'` gives `a;`). `docs/configuration.md` has the full reference.

| Command line | Notes |
|---|---|
| `send-prefix` | |
| `detach-client [-s SESSION]` (`detach`) | Detaches the client that pressed the key, or with `-s` every client of `SESSION`. From the command line without `-s`, the client used most recently of those attached to the session the command runs in, else of all. Kind `client.detach`, denied to agents unless `[agents]` allows it |
| `new-window [-d] [-c DIR] [-t WINDOW] [COMMAND...]` (`neww`) | Opens a window and selects it, unless `-d`. `WINDOW` is where it goes: `SESSION` or `SESSION:` for the lowest free index there, `INDEX`, `:INDEX` or `SESSION:INDEX` for that index, which must be free. A bare number is always an index of the current session. `COMMAND` as in `split-window`. `DIR` as in `respawn-pane`, a format of the active pane, with `-t` that of the session the window opens in |
| `next-window`, `previous-window`, `last-window`, `last-pane` | |
| `split-window [-h\|-v] [-d] [-c DIR] [-t PANE] [COMMAND...]` (`splitw`) | Splits `PANE` or the active pane. `-v` is the default. `-h` is side by side. `-d` leaves the focus where it is. No word runs `default-command`, one word runs through `default-shell -c`, several run as they are. `DIR` as in `respawn-pane`, a format of the pane split |
| `select-window -t WINDOW` | `WINDOW` is a window target: see Targets in `docs/configuration.md`. `:=N` is window `N` of the current session |
| `select-pane [-t PANE] -U\|-D\|-L\|-R\|-l` | From `PANE`, a pane target, or the active pane; `-l` is the last pane |
| `select-pane -t PANE` | makes `PANE` its window's active pane; the window shown stays the same |
| `select-pane -t :.+` , `select-pane -t :.-` | next, previous |
| `resize-pane [-t PANE] -U\|-D\|-L\|-R [N]` | `PANE`, a pane target, or the active pane; `N` defaults to 1, directly after its flag or after all the flags; too large a count goes as far as the border can, a negative one the other way, `0` only unzooms; not `-Rt PANE`, which reads `t` as `N` |
| `resize-pane [-t PANE] -Z` | toggle zoom; zooming makes `PANE` its window's active pane |
| `select-layout [-n\|-p] [-t PANE] [LAYOUT]` (`selectl`) | `LAYOUT` is `even-horizontal`, `even-vertical`, `main-horizontal`, `main-horizontal-mirrored`, `main-vertical`, `main-vertical-mirrored` or `tiled`, written in full. `-n` and `-p` pick the layout after or before the window's last one; with none of the three it applies the last one again. `-t` names a pane, or a window for its active pane. Kind `window.layout` |
| `next-layout [-t WINDOW]` (`nextl`), `previous-layout [-t WINDOW]` (`prevl`) | `select-layout -n` and `-p`. Kind `window.layout` |
| `swap-pane [-d] [-D\|-U] [-s PANE] [-t PANE]` (`swapp`) | Exchanges the places of the `-t` pane and the `-s` pane (each defaults to the current pane), or of the `-t` pane and the one after (`-D`) or before (`-U`) it, within one window. The `-t` pane becomes active unless `-d`; a pane swapped with itself only unzooms its window. Kind `pane.swap` |
| `rotate-window [-D\|-U] [-t WINDOW]` (`rotatew`) | Moves every pane one place back (`-U`, the default) or on in layout order; the pane that arrives in the active place becomes active. Kind `window.layout` |
| `send-keys -X [-N COUNT] [-t PANE] NAME [PATTERN]` (`send`) | Runs the copy-mode command `NAME` (tmux's names: `cursor-up`, `begin-selection`, `copy-selection-and-cancel`, …; see Copy mode in `docs/configuration.md`) on `PANE`, a pane target, or the active pane, which must be in copy mode. `-N` from 1 to 65535 repeats a movement or a search. The searches are `search-forward PATTERN`, `search-backward PATTERN` (plain text, 1 to 256 bytes, no control character; required from the command line), `search-again` and `search-reverse`, which repeat only a search the agent typed itself (anyone else's fails with `no search to repeat`). With no selection, `copy-selection`, `append-selection` and their variants take the search match at the cursor, for an agent only of a search it typed itself (else they make no buffer). Kind `pane.scroll`; a copy also `buffer.write` (a new automatic buffer) and `client.clipboard`; a search also `pane.read` |
| `copy-mode [-eu] [-t PANE]` | Puts `PANE` or the active pane in copy mode; `-u` moves a page up, `-e` makes a copy mode it starts leave at the bottom (a pane already in copy mode keeps its own). Kind `pane.scroll` |
| `send-keys [-l] [-t PANE] KEY...` (`send`) | Types into `PANE`, a pane target, or the active pane. A word naming a key (`C-h`, `Up`) is that key; anything else is text. `-l` makes every word text. Kind `pane.input` |
| `kill-pane [-t PANE]` (`killp`) | Closes `PANE`, a pane target (see Targets in `docs/configuration.md`), or the active pane; unbound by default |
| `break-pane [-d] [-s PANE]` (`breakp`) | Moves `PANE`, a pane target, or the active pane to a new window of the current session; `-d` does not select it. A window's only pane takes its window along |
| `join-pane [-d] [-h\|-v] [-s PANE] [-t PANE]` (`joinp`), `move-pane` (`movep`) | Moves `-s` (default the active pane) beside `-t` (default the active pane); `-d` keeps the selection; unbound by default. Kind `pane.join` |
| `display-message [-p] [-d MS] [-P POSITION] [-T TYPE] [-t PANE] TEXT...` (`display`) | The words are joined by single spaces; a binding needs at least one. The text is a format (see Formats in `docs/configuration.md`) of `PANE` or the active pane: `##` is a `#`, and any other unknown `#x` is a config error. `-T`, `-P` and `-d` set `type`, `position` and `display-time` of `[options.message]` for this message, with the same values; they come before `TEXT`. `-p` prints it to the command line instead, and ignores those three; it cannot be bound. Kind `client.message`, or `server.list` with `-p` |
| `respawn-pane [-k] [-c DIR] [-t PANE] [COMMAND...]` (`respawnp`) | Starts a new program in a pane, on a fresh screen; one word runs through `default-shell -c`; `DIR` is a format that gives an absolute path that exists, or nothing (else an error, and nothing is stopped); a running pane needs `-k`, and then also `pane.kill`. Kind `pane.respawn` |
| `highlight-pane [-d DURATION] [-t PANE]` | Pulses the border of a pane and ripples from its edge, inward across its cells by default, or outward across its neighbours' cells or both if `highlight-ripple-direction` says so, for `DURATION` milliseconds (100 to 10000, default 3000) to draw the person's eye to it, in `highlight-pane-colour`. A pane that is not on show, in a window other than its session's active one or behind a zoomed pane, also flags its window in the status bar (`^`) until a client shows the pane. The `highlight-pane` agent tool takes its `duration` in seconds, not milliseconds (0.1 to 10, default 3). Kind `pane.highlight` |
| `display-panes` (`displayp`) | Shows each pane's number until a key; a digit typed then selects that pane. Kind `client.message` |
| `next-agent` | Shows the next pane whose agent waits for the person, longest wait first, in any window or session. No default key. Kinds `client.attach`, `window.focus` and `pane.focus`, for the moves it makes |
| `if-pane-command PATTERN THEN [ELSE]` | PATTERN is a regular expression matched, unanchored, against the pane's foreground process name or, when that cannot be read, the name of the program the pane started, usually its shell; THEN and ELSE are quoted command lines. It has no kind of its own: the branch that runs is checked |
| `source-file [PATH]` | PATH is absolute after `~/` expansion |
| `kill-session [-t SESSION]` | Closes `SESSION` or the current session; unbound by default |
| `kill-window [-t WINDOW]` (`killw`) | Closes `WINDOW` or the active window; unbound by default |
| `rename-session [-t SESSION] [NAME]` (`rename`) | Renames a session by the rules of `new -s`. `NAME` may be left out only on a key, which opens a prompt for it; from the command line it is required |
| `rename-window [-t WINDOW] [NAME]` (`renamew`) | Renames a window and stops `automatic-rename` for it; it may hold `:` and `.`, and need not be unique. `NAME` may be left out only on a key, which opens a prompt for it; from the command line it is required |
| `set-option [-u] [-t SESSION] NAME [VALUE]` (`set`) | Gives a session a user option of its own, which formats read as `#{@NAME}` before the one of `[user-options]`; `-u` removes it. Only `@` names, by the rules of `[user-options]`, and `destroy-unattached` can be set. The value is kept as given, never expanded. `destroy-unattached` (`on` or `off`) ends the session once no client shows it, at once when none does; turning it on also needs `session.kill`. Kind `session.option` |
| `kill-server` | Stops the server; unbound by default. Kind `server.kill`, denied to agents unless `[agents]` allows it |
| `list-sessions [-F FORMAT]` (`ls`) | Prints to the command line; cannot be bound. Kind `server.list` |
| `list-windows [-a] [-F FORMAT] [-t SESSION]` (`lsw`) | Prints to the command line; cannot be bound. Kind `server.list` |
| `list-panes [-a] [-s] [-F FORMAT] [-t WINDOW]` (`lsp`) | Prints to the command line; cannot be bound. Kind `server.list` |
| `has-session [-t SESSION]` (`has`) | Prints nothing: its exit status is the answer; cannot be bound. Kind `server.list` |
| `capture-pane -p [-e] [-S START] [-E END] [-t PANE]` (`capturep`) | Prints to the command line; cannot be bound. Kind `pane.read` |
| `switch-client -t SESSION \| -T TABLE` (`switchc`) | `-t` shows `SESSION` on the client, as choosing another session in `choose-tree` does; naming the session the client shows already still counts as attaching to it, which choosing it in `choose-tree` does not. From the command line it acts on the client used most recently of those attached to the session the command runs in. `-T` looks up the client's next key in `TABLE` (`prefix`, `root` or a `[key-tables]` table); only for keys: refused from the command line. One of the two is required, not both. Kind `client.attach` for `-t` and `client.switch` for `-T`, both denied to agents unless `[agents]` allows them |
| `set-buffer [-aw] [-b NAME] DATA` (`setb`) | Writes a paste buffer: `NAME`, or a new automatic one; `-a` appends; `-w` also sets the host clipboard. `set-buffer -n NEW [-b NAME]` renames, and takes neither `DATA`, `-a` nor `-w`. Kind `buffer.write`; `-w` also `client.clipboard` |
| `delete-buffer [-b NAME]` (`deleteb`) | Deletes `NAME` or the newest automatic buffer. Kind `buffer.write` |
| `list-buffers` (`lsb`) | Prints to the command line; cannot be bound; no `-F`. Kind `buffer.read` |
| `list-agent-activity [-d] [-a AGENT]` | Prints to the command line; cannot be bound. Kind `agent.activity` |
| `paste-buffer [-dprS] [-b NAME] [-s SEP] [-t PANE]` (`pasteb`) | Types `NAME`, or the newest automatic buffer, into `PANE` or the active pane, each linefeed as `SEP` (default a carriage return; `-r`: a linefeed). Other C0 control characters and DEL are typed as visible text (`^[`), but for tab, carriage return, bell and backspace; `-S` types them as they are. `-p` brackets it when the program asked; `-d` deletes it once queued, and a paste that types nothing keeps it. Kind `pane.input`, plus `buffer.read`, and `buffer.write` with `-d` |
| `choose-tree [-s\|-w\|-A] [-Z] [-N] [-F FORMAT] [TEMPLATE]` | Opens a full-screen tree of sessions, windows and panes on the client, which takes the keys typed without the prefix until it closes. `-s` and `-w` start with sessions or windows folded; `-Z` does nothing. Under the list is a preview of the selected item: a pane's screen, a window's panes or a session's windows. `-N` starts without it and `-N` twice with a larger one; in the tree, `v` changes it and `<` and `>` scroll it. There is no preview while the tree is smaller than 40 columns or 21 rows, not counting the status bar's row. `FORMAT` is the text after each line's name, a format of that line's session, window or pane. `-A`, which excludes `-s` and `-w`, instead lists only the panes with an agent, flat, by state (`waiting`, `finished`, `working`, `idle`, `unknown`) and then the longest in it first; `FORMAT` is then the whole line after its shortcut label. With no agent in a pane it fails with `no agent is running in a pane`. In that list, `a` shows what the agents of the selected pane did, newest first; there `d` switches to only what was denied or refused and `q` goes back. `TEMPLATE` is one quoted command line: on Enter, its first `%%` and every `%1` become the chosen id (`$N`, `@N` or `%N`) and it runs; without it, the client goes to the chosen item. A template that does not parse, is a read, renames without a name, or opens `choose-tree` with a template of its own is a config error. In a key binding, a template whose command is a relative `source-file`, switches to an undeclared key table or sends `prefix2` with none set is a config error too. From the command line it shows on the client used most recently of those attached to the session. Kind `client.message`, denied to agents unless `[agents]` allows it |

Short names also work: `splitw`, `neww`, `selectw`, `selectp`, `resizep`,
`selectl`, `nextl`, `prevl`, `swapp`, `rotatew`,
`source`, `killp`, `killw`, `rename`, `renamew`, `breakp`, `send`, `display`,
`last`, `lastp`, `next`, `prev`, `detach`, `ls`, `lsw`, `lsp`, `has`,
`capturep`, `switchc`, `setb`, `deleteb`, `lsb`, `pasteb`, `joinp`, `movep`,
`respawnp` and `displayp`.

Errors read like tmux's, for example `unknown command: split-windw` and
`unknown flag -x for split-window`.

### Styles

Words separated by commas or spaces: `fg=C`, `bg=C`, `default`, `none`,
`bold`, `dim`, `italics`, `underscore`, `blink`, `reverse`, `hidden`,
`strikethrough`, and `no` before an attribute word to clear it (`noreverse`).
Unknown words are errors. A format's `#[STYLE]` takes the same words, but a
`#` in a format starts a sequence: write a hex colour there as `##rrggbb`
(`#[fg=##89b4fa]`), or take it from a user option (`#[fg=#{@accent}]`).
`#[fg=#89b4fa]` is an error (`unknown format sequence #8`), and
`#[bg=#FFFFFF]` is accepted but reads `#F` as the window's flags and fails
each time it is expanded. A style may hold a user option, an environment
variable (`#[fg=$COLOUR]`, in the config only), a number or a conditional's
choice of the format's own words, never a `#{…}` variable whose value is text
(`#[fg=#{pane_title}]` fails when expanded).

A colour `C` is one of:

- `default`
- `black red green yellow blue magenta cyan white`
- `bright` followed by one of those eight (`brightblack`)
- `colourN` or `colorN`, with N from 0 to 255
- `#rrggbb` (`##rrggbb` inside a format)

## The policy, from your side

`[agents]` is the policy that governs you. A kind is a capability, spelled
`object.verb`; each command you run exercises one, and sometimes a second. The
table in [configuration.md](configuration.md#kinds-and-their-defaults) maps
commands to kinds. Whether you may run a kind is decided by the list it is in,
else its default.

| Kind | Default for agents |
|---|---|
| `session.new`, `pane.split`, `window.new`, `server.list`, `agent.state` | allowed anywhere (`agent.state` only for the pane you run in) |
| `pane.resize`, `pane.zoom`, `pane.scroll`, `pane.break`, `pane.join`, `pane.kill`, `pane.read`, `pane.respawn`, `pane.highlight` | allowed on panes you created, denied on others (`pane.highlight` is also limited to at most 5 highlights a minute; `pane.zoom` is judged by the panes it hides or reveals, below; `pane.break` also needs `window.focus` unless it keeps focus; `pane.join` also needs `pane.focus` and `window.focus` when it focuses) |
| `session.kill`, `window.kill`, `session.rename`, `window.rename`, `session.option` | allowed when you created every pane in the session or window, denied otherwise |
| `window.layout` | allowed when you created every pane in the window, denied otherwise (`rotate-window` also needs `pane.focus`) |
| `pane.swap` | allowed when you created both panes, denied otherwise (a swap that makes its target active also needs `pane.focus`) |
| `client.attach`, `client.detach`, `client.resize`, `client.switch`, `pane.focus`, `window.focus`, `client.message`, `client.prompt`, `server.kill`, `agent.activity` | denied |
| `pane.input` | set by `input`, not by the lists. Naming it in a list is an error. |
| `config.reload` | denied. `request` (confirmed each time) and `deny` are accepted; `allow` is an error, because a reload can change the policy. |
| `buffer.write`, `buffer.read` | allowed on paste buffers you wrote, denied on others. A new automatic buffer (`set-buffer` without a name) is not yours, since it is what the user's `prefix ]` pastes next: name your buffers. `list-buffers` needs every buffer to be yours. `paste-buffer` is `pane.input` and also needs `buffer.read` on the buffer, and `buffer.write` to delete it |
| `client.clipboard` | denied: `set-buffer` with `clipboard` sets the user's system clipboard |

Each of your tools is named after its command, plus `zoom-pane`,
`scroll-pane`, `wait-for-output` (a `pane.read`), `prompt-user` (a
`client.prompt`), `report-state` (an `agent.state`), and `await-prompt` and `withdraw-prompt` (always allowed).
While the user can see your pane, `prompt-user` shows nothing and returns
`unanswered` with the reason `pane-visible`: ask in your own session then.
`source-file` always needs the user's confirmation.

`pane.zoom` is judged by the panes the zoom hides or reveals, not by the pane
it zooms: to zoom in you need to have created every pane the zoom hides (in a
one-pane window, that pane); to zoom out, the zoomed pane.

A split, resize, kill, break, join, layout, swap or rotation that would
unzoom a pane you did not create is denied as `pane.zoom`. A program exiting
in a hidden pane unzooms its window, as in tmux, and the policy does not
govern a program exiting. Selecting another pane of a zoomed window unzooms
it too, as in tmux, but is checked only as `pane.focus`: if you may focus a
pane, you may unzoom any window.

Turning `destroy-unattached` on is checked as `session.kill` as well as
`session.option`, since it ends the session. So is your `detach-client`, or
anything that moves a client away, on a session that has it on. When the session
would end, your setting is checked again, and the session stays if the answer is
not a plain yes. A setting the user made or confirmed is theirs.

`pane-limit` caps the panes you own. You are one agent for as long as your
bridge connection (`flummux mcp`) lasts. A new connection is a new agent with
a new count, and the panes the old one created keep running but are no longer
yours. So the limit bounds one agent, not a host that reconnects or runs
several bridges. Do not reconnect or start more bridges to get round it.

What the lists mean for you:

- `allow`: you may run the kind.
- `request`: the user must confirm. A prompt naming you and the whole action
  is put on the client they used last. `y` allows that action once. `n`,
  Escape or no answer within `confirm-timeout` refuses it, and with no client
  attached it is refused at once. An action too long to show in full in a
  prompt, which holds 1024 characters with its heading and your name, is
  refused without asking: send less in one call. You are told only that the user refused, did not answer, or
  could not be asked. Do not retry a refused action unasked. A
  `wait-for-output` the user confirms starts only after their `y`. If a
  reload means a running wait would need confirming, it ends with
  `pane.read denied:` and a reason saying so. Call again to be asked.
- `deny`: you may not, even if the default allows it.
- A kind in two lists is an error. An unknown kind name is an error.

What `input` means for you:

| Value | You may type into |
|---|---|
| `"own-panes"` | panes you created |
| `"confirm"` | your own panes; other panes need the user's confirmation, as `request` does |
| `"any"` | every pane. This triggers a warning on every load. |

Grants that trigger a warning: a kind in `allow` that is dangerous on any pane
(every dangerous kind, and the own-pane kinds `pane.resize`, `pane.zoom`,
`pane.scroll`, `pane.break`, `pane.join`, `pane.kill`, `pane.read`,
`session.kill`, `window.kill`, `session.rename`, `window.rename`,
`session.option`, `window.layout` and `pane.swap`, and the own-buffer kinds `buffer.write` and
`buffer.read`), `input = "any"`, and `command-line = "allow"`. The warning is `warning = true` by
default.

Do not edit `[agents]` to widen access unless the user asked (rules 1 to 3).
Narrowing access, for example adding to `deny`, is safe to do when asked.

### What the policy does not cover

The policy governs what you do through your flummux tools (the MCP bridge,
`flummux mcp`). It does not govern what a pane you create runs: that program
runs as the user.

With `command-line = "deny"`, the default, `flummux <command line>` is refused
to your shell, when you run in a flummux pane, and to every program in a pane
you created, commands that only read included. The server goes by the process
that asks, so changing `$FLUMMUX_PANE` does not help, nor does naming this
server with `-L`. Another server of the user's does not know you, so it does not
refuse you: do not use it to get round the refusal. It is not a sandbox: a
process whose parents have exited (and which, in a pane you created or whose own
program you are, has left the pane's session too), or that was started from
elsewhere, is taken for the user's.

- A refusal (`command line refused: …`) means use your MCP tools. If they do not
  offer what you need, or the policy denies it to them, tell the user. Do not
  look for a way round the refusal.
- Do not use the command line to do what the policy would deny you through your
  tools, where it does work: under `command-line = "allow"`, when your host
  runs outside flummux, or on another server than the one whose pane you run in.
- Do not tell the user the policy makes something impossible when a shell, or
  a program you start in a pane, can do it. Say it is denied to your tools,
  and that what your shell may run is decided by your own permission system.
- Do not print OSC 52 in a pane to set the user's clipboard or paste buffers.
  Under `set-clipboard = "on"` any program in a pane can, unchecked by
  `client.clipboard` or the buffer kinds.
- Do not print OSC 9, 99 or 777 in a pane to reach the user, though
  `allow-programs = true` lets any program in a pane do so. Report your state with
  `report-state`, or ask with `prompt-user`.

The user-facing version is in
[configuration.md](configuration.md#what-the-policy-does-not-cover).

## Validating a change

The check that works today starts a throwaway server with its own socket. Use
a name that no real server has. Never use the default name: if a server is
already running on a socket, `-f` is ignored and nothing is checked.

```sh
flummux -f path/to/config.toml -L cfgcheck-$$ new -d -- true
```

- Exit code 0 and no error: the file is valid. Anything printed as
  `flummux: warning: ...` is about what the config grants to agents, a default
  key the prefix took, or an environment variable that is not set where you ran
  the check, which may be a typo. Show it to the user.
- Exit code 1: the error is printed. It names the file, the table and the key.
  Fix that and run it again.

On success the command starts a server with one session that runs `true`. The
session ends at once, and the server exits by itself when its last session has
ended and no client is attached. If one did not, `flummux -L cfgcheck-$$
kill-server` stops it. The check leaves a `.log` and `.lock` file for the name
in the socket directory (under `$XDG_RUNTIME_DIR` or `$TMPDIR`), which are safe
to delete.

Do not run the check against the user's own server name, and do not run
`source-file` yourself: the policy denies it to you, and it would not check
anything.

## Checklist for editing a config

1. Read the existing file. If there is none, the defaults apply.
2. Decide the smallest change that does what the user asked.
3. Check the merge rules. Does the key conflict with another? Does an action
   replace a default you meant to keep?
4. Make the edit and keep everything else.
5. Run the validation command. Fix errors from the message.
6. Tell the user what you changed, any warning, and that a running server needs
   `source-file` (if they have bound it) or a restart to pick up the change.

## Examples of edits

### Correct: bind a split key and keep the old one

User: "split with | but keep %".

```toml
[actions.split-window]
horizontal = ["%", "|"]
```

### Incorrect: lose the default without saying so

```toml
[actions.split-window]
horizontal = "|"
```

This works, but `%` stops splitting. Do this only if the user wants `%` gone.

### Incorrect: two spellings of one key

```toml-invalid
[actions]
new-window = "Tab"

[bindings]
"C-i" = "split-window -h"
```

`Tab` and `C-i` are one key. The error names both places.

### Incorrect: an unknown key name

```toml-invalid
[options]
prefix = "Ctrl-a"
```

Control is `C-`: write `"C-a"`.

### Incorrect: widening your own access to fix a problem

User: "my agent can't switch panes, fix it". Do not add `pane.focus` to
`allow` on your own. Say what is needed and ask:

```toml
[agents]
allow = ["pane.focus"]
```

Only write this after the user says yes, then tell them it triggers the
warning `agents may run dangerous actions: pane.focus`.

### Incorrect: allowing what can only be requested

```toml-invalid
[agents]
allow = ["config.reload"]
```

This is an error, whoever asks. `config.reload` can only be requested, never
allowed: agents may not run it unconfirmed.

### Correct: tighten access

User: "agents should not zoom panes".

```toml
[agents]
deny = ["pane.zoom"]
```

## Not supported

Do not write these. They are errors or do nothing.

- In copy mode: regular-expression and incremental search, jumps, marks, digit counts (use
  `send-keys -X -N`), `copy-pipe` with a command, and `copy-mode` flags other
  than `-e`, `-u` and `-t`.
- `status` `2` to `5`, `status-format`, `status-justify`, and the
  `status-left-style`, `status-right-style` and `window-status-*-style`
  options. `align=`, `fill=`, `list=`, `range=` and the other status line
  style words.
- Reading `.tmux.conf`. flummux reads TOML only.
- `show-buffer`, `save-buffer`, `load-buffer`, `choose-buffer`,
  `list-buffers -F` and `set-buffer -t`.
- `cursor-style`, `cursor-colour`, `prompt-cursor-style` and
  `prompt-cursor-colour`. A program sets its cursor's shape itself.
- `update-environment`. Which variables a session takes from its clients is
  fixed.

The reads `list-sessions`, `list-windows`, `list-panes`, `has-session`,
`capture-pane`, `display-message -p`, `list-buffers` and `list-agent-activity`
exist for `flummux <command line>`, and all but `has-session`,
`display-message -p` and `list-agent-activity` as agent tools, but cannot be
bound. Do not bind them to a key, in an
`if-pane-command` branch either: the config fails to load.
