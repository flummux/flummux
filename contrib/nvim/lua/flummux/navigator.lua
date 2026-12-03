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

local crossed = false

--- The flummux executable: a name looked up on `$PATH`, or a path.
local bin = "flummux"

--- Run `flummux select-pane <flag>` in the background and remember that the
--- last move left Neovim.
local function select_pane(flag)
  if vim.env.FLUMMUX_PANE == nil or vim.env.FLUMMUX_PANE == "" then
    return
  end
  local cmd = { bin, "select-pane", flag }
  local ok, result = pcall(vim.system or vim.fn.jobstart, cmd, { detach = true })
  if not ok or result == 0 or result == -1 then
    vim.notify("flummux: could not run `flummux select-pane`", vim.log.levels.WARN)
    return
  end
  crossed = true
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

--- Go to the previous flummux pane if the last move left Neovim, otherwise to
--- the previous window (or the previous pane when there is none).
function M.previous()
  if crossed then
    select_pane("-l")
    return
  end
  local before = vim.api.nvim_get_current_win()
  vim.cmd("wincmd p")
  if vim.api.nvim_get_current_win() == before then
    select_pane("-l")
  end
end

--- Define `:FlummuxNavigateLeft/Down/Up/Right/Previous`; with `opts.keys`
--- also map `<C-h/j/k/l>` and `<C-\>`. `opts.bin` is the flummux executable
--- to run (default `flummux`, found on `$PATH`); `~` is expanded.
function M.setup(opts)
  opts = opts or {}
  if opts.bin ~= nil then
    bin = vim.fn.expand(opts.bin)
  end
  vim.api.nvim_create_autocmd("WinEnter", {
    group = vim.api.nvim_create_augroup("FlummuxNavigator", { clear = true }),
    callback = function()
      crossed = false
    end,
  })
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
