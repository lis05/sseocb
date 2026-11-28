#!/usr/bin/env bash
set -euo pipefail

# all.sh - Build, package, and flash bare-metal ESP32-C3 programs (Native or SSEOCB)

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPT_DIR/../../../.." && pwd)"
HW_COMMON="$SCRIPT_DIR/../../common"
cd "$SCRIPT_DIR"

MODE=""
DO_CLEAN=false
DO_FLASH=true
SHOW_SIZE=false
PORT=""
BAUD=921600

usage() {
    cat << EOF
Usage: ./all.sh [OPTIONS]

Options:
  --native        Build using SSEOCB native pipeline (artifacts/native-linked.o)
  --sseocb        Build using SSEOCB compressed pipeline (artifacts/final.o)
  --size          Display detailed section and flash payload sizes
  --clean         Clean all build artifacts before compiling
  --port <PORT>   Serial port (default: auto-detect /dev/ttyACM* or /dev/ttyACM0)
  --baud <BAUD>   Flash baud rate (default: 921600)
  --no-flash      Build and gather binaries without flashing
  -h, --help      Show this help message

Examples:
  ./all.sh --clean --native
  ./all.sh --sseocb --port /dev/ttyACM0
  ./all.sh --native --no-flash
  ./all.sh --size
  ./all.sh --sseocb --size --no-flash
EOF
    exit 0
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        --clean)
            DO_CLEAN=true
            shift
            ;;
        --size)
            SHOW_SIZE=true
            shift
            ;;
        --native)
            MODE="native"
            shift
            ;;
        --sseocb)
            MODE="sseocb"
            shift
            ;;
        --port)
            PORT="$2"
            shift 2
            ;;
        --baud)
            BAUD="$2"
            shift 2
            ;;
        --no-flash)
            DO_FLASH=false
            shift
            ;;
        -h|--help)
            usage
            ;;
        *)
            echo "Unknown option: $1" >&2
            usage
            ;;
    esac
done

if [ -z "$MODE" ]; then
    if [ "$SHOW_SIZE" = true ]; then
        MODE="sseocb"
        DO_FLASH=false
    else
        echo "Error: Must specify either --native or --sseocb" >&2
        usage
    fi
fi

# 1. Clean
if [ "$DO_CLEAN" = true ]; then
    echo "==> [1/4] Cleaning build artifacts..."
    make clean
    rm -rf artifacts
fi

# 2. Build guest and platform objects
echo "==> [2/4] Compiling guest and hardware platform..."
make

# 3. Run SSEOCB pipeline
O_SIZE_ARG=""
if [ "$SHOW_SIZE" = true ]; then
    O_SIZE_ARG="--size"
fi

ELF=""
if [ "$MODE" = "native" ]; then
    echo "==> [3/4] Running SSEOCB native pipeline..."
    "$REPO_ROOT/o" build --native $O_SIZE_ARG
    ELF="artifacts/native-linked.o"
else
    echo "==> [3/4] Running SSEOCB compressed pipeline..."
    touch profile.txt
    "$REPO_ROOT/o" build $O_SIZE_ARG
    ELF="artifacts/final.o"
fi

# 4. Gather payloads
echo
echo "==> [4/4] Gathering flash payloads via gather.py..."
FLASH_ARGS=$(python3 "$HW_COMMON/gather.py" --elf "$ELF")

if [ "$SHOW_SIZE" = true ]; then
    echo ""
    echo "==> Flash payload sizes:"
    IFLASH_OFF="0x0"
    DFLASH_OFF="0x10000"
    ARGS_ARR=($FLASH_ARGS)
    for (( i=0; i<${#ARGS_ARR[@]}; i+=2 )); do
        off="${ARGS_ARR[i]}"
        file="${ARGS_ARR[i+1]}"
        if [[ "$file" == *"iflash"* ]]; then
            IFLASH_OFF="$off"
        elif [[ "$file" == *"dflash"* ]]; then
            DFLASH_OFF="$off"
        fi
    done
    if [ -f "artifacts/iflash.bin" ]; then
        IFLASH_SIZE=$(wc -c < "artifacts/iflash.bin" | tr -d ' ')
        echo "  IFLASH ($IFLASH_OFF): $IFLASH_SIZE bytes (artifacts/iflash.bin)"
    fi
    if [ -f "artifacts/dflash.bin" ]; then
        DFLASH_SIZE=$(wc -c < "artifacts/dflash.bin" | tr -d ' ')
        echo "  DFLASH ($DFLASH_OFF): $DFLASH_SIZE bytes (artifacts/dflash.bin)"
    fi
    TOTAL_FLASH=$(( ${IFLASH_SIZE:-0} + ${DFLASH_SIZE:-0} ))
    echo "  Total flash:      $TOTAL_FLASH bytes"
fi

# 5. Flash if requested
if [ "$DO_FLASH" = true ]; then
    ESPTOOL_BIN=""
    if command -v esptool &>/dev/null; then
        ESPTOOL_BIN="esptool"
    elif command -v esptool.py &>/dev/null; then
        ESPTOOL_BIN="esptool.py"
    elif [ -x "$HOME/.local/bin/esptool" ]; then
        ESPTOOL_BIN="$HOME/.local/bin/esptool"
    elif [ -x "$HOME/.local/bin/esptool.py" ]; then
        ESPTOOL_BIN="$HOME/.local/bin/esptool.py"
    else
        echo "Error: esptool not found. Install with: pip install esptool" >&2
        exit 1
    fi

    if [ -z "$PORT" ]; then
        for p in /dev/ttyACM* /dev/ttyUSB*; do
            if [ -e "$p" ]; then
                PORT="$p"
                break
            fi
        done
        PORT="${PORT:-/dev/ttyACM0}"
    fi

    echo ""
    echo "==> Flashing to ESP32-C3 on $PORT at ${BAUD} baud..."
    "$ESPTOOL_BIN" --chip esp32c3 -p "$PORT" -b "$BAUD" write_flash $FLASH_ARGS
    echo ""
    echo "==> Success!"
    #picocom -b 115200 /dev/ttyACM0
else
    echo ""
    echo "==> Build and packaging complete (--no-flash). Flash arguments:"
    echo "    $FLASH_ARGS"
fi
