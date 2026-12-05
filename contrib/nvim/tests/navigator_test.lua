--- Headless test for `flummux.navigator`. Run from the repository root:
---   nvim --clean -l contrib/nvim/tests/navigator_test.lua
--- Needs Neovim 0.10 or later. Runs the module against fake `flummux`
--- executables on a `$PATH` of the test's own.

local plugin_root = vim.fn.fnamemodify(debug.getinfo(1, "S").source:sub(2), ":p:h:h")
vim.opt.runtimepath:prepend(plugin_root)
-- `expand()` sends some patterns to 'shell'; the host's shell config must not reach the test.
vim.o.shell = "/bin/sh"

local INSIDE = "/tmp/fake,1"
local PANE = "%1"

local root = vim.fn.tempname()
vim.fn.mkdir(root, "p")
root = vim.uv.fs_realpath(root)
local log_path = root .. "/log"
vim.env.FLUMMUX_TEST_LOG = log_path

local function write_executable(dir, body)
  vim.fn.mkdir(dir, "p")
  local path = dir .. "/flummux"
  vim.fn.writefile(vim.split(body, "\n"), path)
  vim.fn.setfperm(path, "rwxr-xr-x")
end

local LOG_LINE = [[printf '%s\n' "$*" >> "$FLUMMUX_TEST_LOG"]]
local ok_dir = root .. "/ok"
local fail_dir = root .. "/fail"
local none_dir = root .. "/none"
local slow_fail_dir = root .. "/slow_fail"
-- By its full path: the fakes run with a `$PATH` that holds only themselves.
local SLEEP = "/bin/sleep"
write_executable(ok_dir, "#!/bin/sh\n" .. LOG_LINE .. "\nexit 0")
write_executable(
  fail_dir,
  "#!/bin/sh\n" .. LOG_LINE .. "\necho 'flummux: no server running on /tmp/fake' >&2\nexit 1"
)
write_executable(
  slow_fail_dir,
  "#!/bin/sh\n" .. LOG_LINE .. "\n[ \"$2\" = -L ] && { " .. SLEEP .. " 0.3; exit 1; }\nexit 0"
)
vim.fn.mkdir(none_dir, "p")

local WHO_LINE = [[printf '%s\n' "$0" >> "$FLUMMUX_TEST_LOG"]]

--- Write a fake `flummux` into `dir` that logs the path it was run as, and
--- return that path.
local function write_named(dir)
  write_executable(dir, "#!/bin/sh\n" .. WHO_LINE)
  return dir .. "/flummux"
end

local calls = 0
local exits = 0
--- The exit codes of the commands run, in the order they ended.
local codes = {}
local notices = {}

