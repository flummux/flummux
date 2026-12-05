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
running as you can connect to it and do anything you can do in flummux.

## What the agent policy promises

The `[agents]` table governs commands that arrive through the agent interface,
the MCP bridge (`flummux mcp`). That bridge is designed but not built yet. So
today no connection is an agent, and the policy governs no live client. It is
enforced in the server's single command dispatch, which every command passes
through, and it is tested there.

Once agents connect, by default:

- They may create sessions, windows and panes, up to `pane-limit` panes each,
  and resize, scroll, break out and close the panes they created. They may
  zoom a window when they created every pane the zoom hides, or unzoom it when
  they created the zoomed pane.
- They may not attach, detach or resize clients, move a person's focus between
  panes or windows, change or close a pane they did not create, or show
  messages on a person's screen.
- They type only into panes they created (`input = "own-panes"`).
- A kind listed in `request`, and typing into other panes under
  `input = "confirm"`, is denied until flummux has a confirmation prompt.
- `config.reload` (the `source-file` command) can never be allowed
  unconfirmed, because a reload can change the policy. Listing it in `allow`
  is a config error.
- A dangerous grant (a kind in `allow` that is dangerous on any pane, meaning
  every dangerous kind and the own-pane kinds `pane.resize`, `pane.zoom`,
  `pane.scroll`, `pane.break` and `pane.kill`, or `input = "any"`) produces a
  warning each time the config is loaded, unless `warning = false`.

The kinds and their defaults are listed in
[docs/configuration.md](docs/configuration.md#agent-policy).

## What it does not promise

It does not filter what an agent types into a pane. A pane runs a shell as
you, so typing into any pane, the agent's own included, runs commands as you.
Command-level safety is the job of the agent's own permission system.

It does not govern the command line or key bindings. `flummux <command line>`
acts as the person who owns the socket and is not checked against `[agents]`.

Every pane has the server's socket in its environment (`FLUMMUX`, with
`FLUMMUX_PANE`). So any process with a shell in a pane, an agent's shell tool
included, can run the flummux command line as you: `flummux kill-pane`,
`flummux send-keys`, `flummux select-pane`. That includes
`flummux source-file`, so a process that can write your config file can change
the policy. The rule that agents never run `config.reload` unconfirmed holds for
the agent interface only. If you rely on `[agents]`, deny the `flummux` command
in the agent's own permission system, and keep the agent's shell from reaching
the socket by other means, which only isolation such as a sandbox does; see
[docs/configuration.md](docs/configuration.md#what-the-policy-does-not-cover).

It is not a sandbox. It does not limit what a process running as your user can
do.

Output in a pane cannot stall the server. It is fed to the terminal in turns
of bounded work, the longest about 1.5 ms at 500×200 in a release build, and
expensive output holds up other panes, keystrokes and clients for at most a
turn at a time. See
[bounded work per read](docs/architecture.md#terminal-emulation-flummux-term-behind-our-own-trait).
A report of output that holds other panes, keystrokes or clients for much
longer than that is welcome.
