#!/usr/bin/env bash
# Enforces: `unsafe` appears only in flummux-pty's spawn.rs and foreground.rs,
# and every other crate root has #![forbid(unsafe_code)].
set -euo pipefail

cd "$(dirname "$0")/.."

status=0
for root in crates/*/src/lib.rs crates/*/src/main.rs; do
    if [ -f "$root" ] && [ "$root" != crates/flummux-pty/src/lib.rs ] &&
        ! grep -qxF '#![forbid(unsafe_code)]' "$root"; then
        echo "$root: missing #![forbid(unsafe_code)]" >&2
        status=1
    fi
done
hits=$(find -H crates/flummux-pty/src -type f \
    ! -path crates/flummux-pty/src/spawn.rs \
    ! -path crates/flummux-pty/src/foreground.rs \
    -exec grep -naw unsafe {} + || true)
if [ -n "$hits" ]; then
    echo "$hits" >&2
    echo "flummux-pty: unsafe outside src/spawn.rs and src/foreground.rs" >&2
    status=1
fi
exit "$status"
