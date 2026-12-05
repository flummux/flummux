# Task 1 report
Added test cli_runs_as_the_human_whatever_pane_it_names (cli.rs); verified it fails (select-pane denied) when run_command_line dispatches as an agent; reverted. Updated doc comments in command_line.rs, policy.rs, command.rs (Actor::Human), flummux-config schema.rs (Agents). Tests, rustdoc -D warnings, clippy pass.

## Fix round 1
Both review findings were correct. Finding 1: the continuation line sat in column 0 inside `struct Config` (rustfmt failure). Finding 2: the sentence was on the `Config::agents` field, not `pub struct Agents`. Fix: restored the field doc to "The `[agents]` table." and put "what agents may do through the agent interface. The command line is not checked against it." on `pub struct Agents` (crates/flummux-config/src/schema.rs). Doc-only change, no regression test applicable (the behaviour test from round 0 is unchanged).
Command: .claude/scripts/check.sh -> "Gate passed." (fmt, clippy, tests, rustdoc, jscpd, deny, machete, archcheck all ok; deny prints only an unmatched-ISC-allowance warning).
