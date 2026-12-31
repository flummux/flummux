<h1 id="flummux">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/flummux-logo-dark-blink.svg">
    <img alt="flummux" src="docs/assets/flummux-logo-light-blink.svg" height="96">
  </picture>
</h1>

flummux is a terminal multiplexer in the style of tmux, written in Rust.
Sessions survive detach, and each holds windows split into panes, driven
through a prefix key. It is configured with a TOML file. It is designed so
that AI agents can drive it over MCP, under a policy that by default does not
let them read, type into or close panes they did not create.

## Status

flummux is pre-release. There are no releases yet.

Works today: the server, sessions, detach and reattach, windows and splits,
tmux-style default keys, the TOML config with reload, mouse, scrollback, and
`flummux <command line>` from a shell (the Neovim plugin
[flummux-navigator](https://github.com/Oli-Ar/flummux-navigator) uses
it), with commands for scripts that list, rename and kill sessions and windows,
list panes, capture a pane's text and stop the server, and the MCP bridge
(`flummux mcp`), through which an agent host drives flummux under the `[agents]`
policy, with tools for the multiplexer's actions, for typing into panes, for
reading them and for waiting on a pane's output, and with a prompt that asks
you before an action the policy lists in `request`.

Milestone 5 (tmux parity) is in progress. See the
[milestones](docs/architecture.md#milestones).

## Platforms

macOS and Linux. Windows is not a target.

## Build and install

Clone the repository. You need Rust 1.88 or later; `rust-toolchain.toml`
selects the stable toolchain through rustup.

```sh
cargo build --release --locked      # binary at target/release/flummux
cargo install --path crates/flummux --locked   # installs to ~/.cargo/bin
```

The crates are not published, so there is no install from crates.io.

MCP support is a cargo feature, `mcp`, on by default. To leave it and the `rmcp`
SDK out, build with `--no-default-features`:

```sh
cargo build --release --locked -p flummux --no-default-features
cargo install --path crates/flummux --locked --no-default-features
```

In such a build `flummux mcp` exits with an error saying it has no MCP support.
Everything else works as before, the config's `[agents]` table included.

## Quick start

Run `flummux`. It starts a server and a session and attaches to it. The prefix
is `C-b`. After it:

| Key      | Action                |
| -------- | --------------------- |
| `%`      | split side by side    |
| `"`      | split stacked         |
| arrows   | move between panes    |
| `o`      | next pane             |
| `z`      | zoom the pane         |
| `c`      | new window            |
| `n`, `p` | next, previous window |
| `0`-`9`  | select a window       |
| `d`      | detach                |

Close a pane by exiting its shell. `kill-pane` exists but is unbound.

```sh
flummux attach               # reattach to the session you created or attached to last
flummux new -s work          # a named session
flummux new -A -s work       # attach to it, or create it
flummux attach -t work
flummux new -d               # start a session without attaching
flummux -L other new         # a separate server, with its own socket
flummux help split-window    # how to use a command; flummux --help lists them all
```

`flummux kill-server` stops a server. It also exits when its last session ends
and no client is attached.

## Configuration

flummux reads one TOML file, the first of these that exists:

1. `~/.config/flummux/config.toml`
2. `~/.config/flummux/flummux.toml`
3. `~/.flummux.toml`

If `$XDG_CONFIG_HOME` is an absolute path, it takes the place of `~/.config`.
`-f FILE` reads that file instead. `-f` applies only when the command starts a
server; a server that is already running keeps the configuration it has. flummux
does not read `.tmux.conf`. Start with the
[configuration guide](docs/config-guide.md), which is organised by task and
translates common `.tmux.conf` lines. The [reference](docs/configuration.md)
lists every option. If you want an AI agent to edit your config, point it at
[docs/config-for-agents.md](docs/config-for-agents.md).

## Agents

Add flummux to your agent host's MCP servers:

```json
{ "command": "flummux", "args": ["mcp"] }
```

What the agent may do through these tools is the `[agents]` table in your
config. By default it may open sessions, windows and panes, but not read, type
into or close panes it did not create. So that the agent keeps to these tools,
`flummux` commands are refused by default to programs in panes it created, and
to its own shell when it runs in a flummux pane. [docs/mcp.md](docs/mcp.md) has
the tools, the policy and examples.

The policy is a precaution, not a sandbox. A process can get around that
refusal, and flummux does not otherwise limit what the agent's own shell runs,
or a program the agent starts in a pane. A real boundary has to come from
outside flummux, such as your agent host's sandbox denying the agent's shell the
flummux socket. Even that does not cover programs in panes, which the server
starts as you. See
[what the policy does not cover](docs/configuration.md#what-the-policy-does-not-cover).

## Documentation

- [docs/config-guide.md](docs/config-guide.md): configure flummux by task.
- [docs/configuration.md](docs/configuration.md): every option, key and default.
- [docs/config-for-agents.md](docs/config-for-agents.md): for an AI agent
  editing a config.
- [docs/mcp.md](docs/mcp.md): flummux as an MCP server for an agent host.
- [docs/architecture.md](docs/architecture.md): design and milestones.
- [flummux-navigator](https://github.com/Oli-Ar/flummux-navigator): the Neovim
  plugin, in a repository of its own.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## Security

See [SECURITY.md](SECURITY.md).

## Licence

flummux is licensed under either of [MIT](LICENSE-MIT) or
[Apache-2.0](LICENSE-APACHE), at your option.
