--- Move between Neovim splits and flummux panes with the same keys.
---
--- A move first tries `wincmd`. If the window did not change, the cursor was
--- already at the edge of Neovim, so flummux is asked to move to the next pane.
--- Outside flummux (`$FLUMMUX_PANE` unset) only `wincmd` runs.
local M = {}

local DIRECTIONS = {
  Left = { key = "h", flag = "-L" },
  Down = { key = "j", flag = "-D" },
  Up = { key = "k", flag = "-U" },
  Right = { key = "l", flag = "-R" },
}

--- Run `flummux select-pane <flag>` in the background.
local function select_pane(flag)
  if vim.env.FLUMMUX_PANE == nil or vim.env.FLUMMUX_PANE == "" then
    return
  end
  local cmd = { "flummux", "select-pane", flag }
  local ok = pcall(vim.system or vim.fn.jobstart, cmd, { detach = true })
  if not ok then
    vim.notify("flummux: could not run `flummux select-pane`", vim.log.levels.WARN)
  end
end

--- Move in `direction` ("Left", "Down", "Up", "Right"), leaving Neovim at an edge.
function M.navigate(direction)
  local d = DIRECTIONS[direction]
  local before = vim.api.nvim_get_current_win()
  vim.cmd("wincmd " .. d.key)
  if vim.api.nvim_get_current_win() == before then
    select_pane(d.flag)
  end
end

--- Go to the previous window, or the previous flummux pane when there is none.
function M.previous()
  local before = vim.api.nvim_get_current_win()
  vim.cmd("wincmd p")
  if vim.api.nvim_get_current_win() == before then
    select_pane("-l")
  end
end

--- Define `:FlummuxNavigateLeft/Down/Up/Right/Previous`; with `opts.keys`
--- also map `<C-h/j/k/l>` and `<C-\>`.
function M.setup(opts)
  opts = opts or {}
  for name, d in pairs(DIRECTIONS) do
    vim.api.nvim_create_user_command("FlummuxNavigate" .. name, function()
      M.navigate(name)
    end, {})
    if opts.keys then
      vim.keymap.set("n", "<C-" .. d.key .. ">", function()
        M.navigate(name)
      end, { desc = "Flummux navigate " .. name:lower() })
    end
  end
  vim.api.nvim_create_user_command("FlummuxNavigatePrevious", M.previous, {})
  if opts.keys then
    vim.keymap.set("n", "<C-\\>", M.previous, { desc = "Flummux navigate previous" })
  end
end

return M
