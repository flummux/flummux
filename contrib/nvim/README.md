# flummux.nvim navigation

Move between Neovim splits and flummux panes with `<C-h/j/k/l>` and `<C-\>`,
the way vim-tmux-navigator does for tmux. At the edge of Neovim the plugin runs
`flummux select-pane -L|-D|-U|-R|-l`. Outside flummux (`$FLUMMUX` or
`$FLUMMUX_PANE` missing) it only runs `wincmd`. If `flummux select-pane` fails
(no server, or no `flummux` to run), Neovim warns once until a run succeeds and
keeps moving between its own windows. Needs Neovim 0.10 or later and `flummux`
on `$PATH`.

## lazy.nvim

Replace the `christoomey/vim-tmux-navigator` entry with:

```lua
return {
  {
    dir = "~/path/to/flummux/contrib/nvim",
    name = "flummux-navigator",
    cmd = {
      "FlummuxNavigateLeft",
      "FlummuxNavigateDown",
      "FlummuxNavigateUp",
      "FlummuxNavigateRight",
      "FlummuxNavigatePrevious",
    },
    keys = {
      { "<c-h>", "<cmd>FlummuxNavigateLeft<cr>" },
      { "<c-j>", "<cmd>FlummuxNavigateDown<cr>" },
      { "<c-k>", "<cmd>FlummuxNavigateUp<cr>" },
      { "<c-l>", "<cmd>FlummuxNavigateRight<cr>" },
      { "<c-\\>", "<cmd>FlummuxNavigatePrevious<cr>" },
    },
    config = function()
      require("flummux.navigator").setup()
    end,
  },
}
```

Without lazy.nvim, add this directory to `runtimepath` and call
`require("flummux.navigator").setup({ keys = true })`, which also maps the keys.

If the `flummux` on `$PATH` is not the one you run (another program of the
same name, or a build other than the server's), pass its path as `bin`:
`setup({ bin = "~/path/to/flummux/target/release/flummux" })`.

A leading `~` or `~/` in `bin` becomes your home directory. Nothing else is
expanded: `~name`, `$VAR`, `*`, `[...]`, `{a,b}` and `%` are part of the
path as written. To use an environment variable, build the string in Lua,
for example `bin = vim.env.CARGO_TARGET_DIR .. "/release/flummux"`.

## flummux side

flummux has to send the keys to Neovim when it is the foreground program. See
"Moving between Vim splits and panes" in `docs/config-guide.md`.

## Tests

The test needs only Neovim 0.10 or later and is run by hand (CI does not run
it), from the repository root:

```sh
nvim --clean -l contrib/nvim/tests/navigator_test.lua
```
