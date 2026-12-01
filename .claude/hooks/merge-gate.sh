#!/usr/bin/env bash
# PreToolUse(Bash): before any merge or push, run the full quality gate and
# deny the command if it fails. This also covers `git push --no-verify`.
set -uo pipefail

cmd=$(jq -r '.tool_input.command // empty')
# git, then any global options (`-C <path>` and `-c <k=v>` take a value), then merge/push.
git_re='git([[:space:]]+(-[Cc][[:space:]]+[^[:space:]]+|-[^[:space:]]+))*[[:space:]]+(merge|push)'
gh_re='gh[[:space:]]+pr[[:space:]]+merge'
if ! grep -qE "(^|[^[:alnum:]_-])(${git_re}|${gh_re})([^[:alnum:]_-]|\$)" <<<"$cmd"; then
    exit 0
fi

cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
if out=$(.claude/scripts/check.sh 2>&1); then
    exit 0
fi

reason=$(printf 'Quality gate (.claude/scripts/check.sh) failed; merge/push refused. Fix every failure, do not suppress it.\n\n%s' \
    "$(tail -n 60 <<<"$out")")
jq -n --arg r "$reason" '{
    hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "deny",
        permissionDecisionReason: $r
    }
}'
