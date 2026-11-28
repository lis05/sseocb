#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/.." && pwd)"
cd "$SCRIPT_DIR"

CLANG_GUEST="$REPO_ROOT/scripts/clang-guest"
CLANG_NATIVE="$REPO_ROOT/scripts/clang-native"
O_TOOL="$REPO_ROOT/o"

FORWARD_ARGS=()
OVERRIDES=()
HAS_DEBUG_CHOICE=0
DO_CLEAN=0
LOG=0

while [[ $# -gt 0 ]]; do
    case "$1" in
        --clean)
            DO_CLEAN=1
            shift
            ;;
        --log)
            LOG=1
            export SSEOCB_LOG=1
            FORWARD_ARGS+=("$1")
            shift
            ;;
        -D|--set)
            OVERRIDES+=("$2")
            FORWARD_ARGS+=("$1" "$2")
            shift 2
            ;;
        -D*)
            OVERRIDES+=("${1#-D}")
            FORWARD_ARGS+=("$1")
            shift
            ;;
        --config|-c)
            export SSEOCB_CONFIG="$(realpath "$2")"
            FORWARD_ARGS+=("$1" "$2")
            shift 2
            ;;
        --bench|--native|--run|--no-debug|--size-only|--test)
            HAS_DEBUG_CHOICE=1
            FORWARD_ARGS+=("$1")
            shift
            ;;
        --profile)
            HAS_DEBUG_CHOICE=1
            FORWARD_ARGS+=("$1")
            if [[ $# -ge 2 && ! "$2" =~ ^- ]]; then
                FORWARD_ARGS+=("$2")
                shift
            fi
            shift
            ;;
        --debug)
            HAS_DEBUG_CHOICE=1
            FORWARD_ARGS+=("$1")
            shift
            ;;
        *)
            FORWARD_ARGS+=("$1")
            shift
            ;;
    esac
done

if [[ $DO_CLEAN -eq 1 && ${#FORWARD_ARGS[@]} -eq 0 && $HAS_DEBUG_CHOICE -eq 0 ]]; then
    rm -rf artifacts
    exit 0
fi

if [[ $DO_CLEAN -eq 1 ]]; then
    rm -rf artifacts
fi

if [[ ${#OVERRIDES[@]} -gt 0 ]]; then
    export SSEOCB_OVERRIDES="$(IFS=';'; echo "${OVERRIDES[*]}")"
fi

if [[ $HAS_DEBUG_CHOICE -eq 0 ]]; then
    FORWARD_ARGS+=(--debug)
fi

mkdir -p artifacts

# 1. Compile main.c as guest code
"$CLANG_GUEST" -I "$SCRIPT_DIR" -c main.c -o artifacts/guest.o

# 2. Compile native.c as native code
"$CLANG_NATIVE" -I "$SCRIPT_DIR" -c native.c -o artifacts/guest-native.o

# 3. Run orchestrator
exec "$O_TOOL" "${FORWARD_ARGS[@]}"
