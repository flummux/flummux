--- Move between Neovim splits and flummux panes with the same keys.
---
--- A move first tries `wincmd`. If the window did not change, the cursor was
--- already at the edge of Neovim, so flummux is asked to move to the next pane.
--- Outside flummux (`$FLUMMUX` or `$FLUMMUX_PANE` unset or empty) only `wincmd`
--- runs. If `flummux` fails, Neovim warns once until a run succeeds and keeps
--- moving between its own windows.
local M = {}

local DIRECTIONS = {
  Left = { key = "h", flag = "-L" },
  Down = { key = "j", flag = "-D" },
  Up = { key = "k", flag = "-U" },
  Right = { key = "l", flag = "-R" },
}

local crossed = false

--- Number of the latest `flummux select-pane` request; only it may clear `crossed`.
local latest_request = 0

local DEFAULT_BIN = "flummux"

--- The flummux executable: a name looked up on `$PATH`, or a path.
local bin = DEFAULT_BIN

--- Whether both variables the flummux client needs to find its pane are set.
local function inside_flummux()
  return vim.env.FLUMMUX ~= nil
    and vim.env.FLUMMUX ~= ""
    and vim.env.FLUMMUX_PANE ~= nil
    and vim.env.FLUMMUX_PANE ~= ""
end

--- Whether a failure has been reported since the last success.
local warned = false

--- Warn about a failed run, once until a run succeeds.
local function warn(reason)
  if warned then
    return
  end
  warned = true
  vim.notify("flummux navigator: " .. reason, vim.log.levels.WARN)
end

--- Why a finished run failed, from its stderr or its status.
local function failure_reason(flag, out)
  local stderr = vim.trim(out.stderr or "")
  if stderr ~= "" then
    return stderr
  end
  local prefix = "`flummux select-pane " .. flag .. "` "
  if out.signal ~= 0 then
    return prefix .. "killed by signal " .. out.signal
  end
  return prefix .. "exited with code " .. out.code
end

--- Run `flummux select-pane <flag>` in the background, remember that the last
--- move left Neovim, and warn once until a run succeeds if the command fails.
local function select_pane(flag)
  if not inside_flummux() then
    return
  end
  latest_request = latest_request + 1
  local request = latest_request
  local function on_exit(out)
    vim.schedule(function()
      if out.code == 0 and out.signal == 0 then
        warned = false
      else
        if request == latest_request then
          crossed = false
        end
        warn(failure_reason(flag, out))
      end
    end)
  end
  local ok, err = pcall(
    vim.system,
    { bin, "select-pane", flag },
    { detach = true, text = true, stdout = false },
    on_exit
  )
  if not ok then
    crossed = false
    warn(err)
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
  if crossed and inside_flummux() then
    select_pane("-l")
    return
  end
  local before = vim.api.nvim_get_current_win()
  vim.cmd("wincmd p")
  if vim.api.nvim_get_current_win() == before then
    select_pane("-l")
  end
end

--- `path` with a leading `~` or `~/` replaced by the home directory; nothing
--- else is expanded.
---@param path string
---@return string
local function expand_home(path)
  if path ~= "~" and not vim.startswith(path, "~/") then
    return path
  end
  local home = vim.uv.os_homedir()
  if home == nil then
    return path
  end
  return home .. path:sub(2)
end

--- Define `:FlummuxNavigateLeft/Down/Up/Right/Previous`; with `opts.keys`
--- also map `<C-h/j/k/l>` and `<C-\>`. `opts.bin` is the flummux executable
--- to run: a name found on `$PATH` (`flummux` when nil or empty) or a path.
--- A leading `~` or `~/` becomes the home directory; every other character
--- is literal (no `~name`, `$VAR`, wildcards, `%` or backticks).
function M.setup(opts)
  opts = opts or {}
  if opts.bin == nil or opts.bin == "" then
    bin = DEFAULT_BIN
  else
    bin = expand_home(opts.bin)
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
