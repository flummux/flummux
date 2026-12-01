#!/usr/bin/env bash
# PostToolUse(Write|Edit): format the edited Rust file. Parse errors are fed
# back to Claude (exit 2) so a broken file is fixed immediately.
#
# The file is formatted through stdin so rustfmt touches exactly this file and
# does not follow `mod` declarations into files that may not exist yet.
set -uo pipefail

file=$(jq -r '.tool_response.filePath // .tool_input.file_path // empty')
case "$file" in
    *.rs) ;;
    *) exit 0 ;;
esac
[[ -f "$file" ]] || exit 0

# Run from the project root so rustfmt.toml and rust-toolchain.toml apply.
cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
errors=$(mktemp)
trap 'rm -f "$errors"' EXIT
if ! formatted=$(rustfmt --edition 2024 --emit stdout <"$file" 2>"$errors"); then
    printf 'rustfmt failed on %s:\n%s\n' "$file" "$(cat "$errors")" >&2
    exit 2
fi
if [[ "$formatted" != "$(cat "$file")" ]]; then
    printf '%s\n' "$formatted" >"$file"
fi
