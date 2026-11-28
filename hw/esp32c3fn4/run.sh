#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
TESTS_DIR="$SCRIPT_DIR/tests"

MODE="${1:---all}"

run_test() {
    local test_dir="$1"
    local test_name="$(basename "$test_dir")"
    echo "=================================================="
    echo "  Building ESP32-C3 test: $test_name"
    echo "=================================================="
    (
        cd "$test_dir"
        if [ "$MODE" = "--native" ]; then
            ./all.sh --clean --native --no-flash
        elif [ "$MODE" = "--sseocb" ]; then
            ./all.sh --clean --sseocb --no-flash
        else
            echo "--> [1/2] Native build check..."
            ./all.sh --clean --native --no-flash
            echo "--> [2/2] SSEOCB build check..."
            ./all.sh --clean --sseocb --no-flash
        fi
    )
}

if [ -n "${2:-}" ]; then
    run_test "$TESTS_DIR/$2"
else
    for test_dir in "$TESTS_DIR"/*; do
        [[ -d "$test_dir" ]] || continue
        run_test "$test_dir"
    done
fi

echo ""
echo "==> ALL ESP32-C3 TESTS BUILT SUCCESSFULLY"
