import os
from pathlib import Path
import re
import shutil
import sys
from typing import Callable, Dict, Tuple
from orchestrator.config import Config
from orchestrator.pipeline_native import compile_rv32e_if_source, get_region_aliases
from orchestrator.toolchain import Toolchain, ToolchainError

CompressorFn = Callable[[Path, Path, Toolchain, Config], Path]


def compress_noop(raw_bin: Path, out_dir: Path, toolchain: Toolchain, config: Config) -> Path:
    """No-op compression hook: leaves payload uncompressed."""
    compressed_bin = out_dir / "vP_compressed.bin"
    shutil.copyfile(raw_bin, compressed_bin)
    return compressed_bin


def compress_blaris(raw_bin: Path, out_dir: Path, toolchain: Toolchain, config: Config) -> Path:
    """Blaris compression hook using C blaris compressor."""
    compressed_bin = out_dir / "vP_compressed.bin"
    blaris_bin = toolchain.ensure_blaris_compress(config.blaris_checkpoints_dist_pow2)
    toolchain.run([
        blaris_bin,
        raw_bin.resolve(),
        compressed_bin.resolve(),
    ])
    return compressed_bin


def compress_graemi(raw_bin: Path, out_dir: Path, toolchain: Toolchain, config: Config) -> Path:
    """Graemi compression hook using tool compress-graemi."""
    compressed_bin = out_dir / "vP_compressed.bin"
    cmd = [
        toolchain.tool,
        "compress-graemi",
        raw_bin.resolve(),
        compressed_bin.resolve(),
    ]
    if config.graemi_checkpoints > 0:
        cmd.append(str(config.graemi_checkpoints))
    toolchain.run(cmd)
    return compressed_bin


COMPRESSORS: Dict[str, CompressorFn] = {
    "noop": compress_noop,
    "blaris": compress_blaris,
    "graemi": compress_graemi,
}


def register_compressor(name: str, compressor_fn: CompressorFn) -> None:
    COMPRESSORS[name.lower()] = compressor_fn


def compress_payload(
    config: Config,
    toolchain: Toolchain,
    raw_payload: Path,
    out_dir: Path,
) -> Path:
    """Runs the compression hook matching config.decompressor and returns the compressed payload path."""
    dec_norm = config.decompressor.lower()
    compressor = COMPRESSORS.get(dec_norm)
    if not compressor:
        known = ", ".join(sorted(COMPRESSORS.keys()))
        raise ToolchainError(
            f"Unsupported decompressor/compressor '{config.decompressor}'. Supported: {known}"
        )
    return compressor(raw_payload, out_dir, toolchain, config)


def generate_vp_assembly(payload_bin: Path, vp_s: Path) -> None:
    """Generates the assembly wrapper embedding the payload into section .__sseocb_i.vP."""
    payload_abs = payload_bin.resolve()
    vp_s.write_text(f"""\
.section .__sseocb_i.vP, "a", @progbits
.globl __sseocb_i_vpbase
.globl __sseocb_i_vpend
.p2align 2
__sseocb_i_vpbase:
    .incbin "{payload_abs}"
__sseocb_i_vpend:
""")


def parse_int_stack_size(memory_ld: Path) -> int:
    """Parses the length of the INT_STACK region from a linker script."""
    text = memory_ld.read_text()
    pattern = r"\bINT_STACK\b[^:]*:\s*(?:ORIGIN|org|o)\s*=\s*[^,]+\s*,\s*(?:LENGTH|len|l)\s*=\s*([^\s,;}]+)"
    m = re.search(pattern, text, re.IGNORECASE)
    if not m:
        raise ToolchainError(f"Could not parse INT_STACK length from {memory_ld}")
    from orchestrator.config import parse_size
    return parse_size(m.group(1).strip())


