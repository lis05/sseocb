# Waveshare ESP32-C3-Zero (ESP32-C3FN4 / FH4) Bare-Metal Support

Bare-metal native and SSEOCB execution on ESP32-C3 hardware via Direct Boot.

## Directory Structure

```
hw/esp32c3fn4/
├── common/             # Shared hardware-specific platform support
│   ├── memory.ld       # Hardware memory map for ESP32-C3FN4
│   ├── gather.py       # Flash payload packaging & Direct Boot trampoline generator
│   ├── platform.c      # Watchdog disabling & USB-Serial-JTAG driver
│   └── platform.h      # Platform header symlink
├── run.sh              # Batch test runner across all tests
└── tests/              # Hardware test suite (mirrors e2e/)
    ├── startrek/       # Super Star Trek Classic interactive game
    │   ├── all.sh      # Build, packaging, and flashing script
    │   ├── Makefile    # Test build rules
    │   ├── config.toml # SSEOCB configuration
    │   ├── guest.c     # Interactive game entry point
    │   ├── memory.ld   # Symlink to common/memory.ld
    │   ├── startrek.c  # Interactive game implementation
    │   └── startrek_doc.h # Embedded game instructions
    └── ulisp/          # uLisp interactive REPL test
        ├── all.sh      # Build, packaging, and flashing script
        ├── Makefile    # Test build rules
        ├── config.toml # SSEOCB configuration
        ├── guest.c     # REPL main entry point
        ├── memory.ld   # Symlink to common/memory.ld
        └── ulisp.c     # uLisp implementation
```

## Quick Start

### 1. Build and Flash a Test (e.g. uLisp)

Enter the test directory and run `./all.sh`:

```bash
cd tests/ulisp

# SSEOCB Compressed Mode:
./all.sh --clean --sseocb

# Native Bare-Metal Mode:
./all.sh --clean --native

# Inspect payload sizes without flashing:
./all.sh --sseocb --size --no-flash
```

### 2. Build All Tests

From `hw/esp32c3fn4/`:

```bash
./run.sh
```

### 3. Connect to Serial Terminal

The firmware communicates over the on-chip USB-Serial-JTAG CDC controller:

```bash
picocom --imap lfcrlf -b 115200 /dev/ttyACM0
```

Exit `picocom` with `Ctrl-a Ctrl-x`.
