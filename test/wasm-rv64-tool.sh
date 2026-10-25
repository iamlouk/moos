#!/bin/sh
# test/wasm-rv64-tool.sh: drop-in replacement for test-moosk-wasm that executes
# the RV64 build inside the alpine container under qemu-riscv64.
DIR="$(cd "$(dirname "$0")/.." && pwd)"
exec "$DIR/test/run-rv64-container.sh" "$DIR/wasm/build-rv64/test-moosk-wasm" "$@"
