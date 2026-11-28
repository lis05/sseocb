#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../.." && pwd)"
cd "$SCRIPT_DIR"

O_TOOL="$REPO_ROOT/o"

FORWARD_ARGS=()
OVERRIDES=()
HAS_DEBUG_CHOICE=0
DO_CLEAN=0
LOG=0
IS_TEST=0
IS_NATIVE=0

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
        --test)
            IS_TEST=1
            HAS_DEBUG_CHOICE=1
            shift
            ;;
        --native)
            IS_NATIVE=1
            HAS_DEBUG_CHOICE=1
            FORWARD_ARGS+=("$1")
            shift
            ;;
        --bench|--run|--no-debug|--size-only|--debug)
            HAS_DEBUG_CHOICE=1
            FORWARD_ARGS+=("$1")
            shift
            ;;
        --profile|--profile2)
            HAS_DEBUG_CHOICE=1
            FORWARD_ARGS+=("$1")
            if [[ $# -ge 2 && ! "$2" =~ ^- ]]; then
                FORWARD_ARGS+=("$2")
                shift
            fi
            shift
            ;;
        *)
            FORWARD_ARGS+=("$1")
            shift
            ;;
    esac
done

if [[ $DO_CLEAN -eq 1 && ${#FORWARD_ARGS[@]} -eq 0 && $HAS_DEBUG_CHOICE -eq 0 ]]; then
    make clean
    exit 0
fi

if [[ $DO_CLEAN -eq 1 ]]; then
    make clean
fi

IS_PROFILING=0
for arg in "${FORWARD_ARGS[@]}"; do
    if [[ "$arg" == "--profile" || "$arg" == "--profile2" ]]; then
        IS_PROFILING=1
        break
    fi
done

if [[ $IS_PROFILING -eq 1 ]]; then
    OVERRIDES+=("guest.outline=false" "native.outline=false")
elif [[ $IS_NATIVE -eq 1 ]]; then
    HAS_GUEST_OUTLINE=0
    for ovr in "${OVERRIDES[@]}"; do
        if [[ "$ovr" =~ ^guest\.outline= ]]; then
            HAS_GUEST_OUTLINE=1
            break
        fi
    done
    if [[ $HAS_GUEST_OUTLINE -eq 0 ]]; then
        OVERRIDES+=("guest.outline=true")
    fi
fi


if [[ ${#OVERRIDES[@]} -gt 0 ]]; then
    export SSEOCB_OVERRIDES="$(IFS=';'; echo "${OVERRIDES[*]}")"
fi

if [[ $IS_TEST -eq 1 ]]; then
    FORWARD_ARGS+=(--run)
elif [[ $HAS_DEBUG_CHOICE -eq 0 ]]; then
    FORWARD_ARGS+=(--debug)
fi

# 1. Build guest.o and guest-native.o
if [[ $LOG -eq 1 ]]; then
    make all
else
    make -s all
fi

# 2. Run orchestrator
if ! "$O_TOOL" "${FORWARD_ARGS[@]}"; then
    if [[ $IS_TEST -eq 1 ]]; then
        echo "TEST: FAILED"
    fi
    exit 1
fi

# 3. Test verification check
if [[ $IS_TEST -eq 1 ]]; then
    if ! grep -q "__sseocb_g_plt_ping:" artifacts/trampolines.s; then
        echo "TEST: FAILED (no trampoline for ping)"
        exit 1
    fi

    # Verify that reducing INT_STACK to 1KiB fails due to stack exhaustion
    if [[ $IS_NATIVE -eq 0 ]]; then
        trap 'rm -rf artifacts_small memory_small.ld' EXIT
        sed 's/len = 8K/len = 1K/g' memory.ld > memory_small.ld
        mkdir -p artifacts_small

        if "$O_TOOL" --sseocb "${FORWARD_ARGS[@]}" -D paths.memory_ld=memory_small.ld -D paths.output_dir=artifacts_small >/dev/null 2>&1; then
            echo "TEST: FAILED (did not fail with 1KiB INT_STACK)"
            exit 1
        fi
    fi
    echo "TEST: PASSED"
fi
