# flummux.nvim navigation

Move between Neovim splits and flummux panes with `<C-h/j/k/l>` and `<C-\>`,
the way vim-tmux-navigator does for tmux. At the edge of Neovim the plugin runs
`flummux select-pane -L|-D|-U|-R|-l`. Outside flummux it only runs `wincmd`.
Needs Neovim 0.9 or later and `flummux` on `$PATH`.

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

## flummux side

flummux has to send the keys to Neovim when it is the foreground program. See
"Moving between Vim splits and panes" in `docs/config-guide.md`.
