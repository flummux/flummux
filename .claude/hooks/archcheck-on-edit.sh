#!/usr/bin/env bash
# PostToolUse(Write|Edit): after editing a manifest, architecture.toml or Rust
# source, check the architecture boundaries at once. Violations are fed back to
# Claude (exit 2) so they are fixed while the change is fresh.
set -uo pipefail

file=$(jq -r '.tool_response.filePath // .tool_input.file_path // empty')
case "$file" in
    */Cargo.toml | */architecture.toml | *.rs) ;;
    *) exit 0 ;;
esac

cd "${CLAUDE_PROJECT_DIR:-.}" || exit 0
if ! command -v cargo-archcheck >/dev/null 2>&1; then
    echo "cargo-archcheck is not installed: cargo install --path ~/Programming/cargo-archcheck --locked" >&2
    exit 2
fi
if ! out=$(cargo archcheck 2>&1); then
    printf 'Architecture check failed after editing %s:\n%s\n' "$file" "$out" >&2
    exit 2
fi
