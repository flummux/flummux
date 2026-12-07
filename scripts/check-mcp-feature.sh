#!/usr/bin/env bash
# Enforces: the flummux binary built without its `mcp` feature depends on
# neither rmcp nor flummux-mcp. It also requires the default build to list
# them, so the first check cannot pass by matching nothing.
set -euo pipefail

cd "$(dirname "$0")/.."

bridge='^(rmcp|flummux-mcp) '
without=$(cargo tree -p flummux --no-default-features --prefix none)
with=$(cargo tree -p flummux --prefix none)
if grep -E "$bridge" <<<"$without"; then
    echo "flummux without the mcp feature still depends on the MCP bridge" >&2
    exit 1
fi
if ! grep -qE "$bridge" <<<"$with"; then
    echo "the default build lists no MCP bridge: this check no longer sees it" >&2
    exit 1
fi
