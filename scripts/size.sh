#!/usr/bin/env bash
# Check wasm size budget - exits non-zero if any wasm exceeds 12288 bytes

set -euo pipefail

WASM_DIR="target/wasm32v1-none/release"
MAX_SIZE=12288  # 12 KB

echo "Checking wasm size budget (max ${MAX_SIZE} bytes)..."
echo ""

OVERSIZED=0

for wasm in "$WASM_DIR"/*.wasm; do
    if [[ ! -f "$wasm" ]]; then
        continue
    fi
    
    SIZE=$(stat -c%s "$wasm" 2>/dev/null || stat -f%z "$wasm" 2>/dev/null)
    NAME=$(basename "$wasm")
    
    if [[ $SIZE -gt $MAX_SIZE ]]; then
        echo "❌ $NAME: ${SIZE} bytes (EXCEEDS ${MAX_SIZE} bytes by $((SIZE - MAX_SIZE)))"
        OVERSIZED=1
    else
        echo "✅ $NAME: ${SIZE} bytes"
    fi
done

echo ""
if [[ $OVERSIZED -eq 1 ]]; then
    echo "ERROR: One or more wasm files exceed the size budget!"
    exit 1
else
    echo "All wasm files are within the size budget."
    exit 0
fi
