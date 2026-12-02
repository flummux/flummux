#!/usr/bin/env bash
# PreToolUse(Bash): before any merge or push, run the full quality gate and
# deny the command if it fails. This also covers `git push --no-verify`.
set -uo pipefail

input=$(cat)
cmd=$(jq -r '.tool_input.command // empty' <<<"$input")
# git, then any global options (`-C <path>` and `-c <k=v>` take a value), then merge/push.
git_re='git([[:space:]]+(-[Cc][[:space:]]+[^[:space:]]+|-[^[:space:]]+))*[[:space:]]+(merge|push)'
gh_re='gh[[:space:]]+pr[[:space:]]+merge'
if ! grep -qE "(^|[^[:alnum:]_-])(${git_re}|${gh_re})([^[:alnum:]_-]|\$)" <<<"$cmd"; then
    exit 0
fi

# Gate the checkout the command acts on, which in a worktree is not
# $CLAUDE_PROJECT_DIR: the shell's cwd, moved by a leading `cd DIR` and then by
# `git -C DIR`.
dir=$(jq -r '.cwd // empty' <<<"$input")
dir=${dir:-${CLAUDE_PROJECT_DIR:-.}}
move() {
    local target=${1//[\"\']/}
    target=${target/#\~/$HOME}
    case $target in
    /*) dir=$target ;;
    *) dir=$dir/$target ;;
    esac
}
if [[ $cmd =~ ^[[:space:]]*cd[[:space:]]+([^[:space:]\;\&\|]+) ]]; then
    move "${BASH_REMATCH[1]}"
fi
if [[ $cmd =~ git[[:space:]]+-C[[:space:]]+([^[:space:]\;\&\|]+) ]]; then
    move "${BASH_REMATCH[1]}"
fi
top=$(git -C "$dir" rev-parse --show-toplevel 2>/dev/null) || top=${CLAUDE_PROJECT_DIR:-.}

cd "$top" || exit 0
if out=$(.claude/scripts/check.sh 2>&1); then
    exit 0
fi

reason=$(printf 'Quality gate (%s/.claude/scripts/check.sh) failed; merge/push refused. Fix every failure, do not suppress it.\n\n%s' \
    "$top" "$(tail -n 60 <<<"$out")")
jq -n --arg r "$reason" '{
    hookSpecificOutput: {
        hookEventName: "PreToolUse",
        permissionDecision: "deny",
        permissionDecisionReason: $r
    }
}'
