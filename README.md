[![DOI](https://zenodo.org/badge/DOI/10.5281/zenodo.23527945.svg)](https://doi.org/10.5281/zenodo.23527945)

# SSEOCB

**SSEOCB** (*Software-Side Executor of Compressed Binaries*) runs compressed RISC-V programs directly from Flash on memory-constrained RV32I/RV32IC microcontrollers without decompressing the binary into SRAM.

When an uncompressed program of size $O$ exceeds on-chip Flash and SRAM is too small for a sliding-window decompression buffer, SSEOCB stores a random-access compressed payload $C$ alongside a ~6 KiB bare-metal runtime $I$ (interpreter + decompressor), reducing Flash footprint whenever $C + I < O$.

---

## How It Works

### 1. Register-File Isolation (`RV32E` on `RV32I` Silicon)
Both the guest program and the Rust interpreter (`crates/int`) are compiled for `RV32E` (`ilp32e`), restricting compiler-emitted register operands to `x0`–`x15`. During the build, `tool remap` shifts every non-zero register in the interpreter binary by `+15` (`x1..x15` $\rightarrow$ `x16..x30`, with `x31` reserved as scratch in `bridge.s`) and promotes ELF headers to `RV32I`/`RV32IC`.

* **`x0`**: Hardwired zero (shared).
* **`x1`–`x15`**: Guest architectural registers (`x2` = guest stack pointer). Never spilled by the interpreter.
* **`x16`–`x30`**: Interpreter architectural registers (`x17` = interpreter stack pointer).
* **`x31`**: Bridge and register-table scratch register.

To read or write dynamically decoded guest register indices (`0`–`15`) without branch ladders, `crates/int/src/bridge.s` provides 8-byte fixed-pitch jump tables (`__sseocb_i_read_guest_reg` and `__sseocb_i_write_guest_reg`) indexed via `reg_idx << 3`.

### 2. Virtual Payload (`vP`) and Memory Domains
Compressed sections (`.text.*` and optionally `.rodata.*`) are linked into a virtual address range `vP` at `[vpbase, vpbase + vpsize)` (default `0xfff00000`, size `1 MiB`). Mutable sections (`.data`, `.bss`), uncompressed native code, PLT trampolines, the interpreter, and the compressed payload bytes (`pP`, section `.__sseocb_i.vP`) are linked at physical Flash and SRAM addresses.

* **Loads (`lb`, `lh`, `lw`, `lbu`, `lhu`)**: If the effective address falls inside `vP`, the interpreter decompresses the requested 1–4 bytes from `pP` on demand; otherwise it performs a direct physical load.
* **Stores (`sb`, `sh`, `sw`)**: Executed directly against physical memory. Writes targeting `vP` trap unless `disable-safety` is enabled.
* **PC-relative addressing (`auipc`, branches, `jal`)**: Evaluated against the virtual program counter (`vpbase + vPC`).

### 3. Instruction Transcoding and Prefetching
Before compression, `tool transcode` (`crates/rvc-transcode`) rewrites instructions inside `vP`:
* Maps sparse RISC-V encodings into byte-aligned formats with contiguous opcodes (26 16-bit RVC opcodes and 43 32-bit opcodes), simplifying interpreter dispatch and improving byte-stream entropy.
* Rewrites `jal` immediates into direct `vP` offsets.
* Fuses adjacent `auipc` + `jalr` call pairs into a single 8-byte `OP_AUIPC_JALR` instruction containing the resolved 32-bit target address.

At runtime, `__sseocb_i_main` fetches instructions into a small stack buffer (`vp.prefetch_size`, default `8` bytes). After branches it fetches 4 bytes; after two consecutive sequential instructions it prefetches the full buffer width.

### 4. Random-Access Decompression
Decompressors implement `decompress(vp_offset, &mut buf)` (`crates/int/src/decompress.rs`):
* **`blaris`** (`vendor/blaris`): Stream-separated LZ-style codec defaulting to `BLARIS_LEVEL=7` with random-access checkpoints every $2^{10} = 1024$ uncompressed bytes (overridable via `decompressor.blaris.checkpoints_dist_pow2`). Requires ~36 bytes of decoder/checkpoint state on the interpreter stack and ~1.1 KiB of code.
* **`graemi`**: Grammar-based random-access codec (`graemi-compress` / `graemi-decompress`).
* **`noop`**: Uncompressed passthrough (`memcpy`) for testing and debugging.

### 5. Guest/Native Interop and PLT Trampolines
Code compiled as *native* (`guest-native.o`) resides uncompressed in physical Flash and runs directly on the CPU using `x1`–`x15`.

* **Guest $\rightarrow$ Native**: When `jalr` or `OP_AUIPC_JALR` targets a physical address outside `vP` (and outside the PLT table), `__sseocb_i_native_call` jumps directly to the native function. Because guest state already occupies `x1`–`x15`, arguments and return values follow `ilp32e` with zero marshaling.
* **Native $\rightarrow$ Guest & Address-Taken Functions**: `tool pre` scans relocations for guest functions called from native code or whose address is taken (callbacks, vtables, function pointers). It emits linker `--wrap` directives, a 4-byte uncompressed PLT stub (`jal x31, __sseocb_i_plt_call`) per symbol in `.__sseocb_i.plt`, and a matching `vPC` offset table in `.__sseocb_i.plt_offsets`. Invoking a stub saves `x16`–`x30` and `x1` (64 bytes) onto `INT_STACK`, resolves `vPC` from `x31`, and runs `__sseocb_i_main` until execution jumps to `__sseocb_i_plt_return`.

### 6. Profile-Guided Layout & Guest/Native Partitioning (`gn-splitter.py`)
* **Section Ordering (`vp.profile`)**: Running the native binary under `sim --profile` records execution counts per section so `tool pre` places hot functions contiguously in `vP`.
* **Automatic Partitioning (`gn_split`)**: Given a call/jump graph from `sim --profile2` and a native Flash budget $T$, `gn-splitter.py` condenses strongly connected components via Tarjan's algorithm into a DAG (preventing unbounded `INT_STACK` growth across recursive/cyclic native $\rightarrow$ guest transitions) and solves a Mixed-Integer Linear Program (`scipy.optimize.milp`) to maximize native execution cycles subject to native size $\le T$ and worst-case `INT_STACK` depth. `tool split` then partitions `guest.o` into guest and native objects automatically.

### Build Pipeline

![SSEOCB Pipeline](sseocb-pipeline.drawio.svg)

---

## Prerequisites

* **Rust**: `stable` (host crates `tool`, `sim`, `rv32-isa`) and `nightly` with `rust-src` (`crates/int` builds `core` and `compiler_builtins` via `-Z build-std` for `riscv32e-unknown-none-elf`).
  ```bash
  rustup toolchain install stable nightly
  rustup component add rust-src --toolchain nightly
  ```
* **LLVM / Clang**: `clang`, `ld.lld`, `llvm-ar`, `llvm-objcopy`, `llvm-readelf`, `llvm-objdump`, and `llvm-size` in `PATH` with `riscv32` target support.
* **Python**: Python 3.11+ (`tomllib` in standard library). Install `numpy` and `scipy` if using `gn_split`.

---

## Using SSEOCB with a Custom Program

The root orchestrator `./o` manages compilation, ELF transformations, compression, linking, and simulation. See [`playground/`](playground/) for a minimal working setup.

### 1. Define Memory Regions (`memory.ld`)
Provide a GNU LD `MEMORY` layout defining `FLASH` (or separate `IFLASH` and `DFLASH`), `RAM` (or `SRAM`), `STACK` (guest stack), and `INT_STACK` (interpreter stack; ~1–2 KiB depending on native $\rightarrow$ guest nesting depth). Include `UART` at `0x40000000` if running in `sim`.

```ld
MEMORY
{
    FLASH     (rx)  : org = 0x00100000, len = 64K
    RAM       (rwx) : org = 0x00200000, len = 16K
    STACK     (rw)  : org = 0x00300000, len = 4K
    INT_STACK (rw)  : org = 0x00400000, len = 1K
    UART      (rw)  : org = 0x40000000, len = 4
}
```

### 2. Write Guest (and Optional Native) Sources
Guest code is freestanding C/assembly starting at `_start` (configurable via `vp.entry`). In `sim`, writing a byte to `0x40000000` prints to stdout, and executing `ebreak` halts simulation with exit code `a0`.

`guest.c` (compressed into `vP`):
```c
#include "native.h"

void _start(void) {
    uart_puts("Hello from compressed vP!\n");

    register int a0 __asm__("a0") = 0;
    __asm__ volatile("ebreak" : : "r"(a0));
    while (1) {}
}
```

`native.c` (optional, kept uncompressed in physical Flash):
```c
#include "native.h"

#define UART_BASE 0x40000000u

void uart_puts(const char *s) {
    while (*s) {
        *(volatile char *)UART_BASE = *s++;
    }
}
```

> **Note**: If `uart_puts` is native and dereferences `s` directly, string literals passed to it must remain in physical `.rodata` (do not add `.rodata*` to `vp.include_sections`), because hardware loads in native mode cannot dereference virtual `vP` addresses. If `uart_puts` is compiled as guest code, `.rodata*` can also be compressed into `vP`.

### 3. Compile Sources to RV32E Objects
Use `./o clang` (or the wrappers in `scripts/clang-guest` and `scripts/clang-native`), which enforces `-march=rv32ec -mabi=ilp32e -mno-relax -ffreestanding -nostdlib -fno-optimize-sibling-calls -ffunction-sections` and globalizes local symbols in guest objects so `ld.lld --wrap` can interpose PLT trampolines:

```bash
mkdir -p artifacts

# Single source file per domain:
/path/to/sseocb/o clang guest  -c guest.c  -o artifacts/guest.o
/path/to/sseocb/o clang native -c native.c -o artifacts/guest-native.o

# Multiple source files (compile each, then relocatable-merge):
/path/to/sseocb/o clang guest a.c -o artifacts/a.guest.o
/path/to/sseocb/o clang guest b.c -o artifacts/b.guest.o
/path/to/sseocb/o clang guest-merge artifacts/a.guest.o artifacts/b.guest.o -o artifacts/guest.o
```

For single-file projects, `paths.guest_obj` and `paths.guest_native_obj` in `config.toml` may also point directly to `.c` files.

### 4. Configure (`config.toml`)
Create `config.toml` in your project directory:

```toml
[paths]
guest_obj = "artifacts/guest.o"
guest_native_obj = "artifacts/guest-native.o" # omit if no native object
memory_ld = "memory.ld"
output_dir = "artifacts"

[vp]
entry = "_start"
vpbase = "0xfff00000"
vpsize = "1MiB"
prefetch_size = 8
gc_sections = true
# include_sections = [".rodata", ".rodata.*"] # compress .rodata into vP (guest-only access)
# profile = "profile.txt"

[decompressor]
name = "blaris" # "blaris", "graemi", or "noop"

# [decompressor.blaris]
# checkpoints_dist_pow2 = 8 # optional override (level 7 default is 10 = 1024 B)

[features]
# Optional: omit runtime bounds/store safety checks to save ~300 B of Flash
int = ["disable-safety"]
rv32_isa = ["disable-safety"]
```

Key configuration sections (any key can be overridden on the CLI via `-D section.key=value`):

| Section / Key | Default | Description |
| :--- | :--- | :--- |
| `paths.guest_obj` | `"artifacts/guest.o"` | Guest RV32E `.o` (or `.c`) to place in `vP` |
| `paths.guest_native_obj` | unset | Optional uncompressed RV32E `.o` (or `.c`) |
| `paths.memory_ld` | `"memory.ld"` | Target linker `MEMORY` script |
| `vp.entry` | `"_start"` | Entry symbol |
| `vp.include_sections` | `[]` | Extra guest sections (e.g. `[".rodata", ".rodata.*"]`) moved into `vP` |
| `vp.prefetch_size` | `8` | Interpreter instruction prefetch buffer size in bytes ($\ge 4$) |
| `guest.opt_level` / `native.opt_level` | `"z"` | Clang optimization level (`0`, `1`, `2`, `3`, `s`, `z`) |
| `native.rvc` | `true` | Emit compressed `RV32EC` instructions in native code |
| `decompressor.name` | `"noop"` | Codec: `"blaris"`, `"graemi"`, or `"noop"` |
| `decompressor.blaris.checkpoints_dist_pow2` | `unset` (`10` from level 7) | Optional override for log2 byte spacing between Blaris seek checkpoints |
| `gn_split.enable` | `false` | Enable MILP guest/native object partitioning |
| `gn_split.budget` | `0` | Max native code budget (e.g. `"5KiB"`) |
| `gn_split.profile` | unset | Path to `.json` call/jump graph from `--profile2` |

### 5. Build, Simulate, Benchmark, and Profile

```bash
# Build SSEOCB ELF (artifacts/final.o) without running simulator
/path/to/sseocb/o --build-only --size

# Build and run in simulator
/path/to/sseocb/o --run --size

# Launch interactive simulator debugger
/path/to/sseocb/o --debug

# Build and run uncompressed native baseline (artifacts/native-linked.o)
/path/to/sseocb/o --native --run --size

# Compare Native vs. SSEOCB cycles, Flash footprint, and UART output
/path/to/sseocb/o --bench --size
```

To enable profile-guided section ordering and automatic guest/native splitting:
```bash
# 1. Generate section execution profile (for vp.profile)
/path/to/sseocb/o --profile profile.txt

# 2. Generate call/jump graph (for gn_split.profile; automatically disables outlining)
/path/to/sseocb/o --profile2 profile2.json

# 3. Run with a 5 KiB native budget
/path/to/sseocb/o --bench --size \
  -D vp.profile=profile.txt \
  -D gn_split.enable=true \
  -D gn_split.profile=profile2.json \
  -D gn_split.budget=5KiB
```

### 6. Flashing to Hardware
`artifacts/final.o` is a linked RISC-V ELF whose entry point is `__sseocb_i_entry`. The virtual section `.__sseocb_g.vP` holds uncompressed symbol addresses at `vpbase` for linkage/debugging and is excluded from physical Flash payloads:

```bash
llvm-objcopy -O binary -R .__sseocb_g.vP artifacts/final.o firmware.bin
```

For targets with split instruction/data Flash buses (such as ESP32-C3 `IFLASH` / `DFLASH`), see [`hw/esp32c3fn4/`](hw/esp32c3fn4/) and [`hw/esp32c3fn4/common/gather.py`](hw/esp32c3fn4/common/gather.py) for bare-metal Direct Boot packaging and flashing examples (`ulisp`, `startrek`).

---

## Benchmarks (`e2e/tests`)

Measured across [`e2e/tests/`](e2e/tests/) on the built-in RV32IC simulator (`./all.sh --bench --size -D decompressor.name=blaris`, Clang `-Oz`). Flash totals include all loadable Flash sections (`.text`, `.rodata`, `.data` initializers, PLT stubs/offsets, interpreter, bridge, decompressor, and `.__sseocb_i.vP`) and exclude RAM-only `NOBITS` sections.

### Blaris Level 7 (default, 1024 B checkpoints)

| Program | Mode / Notes | Raw `vP` (B) | Comp. `vP` (B) | `vP` Ratio | Native Flash (B) | SSEOCB Flash (B) | Total Flash Ratio | Savings | Slowdown vs. Native | Slowdown vs. `noop` |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `my_basic` | MY-BASIC interpreter (`9.2 KiB` native `common`) | 165,416 | 86,120 | 52.1% | 178,014 | 109,528 | **61.5%** | **66.9 KiB (38.5%)** | 385.5x | 17.51x |
| `lua` | Lua 5.5.1 VM (`gn_split` `5 KiB` native budget) | 95,856 | 62,128 | 64.8% | 108,208 | 81,800 | **75.6%** | **25.8 KiB (24.4%)** | 145.4x | 11.38x |
| `BearSSL` | X.509 / crypto test (`.rodata` in `vP`) | 95,472 | 73,852 | 77.4% | 95,586 | 80,960 | **84.7%** | **14.3 KiB (15.3%)** | 430.9x | 2.70x |
| `ulisp` | uLisp interpreter (`.text` in `vP`, `33.7 KiB` native `.rodata`) | 40,976 | 24,412 | 59.6% | 75,584 | 67,112 | **88.8%** | **8.3 KiB (11.2%)** | 495.0x | 3.02x |
| `tinyscheme` | TinyScheme R5RS interpreter (`.rodata` in `vP`) | 41,964 | 27,824 | 66.3% | 42,294 | 34,888 | **82.5%** | **7.2 KiB (17.5%)** | 462.8x | 3.03x |
| `tscp` | Chess engine (`.rodata` in `vP`) | 31,956 | 12,464 | 39.0% | 35,894 | 22,256 | **62.0%** | **13.3 KiB (38.0%)** | 362.7x | 2.55x |
| `startrek` | Super Star Trek (`.rodata` in `vP`) | 26,052 | 15,184 | 58.3% | 26,296 | 21,280 | **80.9%** | **4.9 KiB (19.1%)** | 422.1x | 2.80x |
| `kvdb` | Embedded KV store (below runtime break-even) | 4,696 | 3,660 | 77.9% | 5,130 | 10,252 | 199.8% | -5.0 KiB (-99.8%) | 630.7x | 4.67x |

### Blaris Level 4 (`SSEOCB_BLARIS_LEVEL=4`, 256 B checkpoints)

| Program | Mode / Notes | Raw `vP` (B) | Comp. `vP` (B) | `vP` Ratio | Native Flash (B) | SSEOCB Flash (B) | Total Flash Ratio | Savings | Slowdown vs. Native | Slowdown vs. `noop` |
| :--- | :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `my_basic` | MY-BASIC interpreter (`9.2 KiB` native `common`) | 165,416 | 110,440 | 66.8% | 178,014 | 133,848 | **75.2%** | **43.1 KiB (24.8%)** | 48.0x | 2.18x |
| `lua` | Lua 5.5.1 VM (`gn_split` `5 KiB` native budget) | 95,856 | 75,888 | 79.2% | 108,208 | 95,560 | **88.3%** | **12.4 KiB (11.7%)** | 28.0x | 2.19x |
| `BearSSL` | X.509 / crypto test (`.rodata` in `vP`) | 95,472 | 85,292 | 89.3% | 95,586 | 92,400 | **96.7%** | **3.1 KiB (3.3%)** | 214.9x | 1.34x |
| `ulisp` | uLisp interpreter (`.text` in `vP`, `33.7 KiB` native `.rodata`) | 40,976 | 30,264 | 73.9% | 75,584 | 72,964 | **96.5%** | **2.6 KiB (3.5%)** | 253.9x | 1.55x |
| `tinyscheme` | TinyScheme R5RS interpreter (`.rodata` in `vP`) | 41,964 | 33,864 | 80.7% | 42,294 | 40,928 | **96.8%** | **1.3 KiB (3.2%)** | 218.5x | 1.43x |
| `tscp` | Chess engine (`.rodata` in `vP`) | 31,956 | 16,336 | 51.1% | 35,894 | 26,128 | **72.8%** | **9.5 KiB (27.2%)** | 218.7x | 1.53x |
| `startrek` | Super Star Trek (`.rodata` in `vP`) | 26,052 | 19,352 | 74.3% | 26,296 | 25,448 | **96.8%** | **0.8 KiB (3.2%)** | 238.2x | 1.58x |
| `kvdb` | Embedded KV store (below runtime break-even) | 4,696 | 4,280 | 91.1% | 5,130 | 10,872 | 211.9% | -5.6 KiB (-111.9%) | 200.3x | 1.48x |

Key takeaways:
* **Fixed runtime footprint**: Interpreter + `bridge.s` + Blaris decompressor + interpreter `.rodata` occupies **5,944 B** (`disable-safety`) to **6,248 B** (with safety checks), plus 8 bytes per PLT-wrapped function (4 B stub + 4 B offset). Programs whose compression savings exceed ~6 KiB achieve net Flash reduction (e.g., **-66.9 KiB** on `my_basic`, **-25.8 KiB** on `lua`, **-13.3 KiB** on `tscp` at level 7).
* **Speed vs. size trade-off**: Level 7 maximizes compression (`vP` down to **39.0%–77.9%**), adding **2.55x–4.67x** over uncompressed `noop` interpretation on purely interpreted workloads. Level 4 (`SSEOCB_BLARIS_LEVEL=4`, 256 B checkpoints and shorter match chains) cuts decompression overhead to **1.34x–1.58x** vs. `noop` on purely interpreted workloads, and **28.0x–48.0x** vs. native on hybrid `lua` / `my_basic` workloads while still saving **12.4 KiB–43.1 KiB** of Flash.

Run the full verification and end-to-end suite with:
```bash
./test.sh
```

---

## Repository Structure

```text
crates/
  int/            no_std RV32E interpreter, assembly bridge, and decompressor backends
  tool/           Host ELF processor (globalize, split, promote, remap, pre, transcode, post)
  rv32-isa/       RV32I/RVC instruction parser and encoder
  rvc-transcode/  Compact opcode definitions and transcoding shared by tool and int
  sim/            Cycle-counting RV32IC simulator, debugger, and profiler
orchestrator/     Python build/link/simulation pipeline invoked via ./o
gn-splitter.py    Tarjan SCC + MILP guest/native partitioner
vendor/blaris/    Blaris random-access compressor and decompressor (C)
e2e/              Freestanding C runtime (e2e/common) and end-to-end application suite
hw/esp32c3fn4/    Bare-metal ESP32-C3 Direct Boot support and hardware tests
playground/       Minimal standalone guest + native example
```

---

## Limitations

* **ISA coverage in `vP`**: Only base `RV32EC` (`RV32E` + `C`) instructions are supported inside compressed `vP` (no hardware `M`/`F`/`D` instructions in `vP`; integer multiply/divide uses software routines).
* **No tail calls**: Guest and native objects must be compiled with `-fno-optimize-sibling-calls` (enforced by `./o clang`).
* **Data access across domains**: `STT_OBJECT` symbols cannot reside in `.text` inside `vP`. Read-only data moved into `vP` via `vp.include_sections` can only be loaded by interpreted guest code, not dereferenced directly by native code.
* **Compiler support**: Requires Clang + LLD (`gcc`/GNU `ld` are not supported).
* **Interrupts**: Asynchronous interrupt delivery while executing inside the remapped interpreter context is not yet supported.

---

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT License](LICENSE-MIT) at your option.