def build_interpreter(config: Config, toolchain: Toolchain, out: Path) -> Path:
    """Builds, localizes, remaps, and promotes the interpreter object to rv32i."""
    extra_features = list(config.int_features)
    for f in config.rv32_isa_features:
        if f == "disable-safety" and "disable-safety" not in extra_features:
            extra_features.append("disable-safety")
    int_a = toolchain.ensure_int_lib(
        decompressor=config.decompressor,
        extra_features=extra_features,
        prefetch_size=config.prefetch_size,
        blaris_checkpoints_dist_pow2=config.blaris_checkpoints_dist_pow2,
    )
    int_ld = toolchain.repo_root / "crates" / "int" / "int.ld"
    int_o = out / "int.o"

    toolchain.run([
        toolchain.ld_lld,
        "-r",
        "-T",
        int_ld,
        "--gc-sections",
        "-u",
        "__sseocb_i_main",
        int_a,
        "-o",
        int_o,
    ])

    # Localize internal interpreter symbols (e.g. compiler_builtins like __mulsi3)
    # so they do not collide with or get overridden by guest/native symbols.
    toolchain.run([
        toolchain.llvm_objcopy,
        "--wildcard",
        "--keep-global-symbol",
        "__sseocb_*",
        int_o,
    ])

    int_remapped = out / "int-remapped.o"
    toolchain.run([
        toolchain.tool,
        "remap",
        int_o,
        int_remapped,
    ])

    int_promoted = out / "int-promoted.o"
    toolchain.run([
        toolchain.tool,
        "promote",
        int_remapped,
        int_promoted,
        "rv32i",
    ])
    return int_promoted


def get_main_stack_frame_size(int_promoted_o: Path, toolchain: Toolchain) -> int:
    """Inspects __sseocb_i_main in int-promoted.o to find the stack frame allocation.

    Finds the first instruction involving x17 (the interpreter stack pointer),
    which is 'addi x17, x17, -M', and returns M.
    """
    res = toolchain.run([
        toolchain.llvm_objdump,
        "-d",
        "-M", "numeric",
        "--disassemble-symbols=__sseocb_i_main",
        str(int_promoted_o),
    ])
    in_main = False
    for line in res.stdout.splitlines():
        if "<__sseocb_i_main>:" in line:
            in_main = True
            continue
        if in_main:
            line_s = line.strip()
            if not line_s or line_s.endswith(">:"):
                continue
            m = re.match(r"^[0-9a-fA-F]+:\s+([0-9a-fA-F]{8})\s+(.*)$", line_s)
            if m:
                hex_inst = m.group(1)
                asm_text = m.group(2)
                if "x17" in asm_text:
                    addi_m = re.search(r"addi\s+x17,\s*x17,\s*(-?(?:0x[0-9a-fA-F]+|\d+))", asm_text)
                    if addi_m:
                        imm = int(addi_m.group(1), 0)
                        return -imm if imm < 0 else imm
                    inst = int(hex_inst, 16)
                    opcode = inst & 0x7f
                    rd = (inst >> 7) & 0x1f
                    funct3 = (inst >> 12) & 0x7
                    rs1 = (inst >> 15) & 0x1f
                    if opcode == 0x13 and funct3 == 0 and rd == 17 and rs1 == 17:
                        imm = inst >> 20
                        if imm >= 0x800:
                            imm -= 0x1000
                        return -imm if imm < 0 else imm
                    raise ToolchainError(
                        f"First instruction involving x17 in __sseocb_i_main is not 'addi x17, x17, -M': {asm_text}"
                    )
    raise ToolchainError(f"Could not find __sseocb_i_main in {int_promoted_o}")


