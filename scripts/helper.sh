#!/bin/sh
# Builds the MCP helper and puts it where Tauri bundles it from.
set -e
cd "$(dirname "$0")/.."
target=$(rustc -vV | sed -n 's/^host: //p')
cargo build --release -p auceps-mcp
mkdir -p src-tauri/binaries
cp target/release/auceps-mcp "src-tauri/binaries/auceps-mcp-$target"