local real_system = vim.system
vim.system = function(cmd, opts, on_exit)
  calls = calls + 1
  local wrapped = on_exit
    and function(out)
      on_exit(out)
      codes[#codes + 1] = out.code
      vim.schedule(function()
        exits = exits + 1
      end)
    end
  return real_system(cmd, opts, wrapped)
end

vim.notify = function(msg, level)
  notices[#notices + 1] = { msg = msg, level = level }
end

local function wait_exits(n)
  assert(
    vim.wait(5000, function()
      return exits >= n
    end),
    "timed out waiting for " .. n .. " exit(s)"
  )
end

local function log_lines()
  if vim.fn.filereadable(log_path) == 0 then
    return {}
  end
  return vim.fn.readfile(log_path)
end

local navigator

local function fresh(path_dir, flummux, pane, opts)
  package.loaded["flummux.navigator"] = nil
  navigator = require("flummux.navigator")
  navigator.setup(opts)
  vim.env.PATH = path_dir
  vim.env.FLUMMUX = flummux
  vim.env.FLUMMUX_PANE = pane
  vim.fn.writefile({}, log_path)
  notices = {}
  calls = 0
  exits = 0
  codes = {}
  vim.cmd("silent only")
  vim.cmd("vsplit")
end

local function eq(expected, actual, what)
  assert(vim.deep_equal(expected, actual), what .. ": expected " .. vim.inspect(expected) .. ", got " .. vim.inspect(actual))
end

local cases = {}

cases.only_both_variables_mean_inside_flummux = function()
  for _, flummux in ipairs({ vim.NIL, "", INSIDE }) do
    for _, pane in ipairs({ vim.NIL, "", PANE }) do
      local f = flummux ~= vim.NIL and flummux or nil
      local p = pane ~= vim.NIL and pane or nil
      fresh(ok_dir, f, p)
      navigator.navigate("Left")
      local label = vim.inspect(f) .. "/" .. vim.inspect(p)
      if f == INSIDE and p == PANE then
        eq(1, calls, "calls " .. label)
        wait_exits(1)
        eq({ "select-pane -L" }, log_lines(), "log " .. label)
      else
        eq(0, calls, "calls " .. label)
        eq({}, log_lines(), "log " .. label)
      end
      eq({}, notices, "notices " .. label)
    end
  end
end

cases.edge_move_crosses_and_previous_follows = function()
  fresh(ok_dir, INSIDE, PANE)
  navigator.navigate("Left")
  wait_exits(1)
  navigator.previous()
  wait_exits(2)
  eq({ "select-pane -L", "select-pane -l" }, log_lines(), "log")
  eq({}, notices, "notices")
end

cases.move_inside_neovim_runs_nothing = function()
  fresh(ok_dir, INSIDE, PANE)
  local before = vim.api.nvim_get_current_win()
  navigator.navigate("Right")
  assert(vim.api.nvim_get_current_win() ~= before, "window did not change")
  eq(0, calls, "calls")
end

cases.non_zero_exit_warns_once = function()
  fresh(fail_dir, INSIDE, PANE)
  navigator.navigate("Left")
  navigator.navigate("Left")
  wait_exits(2)
  eq(2, #log_lines(), "log lines")
  eq(1, #notices, "notice count")
  eq(vim.log.levels.WARN, notices[1].level, "level")
  assert(vim.startswith(notices[1].msg, "flummux navigator: "), notices[1].msg)
  assert(notices[1].msg:find("no server running", 1, true), notices[1].msg)
end

cases.failed_crossing_leaves_previous_to_wincmd = function()
  fresh(fail_dir, INSIDE, PANE)
  local left = vim.api.nvim_get_current_win()
  navigator.navigate("Left")
  wait_exits(1)
  navigator.previous()
  assert(vim.api.nvim_get_current_win() ~= left, "window did not change")
  eq(1, #log_lines(), "log lines")
end

cases.previous_falls_back_when_flummux_env_is_cleared = function()
  fresh(ok_dir, INSIDE, PANE)
  local left = vim.api.nvim_get_current_win()
  navigator.navigate("Left")
  wait_exits(1)
  vim.env.FLUMMUX = nil
  navigator.previous()
  assert(vim.api.nvim_get_current_win() ~= left, "previous did not use wincmd")
  eq(1, #log_lines(), "log lines")
end

cases.stale_failure_keeps_a_newer_crossing = function()
  fresh(slow_fail_dir, INSIDE, PANE)
  navigator.navigate("Left")
  navigator.navigate("Up")
  wait_exits(2)
  eq({ 0, 1 }, codes, "the older failure ends after the newer success")
  navigator.previous()
  wait_exits(3)
  local lines = log_lines()
  eq(3, #lines, "log lines")
  eq("select-pane -l", lines[3], "last log line")
end

cases.missing_executable_warns_once = function()
  fresh(none_dir, INSIDE, PANE)
  local left = vim.api.nvim_get_current_win()
  navigator.navigate("Left")
  navigator.navigate("Left")
  eq(left, vim.api.nvim_get_current_win(), "window")
  eq(1, #notices, "notice count")
  eq(vim.log.levels.WARN, notices[1].level, "level")
  assert(notices[1].msg:find("ENOENT", 1, true), notices[1].msg)
  navigator.previous()
  assert(vim.api.nvim_get_current_win() ~= left, "previous did not use wincmd")
end

cases.success_rearms_the_warning = function()
  fresh(fail_dir, INSIDE, PANE)
  navigator.navigate("Left")
  wait_exits(1)
  vim.env.PATH = ok_dir
  navigator.navigate("Left")
  wait_exits(2)
  vim.env.PATH = fail_dir
  navigator.navigate("Left")
  wait_exits(3)
  eq(2, #notices, "notice count")
end

--- Cross the left edge with `opts` given to `setup` and `path_dir` (default
--- `none_dir`) as `$PATH`, and return the paths the fakes logged.
local function cross_with(opts, path_dir)
  fresh(path_dir or none_dir, INSIDE, PANE, opts)
  navigator.navigate("Left")
  eq({}, notices, "notices")
  wait_exits(1)
  return log_lines()
end

--- `name` as `bin` must run itself, not one of the `decoys` its pattern matches.
local function assert_literal(name, decoys)
  local literal = write_named(root .. "/" .. name)
  for _, decoy in ipairs(decoys) do
    write_named(root .. "/" .. decoy)
  end
  eq({ literal }, cross_with({ bin = literal }), "ran")
end

cases.bin_brackets_are_literal = function()
  assert_literal("build[1]", { "build1" })
end

cases.bin_wildcards_and_specials_are_literal = function()
  assert_literal("a*?{b,c} %#", { "aXYb %#", "aXY{b,c} %#" })
end

cases.bin_backticks_run_nothing = function()
  assert_literal("p`echo q`r", { "pqr" })
end

cases.bin_environment_variables_are_literal = function()
  vim.env.FLUMMUX_TEST_DECOY = "decoy"
  assert_literal("$FLUMMUX_TEST_DECOY", { "decoy" })
end

cases.bin_tilde_slash_is_the_home_directory = function()
  local home = vim.env.HOME
  vim.env.HOME = root .. "/home"
  local expected = write_named(root .. "/home/bin")
  local ran = cross_with({ bin = "~/bin/flummux" })
  vim.env.HOME = home
  eq({ expected }, ran, "ran")
end

cases.bin_bare_tilde_is_the_home_directory = function()
  local home = vim.env.HOME
  local expected = write_named(root .. "/tilde")
  vim.env.HOME = expected
  local ran = cross_with({ bin = "~" })
  vim.env.HOME = home
  eq({ expected }, ran, "ran")
end

cases.bin_name_is_found_on_path = function()
  local expected = write_named(root .. "/named")
  eq({ expected }, cross_with({ bin = "flummux" }, root .. "/named"), "ran")
end

cases.bin_relative_path_is_not_looked_up_on_path = function()
  write_named(root .. "/named")
  local cwd = vim.fn.getcwd()
  vim.fn.chdir(root .. "/named")
  local ran = cross_with({ bin = "./flummux" })
  vim.fn.chdir(cwd)
  eq({ "./flummux" }, ran, "ran")
end

cases.empty_or_missing_bin_is_the_default = function()
  local expected = write_named(root .. "/named")
  for _, opts in ipairs({ vim.NIL, {}, { bin = "" } }) do
    local o = opts ~= vim.NIL and opts or nil
    eq({ expected }, cross_with(o, root .. "/named"), "ran with " .. vim.inspect(o))
  end
end

local order = {
  "only_both_variables_mean_inside_flummux",
  "edge_move_crosses_and_previous_follows",
  "move_inside_neovim_runs_nothing",
  "non_zero_exit_warns_once",
  "failed_crossing_leaves_previous_to_wincmd",
  "previous_falls_back_when_flummux_env_is_cleared",
  "stale_failure_keeps_a_newer_crossing",
  "missing_executable_warns_once",
  "success_rearms_the_warning",
  "bin_brackets_are_literal",
  "bin_wildcards_and_specials_are_literal",
  "bin_backticks_run_nothing",
  "bin_environment_variables_are_literal",
  "bin_tilde_slash_is_the_home_directory",
  "bin_bare_tilde_is_the_home_directory",
  "bin_name_is_found_on_path",
  "bin_relative_path_is_not_looked_up_on_path",
  "empty_or_missing_bin_is_the_default",
}

local failures = 0
for _, name in ipairs(order) do
  local ok, err = pcall(cases[name])
  if ok then
    print("ok " .. name)
  else
    failures = failures + 1
    print("FAIL " .. name .. ": " .. tostring(err))
  end
end
os.exit(failures > 0 and 1 or 0)