def build_sseocb(config: Config, toolchain: Toolchain) -> Tuple[Path, str, Path]:
    out = config.output_dir
    out.mkdir(parents=True, exist_ok=True)

    guest_obj = compile_rv32e_if_source(
        config.guest_obj,
        out / "guest-compiled.o",
        config,
        toolchain,
        is_guest=True,
    )

    native_obj = None
    if config.guest_native_obj:
        native_obj = compile_rv32e_if_source(
            config.guest_native_obj,
            out / "guest-native-compiled.o",
            config,
            toolchain,
        )

    # 0. Build interpreter early so its frame size is available for GN-Splitter
    int_promoted = build_interpreter(config, toolchain, out)

    # 0.5. Partition objects if gn_split is enabled
    if config.gn_split_enable:
        if not config.gn_split_profile:
            raise ToolchainError(
                "gn_split.enable is true, but gn_split.profile is not specified"
            )
        if not config.gn_split_profile.exists():
            raise ToolchainError(
                f"gn_split.profile not found: {config.gn_split_profile}"
            )
        if not config.memory_ld.exists():
            raise ToolchainError(
                f"memory_ld not found: {config.memory_ld}"
            )

        int_stack = parse_int_stack_size(config.memory_ld)
        init_stack = get_main_stack_frame_size(int_promoted, toolchain)
        transition_size = 64 + init_stack

        split_json = out / "split.json"
        gn_splitter = toolchain.gn_splitter
        if not gn_splitter.exists():
            raise ToolchainError(f"gn-splitter.py not found at: {gn_splitter}")

        split_cmd = [
            sys.executable,
            str(gn_splitter.resolve()),
            "--profile",
            str(config.gn_split_profile.resolve()),
            "--budget",
            str(config.gn_split_budget),
            "--int-stack",
            str(int_stack),
            "--init-stack",
            str(init_stack),
            "--transition-size",
            str(transition_size),
            "--output",
            str(split_json.resolve()),
        ]
        split_res = toolchain.run(split_cmd)
        if not toolchain.log:
            if split_res.stdout:
                print(split_res.stdout, end="", flush=True)
            if split_res.stderr:
                print(split_res.stderr, end="", file=sys.stderr, flush=True)

        out_guest = out / f"{guest_obj.stem}-split.o"
        out_native = out / (
            f"{native_obj.stem}-split.o"
            if native_obj
            else f"{guest_obj.stem}-native-split.o"
        )

        tool_split_cmd = [
            toolchain.tool,
            "split",
            "--guest",
            str(guest_obj.resolve()),
            "--split",
            str(split_json.resolve()),
            "--out-guest",
            str(out_guest.resolve()),
            "--out-native",
            str(out_native.resolve()),
            "--entry",
            config.entry,
        ]
        if native_obj:
            tool_split_cmd.extend(["--native", str(native_obj.resolve())])

        toolchain.run(tool_split_cmd)

        guest_obj = out_guest
        native_obj = out_native

    # 1. Promote guest object to rv32ic
    guest_promoted = out / "guest-promoted.o"
    guest_target = "rv32ic"
    toolchain.run([
        toolchain.tool,
        "promote",
        guest_obj,
        guest_promoted,
        guest_target,
    ])

    # 2. Promote guest native object to rv32ic (or rv32i) if present
    native_promoted = None
    if native_obj:
        native_promoted = out / "guest-native-promoted.o"
        native_target = "rv32ic" if config.native_rvc else "rv32i"
        toolchain.run([
            toolchain.tool,
            "promote",
            native_obj,
            native_promoted,
            native_target,
        ])

    # 3. Discovery link for section GC (if gc_sections is enabled)
    live_sections_file = None
    if config.gc_sections:
        discovery_o = out / "gc_discovery.o"
        discovery_map = out / "gc_discovery.map"
        discovery_cmd = [
            toolchain.clang,
            "--target=riscv32",
            "-march=rv32ic",
            "-mabi=ilp32",
            "-mno-relax",
            "-nostdlib",
            "-fuse-ld=lld",
            "-u",
            config.entry,
            "-Wl,--gc-sections",
            "-Wl,--unresolved-symbols=ignore-all",
            "-Wl,-e,0",
            f"-Wl,-Map={discovery_map.resolve()}",
            guest_promoted,
        ]
        if native_promoted:
            discovery_cmd.append(native_promoted)
        if config.guest_ld:
            discovery_cmd.append(f"-Wl,-T,{config.guest_ld.resolve()}")
        if config.guest_native_ld:
            discovery_cmd.append(f"-Wl,-T,{config.guest_native_ld.resolve()}")
        discovery_cmd.extend(config.guest_linker_flags)
        discovery_cmd.extend(config.native_linker_flags)
        discovery_cmd.extend(["-o", discovery_o])
        toolchain.run(discovery_cmd)

        live_sections = set()
        sec_pattern = re.compile(r"guest-promoted\.o:\(([^)]+)\)")
        with open(discovery_map, "r", encoding="utf-8") as f:
            for line in f:
                m = sec_pattern.search(line)
                if m:
                    live_sections.add(m.group(1))

        live_sections_file = out / "live_sections.txt"
        with open(live_sections_file, "w", encoding="utf-8") as f:
            for sec in sorted(live_sections):
                f.write(f"{sec}\n")

    # 4. Pre-pass
    pre_cmd = [
        toolchain.tool,
        "pre",
        guest_obj,
        out,
        "--vpbase",
        f"0x{config.vpbase:08x}",
        "--vpsize",
        f"0x{config.vpsize:x}",
        "--entry",
        config.entry,
    ]
    if native_obj:
        pre_cmd.extend(["--native", str(native_obj)])
    if config.vp_profile:
        pre_cmd.extend(["--profile", str(config.vp_profile)])
    for sec in config.include_sections:
        pre_cmd.extend(["--include-section", sec])
    if live_sections_file:
        pre_cmd.extend(["--live-sections", str(live_sections_file.resolve())])
    toolchain.run(pre_cmd)

    # 4. Generate board linker script
    board_ld = out / "board.ld"
    aliases = get_region_aliases(config.memory_ld)
    rodata_patterns = [".rodata", ".rodata.*", ".srodata", ".srodata.*"]
    if config.include_sections:
        rodata_items = []
        for pat in rodata_patterns:
            excluded = any(
                inc == pat
                or (inc.endswith("*") and pat.startswith(inc[:-1]))
                or (pat.endswith("*") and inc.startswith(pat[:-1]))
                for inc in config.include_sections
            )
            if excluded:
                rodata_items.append(f"EXCLUDE_FILE(*guest-promoted.o) {pat}")
            else:
                rodata_items.append(pat)
        rodata_match = " ".join(rodata_items)
    else:
        rodata_match = " ".join(rodata_patterns)

    board_ld.write_text(f"""\
{aliases}
SECTIONS
{{
    .data : {{
        . = ALIGN(4);
        KEEP(*(.data .data.* .sdata .sdata.*))
        . = ALIGN(4);
    }} > RAM AT > DFLASH
    _sdata = ADDR(.data);
    _edata = ADDR(.data) + SIZEOF(.data);
    _sidata = LOADADDR(.data);

    .rodata : {{
        . = ALIGN(4);
        KEEP(*({rodata_match}))
        . = ALIGN(4);
    }} > DFLASH

    .bss : {{
        . = ALIGN(4);
        KEEP(*(.bss .bss.* .sbss .sbss.*))
        KEEP(*(COMMON))
        . = ALIGN(4);
    }} > RAM
    _sbss = ADDR(.bss);
    _ebss = ADDR(.bss) + SIZEOF(.bss);

    .__sseocb_i.plt : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.plt))
        . = ALIGN(4);
    }} > IFLASH

    .__sseocb_g.native : {{
        . = ALIGN(4);
        KEEP(*guest-native-promoted.o(.text .text.*))
        . = ALIGN(4);
    }} > IFLASH

    # everything below does not exist during guest pre

    .__sseocb_i.plt_offsets : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.plt_offsets))
        . = ALIGN(4);
    }} > DFLASH

    .__sseocb_i.decompressor : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.decompressor .__sseocb_i.decompressor.*))
        . = ALIGN(4);
    }} > IFLASH

    .__sseocb_i.text : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.text .__sseocb_i.text.*))
        . = ALIGN(4);
    }} > IFLASH

    .__sseocb_i.bridge : {{
        . = ALIGN(4);
        KEEP(*(__sseocb_i.bridge))
        . = ALIGN(4);
    }} > IFLASH

    .__sseocb_i.rodata : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.rodata .__sseocb_i.rodata.*))
        KEEP(*(.__sseocb_i.decompressor.rodata .__sseocb_i.decompressor.rodata.*))
        . = ALIGN(4);
    }} > DFLASH

    .__sseocb_i.data : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.data .__sseocb_i.data.*))
        . = ALIGN(4);
    }} > RAM AT > DFLASH
    _i_sdata = ADDR(.__sseocb_i.data);
    _i_edata = ADDR(.__sseocb_i.data) + SIZEOF(.__sseocb_i.data);
    _i_sidata = LOADADDR(.__sseocb_i.data);

    .__sseocb_i.bss : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.bss .__sseocb_i.bss.*))
        . = ALIGN(4);
    }} > RAM
    _i_sbss = ADDR(.__sseocb_i.bss);
    _i_ebss = ADDR(.__sseocb_i.bss) + SIZEOF(.__sseocb_i.bss);

    .__sseocb_i.vP : {{
        . = ALIGN(4);
        KEEP(*(.__sseocb_i.vP))
        . = ALIGN(4);
    }} > DFLASH

    _g_stack_top = ORIGIN(STACK) + LENGTH(STACK);
    _i_stack_top = ORIGIN(INT_STACK) + LENGTH(INT_STACK);
}}
""")

    trampolines_s = out / "trampolines.s"
    virtual_ld = out / "virtual.ld"
    plt_ld = out / "plt.ld"
    plt_wrap = out / "plt.wrap"

    # 5. Pre-link to generate pre.o
    pre_o = out / "pre.o"
    pre_map = out / "pre.map"

    pre_link_cmd = [
        toolchain.clang,
        "--target=riscv32",
        "-march=rv32ic",
        "-mabi=ilp32",
        "-mno-relax",
        "-nostdlib",
        "-fuse-ld=lld",
        "-u",
        config.entry,
        f"-Wl,-T,{config.memory_ld.resolve()}",
        f"-Wl,-T,{board_ld.resolve()}",
    ]
    if config.gc_sections:
        pre_link_cmd.append("-Wl,--gc-sections")

    if config.guest_ld:
        pre_link_cmd.append(f"-Wl,-T,{config.guest_ld.resolve()}")
    if config.guest_native_ld:
        pre_link_cmd.append(f"-Wl,-T,{config.guest_native_ld.resolve()}")

    pre_link_cmd.extend([
        f"-Wl,-T,{virtual_ld.resolve()}",
        f"-Wl,-T,{plt_ld.resolve()}",
        f"-Wl,@{plt_wrap.resolve()}",
    ])

    pre_link_cmd.extend([
        "-Wl,--unresolved-symbols=ignore-all",
        "-Wl,-e,0",
        f"-Wl,-Map={pre_map.resolve()}",
        guest_promoted,
        trampolines_s,
    ])

    if native_promoted:
        pre_link_cmd.append(native_promoted)

    pre_link_cmd.extend(config.guest_linker_flags)
    pre_link_cmd.extend(config.native_linker_flags)
    pre_link_cmd.extend(["-o", pre_o])

    toolchain.run(pre_link_cmd)

    # 5.5. Transcode payload instructions unconditionally
    toolchain.run([
        toolchain.tool,
        "transcode",
        pre_o,
    ])

    # 6. Post-pass: extract payload & generate plt_vP.s and vP.s
    toolchain.run([
        toolchain.tool,
        "post",
        pre_o,
        out,
    ])

    # 7. Compression hook: compress payload and update vP.s
    raw_payload = out / "vP_raw.bin"
    compressed_payload = compress_payload(config, toolchain, raw_payload, out)
    vp_s = out / "vP.s"
    generate_vp_assembly(compressed_payload, vp_s)

    # 8-10. Interpreter already built and promoted in step 0 (int_promoted)

    # 11. Assemble bridge
    bridge_s = toolchain.repo_root / "crates" / "int" / "src" / "bridge.s"
    bridge_o = out / "bridge.o"
    toolchain.run([
        toolchain.clang,
        "--target=riscv32",
        "-march=rv32ic",
        "-mabi=ilp32",
        "-mno-relax",
        "-ffreestanding",
        "-nostdlib",
        "-c",
        bridge_s,
        "-o",
        bridge_o,
    ])

    # 12. Final link
    final_o = out / "final.o"
    final_map = out / "final.map"
    plt_vp_s = out / "plt_vP.s"
    vp_s = out / "vP.s"

    final_link_cmd = [
        toolchain.clang,
        "--target=riscv32",
        "-march=rv32ic",
        "-mabi=ilp32",
        "-mno-relax",
        "-nostdlib",
        "-fuse-ld=lld",
        f"-Wl,-T,{config.memory_ld.resolve()}",
        f"-Wl,-T,{board_ld.resolve()}",
    ]
    if config.gc_sections:
        final_link_cmd.append("-Wl,--gc-sections")

    if config.guest_ld:
        final_link_cmd.append(f"-Wl,-T,{config.guest_ld.resolve()}")
    if config.guest_native_ld:
        final_link_cmd.append(f"-Wl,-T,{config.guest_native_ld.resolve()}")

    final_link_cmd.extend([
        f"-Wl,-T,{virtual_ld.resolve()}",
        f"-Wl,-T,{plt_ld.resolve()}",
        f"-Wl,@{plt_wrap.resolve()}",
    ])

    final_link_cmd.extend([
        "-Wl,-e,__sseocb_i_entry",
        f"-Wl,-Map={final_map.resolve()}",
        guest_promoted,
        trampolines_s,
        plt_vp_s,
        vp_s,
        bridge_o,
        int_promoted,
    ])

    if native_promoted:
        final_link_cmd.append(native_promoted)

    final_link_cmd.extend(config.guest_linker_flags)
    final_link_cmd.extend(config.native_linker_flags)
    final_link_cmd.extend(["-o", final_o])

    toolchain.run(final_link_cmd)

    # 13. Extract entry address
    readelf_res = toolchain.run([
        toolchain.llvm_readelf,
        "-h",
        final_o,
    ])
    match = re.search(r"Entry point address:\s+(0x[0-9a-fA-F]+|\d+)", readelf_res.stdout)
    if not match:
        raise ToolchainError(f"Could not parse entry point address from readelf output:\n{readelf_res.stdout}")
    entry_addr = match.group(1)

    return final_o, entry_addr, final_o
