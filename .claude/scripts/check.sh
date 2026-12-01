#!/usr/bin/env bash
# Claude's quality gate. Every check must pass before any change is merged or
# pushed; .claude/hooks/merge-gate.sh runs this automatically.
set -euo pipefail

cd "$(dirname "$0")/../.."

JSCPD_VERSION="5.4.3"
failed=()

step() {
    local name="$1"
    shift
    printf '\n==> %s\n' "$name"
    if "$@"; then
        printf '    ok: %s\n' "$name"
    else
        printf '    FAILED: %s\n' "$name" >&2
        failed+=("$name")
    fi
}

require() {
    if ! command -v "$1" >/dev/null 2>&1; then
        printf 'missing tool: %s (install with: %s)\n' "$1" "$2" >&2
        exit 2
    fi
}

require cargo "https://rustup.rs"
require cargo-archcheck "cargo install --path ~/Programming/cargo-archcheck --locked"
require cargo-deny "cargo install --locked cargo-deny"
require cargo-machete "cargo install --locked cargo-machete"
require jq "brew install jq"
require npx "install Node.js"

step "architecture (cargo archcheck)" cargo archcheck

members=$(cargo metadata --format-version 1 --no-deps --offline | jq '.packages | length')
if ((members == 0)); then
    printf '\nNo workspace crates yet: skipping the cargo build checks.\n'
else
    step "rustfmt" cargo fmt --all --check
    step "clippy" cargo clippy --workspace --all-targets --all-features -- -D warnings
    step "tests" cargo test --workspace --all-features
    step "rustdoc" env RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --all-features
    step "duplication (jscpd)" npx --yes "jscpd@${JSCPD_VERSION}" --no-tips --exit-code 1
    step "supply chain (cargo-deny)" cargo deny check
    step "unused dependencies (cargo-machete)" cargo machete
fi

if ((${#failed[@]})); then
    printf '\nGate FAILED: %s\n' "${failed[*]}" >&2
    exit 1
fi
printf '\nGate passed.\n'
