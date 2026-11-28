import argparse
import difflib
import os
from pathlib import Path
import re
import sys
from typing import Dict, List, Optional

from orchestrator.clang import run_clang_wrapper
from orchestrator.config import Config, ConfigError, load_config, parse_addr
from orchestrator.pipeline_native import build_native
from orchestrator.pipeline_sseocb import build_sseocb
from orchestrator.runner import run_sim
from orchestrator.toolchain import Toolchain, ToolchainError


def verify_output(
    actual: str, expected_path: Optional[Path], required: bool = False
) -> bool:
    if expected_path is None:
        return False
    if not expected_path.exists():
        if required:
            raise ToolchainError(f"Expected output file not found: {expected_path}")
        return False
    expected = expected_path.read_text().replace("\r\n", "\n")
    actual_norm = actual.replace("\r\n", "\n")
    if actual_norm.strip() != expected.strip():
        diff = "\n".join(
            difflib.unified_diff(
                expected.splitlines(keepends=True),
                actual_norm.splitlines(keepends=True),
                fromfile="expected",
                tofile="actual",
            )
        )
        raise ToolchainError(f"Output verification failed!\nDiff:\n{diff}")
    return True


def print_size_report(
    toolchain: Toolchain, elf_path: Path, quiet: bool = False
) -> Optional[int]:
    try:
        display_path = elf_path.relative_to(Path.cwd())
    except ValueError:
        display_path = elf_path

    # Identify NOBITS (RAM-only uninitialized data) sections to exclude them from Flash total
    nobits_sections = set()
    try:
        res_elf = toolchain.run(
            [toolchain.llvm_readelf, "-S", str(display_path)]
        )
        for l in res_elf.stdout.splitlines():
            parts_elf = l.split()
            if len(parts_elf) >= 3 and "NOBITS" in parts_elf:
                idx = parts_elf.index("NOBITS")
                if idx > 0:
                    nobits_sections.add(parts_elf[idx - 1])
    except Exception:
        pass

    res = toolchain.run([toolchain.llvm_size, "-A", str(display_path)])
    lines = res.stdout.splitlines()
    if len(lines) < 2:
        return None

    ignored = {".comment", ".riscv.attributes"}
    new_lines = []
    total_size = 0
    orig_vp: Optional[int] = None
    comp_vp: Optional[int] = None
    header_len = 0

    has_sub_text = any(
        len(l.split()) >= 3 and l.split()[0].startswith(".text.")
        for l in lines
    )
    total_text_size = 0
    if has_sub_text:
        for l in lines:
            p = l.split()
            if len(p) >= 3 and (p[0] == ".text" or p[0].startswith(".text.")):
                try:
                    total_text_size += int(p[1])
                except ValueError:
                    pass

    for line in lines:
        parts = line.split()
        if not parts:
            continue
        if parts[0] in ignored:
            continue
        if parts[0] == "section":
            header_len = len(line)
            new_lines.append(line)
            continue
        if parts[0] == "Total" and len(parts) >= 2:
            old_tot = parts[1]
            prefix = line[: line.rfind(old_tot)]
            width = len(parts[1]) + len(prefix) - len("Total")
            new_lines.append(f"Total{total_size:>{width}}")
            continue

        if len(parts) >= 3 and parts[0] != "section":
            name = parts[0]
            if has_sub_text and name.startswith(".text."):
                try:
                    sz = int(parts[1])
                    total_size += sz
                except ValueError:
                    pass
                continue

            try:
                sz = int(parts[1])
                display_sz = total_text_size if (has_sub_text and name == ".text") else sz
                if name == ".__sseocb_g.vP" or name == "__sseocb_g.vP":
                    orig_vp = sz
                elif name == ".__sseocb_i.vP" or name == "__sseocb_i.vP":
                    comp_vp = sz

                is_nobits = (
                    name in nobits_sections
                    or name == ".bss"
                    or name.startswith(".bss.")
                    or name.startswith(".sbss")
                    or name == ".__sseocb_i.bss"
                    or name == ".__sseocb_g.vP"
                    or name == "__sseocb_g.vP"
                )
                if not is_nobits:
                    total_size += sz

                idx_sz = line.find(parts[1], len(parts[0]))
                end_sz = idx_sz + len(str(display_sz))
                prefix = f"{name:<31}{display_sz:>10}"
                addr_val = int(parts[2])
                addr_hex = f"0x{addr_val:x}" if addr_val != 0 else "0"
                addr_field_width = (
                    max(len(addr_hex) + 1, header_len - len(prefix))
                    if header_len > len(prefix)
                    else len(addr_hex) + 2
                )
                new_lines.append(f"{prefix}{addr_hex:>{addr_field_width}}")
                continue
            except ValueError:
                pass
        new_lines.append(line)

    if quiet:
        return total_size

    print("\n".join(new_lines))
    if orig_vp is not None and comp_vp is not None:
        if orig_vp > 0:
            pct = (comp_vp / orig_vp) * 100.0
            print(f"\nvP:     {pct:.1f}%\t ({comp_vp} / {orig_vp} bytes)")
        else:
            print(f"\nvP:     {comp_vp} bytes (g_vP is {orig_vp} bytes)")
    return total_size


def print_sseocb_size_report(
    toolchain: Toolchain,
    sseocb_elf: Path,
    native_elf_path: Optional[Path] = None,
) -> None:
    sseocb_total = print_size_report(toolchain, sseocb_elf)
    if native_elf_path is not None and sseocb_total is not None:
        native_total = print_size_report(toolchain, native_elf_path, quiet=True)
        if native_total:
            pct = (sseocb_total / native_total) * 100.0
            print(f"SSEOCB: {pct:.1f}%\t ({sseocb_total} / {native_total} bytes)")


def print_native_size_report(toolchain: Toolchain, native_elf: Path) -> None:
    print_size_report(toolchain, native_elf)


def parse_cli_args(argv: List[str]) -> Tuple[Config, Toolchain]:
    parser = argparse.ArgumentParser(
        prog="o",
        description="SSEOCB Orchestrator Tool",
    )

    parser.add_argument(
        "--config",
        "-c",
        type=Path,
        default=None,
        help="Path to config.toml (default: ./config.toml)",
    )
    parser.add_argument(
        "-D",
        "--set",
        action="append",
        dest="overrides",
        default=[],
        help="Override config.toml setting (e.g. -D decompressor.name=blaris)",
    )

    # Mode selection
    mode_group = parser.add_mutually_exclusive_group()
    mode_group.add_argument(
        "--native",
        dest="mode",
        action="store_const",
        const="native",
        help="Run native target",
    )
    mode_group.add_argument(
        "--bench",
        dest="mode",
        action="store_const",
        const="bench",
        help="Run benchmark comparison between native and SSEOCB",
    )
    mode_group.add_argument(
        "--sseocb",
        dest="mode",
        action="store_const",
        const="sseocb",
        help="Run SSEOCB target (default)",
    )

    parser.add_argument(
        "--build-only",
        action="store_true",
        help="Build binary without running simulator",
    )
    parser.add_argument(
        "--debug",
        action="store_true",
        help="Launch interactive simulator debugger",
    )
    parser.add_argument(
        "--run",
        "--no-debug",
        dest="run_no_debug",
        action="store_true",
        help="Run headless without debugger",
    )
    parser.add_argument(
        "--print-output",
        "--show-output",
        dest="print_output",
        action="store_true",
        default=None,
        help="Print UART output to stdout",
    )
    parser.add_argument(
        "--size",
        action="store_true",
        help="Print detailed memory size breakdown",
    )
    parser.add_argument(
        "--size-only",
        action="store_true",
        help="Build and print size report without running simulator",
    )
    parser.add_argument(
        "--log",
        action="store_true",
        help="Print every command executed by orchestrator",
    )
    parser.add_argument(
        "--test",
        action="store_true",
        help="Run headless and verify UART output against expected_output",
    )
    parser.add_argument(
        "--profile",
        nargs="?",
        const=True,
        default=None,
        help="Run native binary under profiler and generate section profile",
    )
    parser.add_argument(
        "--profile2",
        type=str,
        default=None,
        help="Run native binary under profiler and generate .dot or .json call/jump graph",
    )

    # Check for legacy positional subcommands: 'run native', 'build sseocb', etc.
    filtered_argv = []
    subcommand = "run"
    pos_mode = None

    idx = 0
    while idx < len(argv):
        arg = argv[idx]
        if arg in ("build", "run") and pos_mode is None:
            subcommand = arg
            if idx + 1 < len(argv) and argv[idx + 1] in (
                "native",
                "sseocb",
                "bench",
            ):
                pos_mode = argv[idx + 1]
                idx += 2
                continue
            idx += 1
            continue
        filtered_argv.append(arg)
        idx += 1

    args = parser.parse_args(filtered_argv)

    mode = args.mode or pos_mode or "sseocb"
    if args.build_only or subcommand == "build":
        subcommand = "build"

    if args.log:
        os.environ["SSEOCB_LOG"] = "1"

    is_debug = args.debug and not args.run_no_debug and not args.test
    print_output = args.print_output
    if print_output is None:
        print_output = not is_debug and not args.size_only

    cli_flags = {
        "print_output": print_output,
        "debug": is_debug,
        "log": args.log,
        "size": args.size,
        "size_only": args.size_only,
        "test": args.test,
        "build_only": (subcommand == "build"),
    }

    config = load_config(
        config_path=args.config,
        overrides=args.overrides,
        mode=mode,
        subcommand=subcommand,
        cli_flags=cli_flags,
    )

    if args.profile is not None:
        if isinstance(args.profile, str):
            p = Path(args.profile)
            config.profile_target = p if p.is_absolute() else (Path.cwd() / p).resolve()
        elif config.vp_profile:
            config.profile_target = config.vp_profile
        else:
            config.profile_target = (config.output_dir / "profile.txt").resolve()

    if args.profile2 is not None:
        if not args.profile2.endswith(".dot") and not args.profile2.endswith(".json"):
            raise ToolchainError(
                f"--profile2 output '{args.profile2}' must end with .dot or .json"
            )
        p = Path(args.profile2)
        config.profile2_target = p if p.is_absolute() else (Path.cwd() / p).resolve()
        config.guest_outline = False
        config.native_outline = False
    else:
        config.profile2_target = None

    toolchain = Toolchain(
        log=config.log,
        tool_features=config.tool_features,
        sim_features=config.sim_features,
        rv32_isa_features=config.rv32_isa_features,
    )

    return config, toolchain


def main(argv: Optional[List[str]] = None) -> int:
    if argv is None:
        argv = sys.argv[1:]

    # Dispatch to clang wrapper if invoked as 'o clang ...'
    if argv and argv[0] == "clang":
        return run_clang_wrapper(argv[1:])

    config: Optional[Config] = None
    try:
        config, toolchain = parse_cli_args(argv)

        # Mode: Profile Native
        if config.profile_target is not None:
            bin_path, entry_addr, elf_path = build_native(config, toolchain)
            sim_res = run_sim(
                toolchain,
                config.memory_ld,
                bin_path,
                entry=entry_addr,
                elf_path=elf_path,
                max_cycles=config.max_cycles,
                debug=False,
                stream_output=config.print_output,
                profile=config.profile_target,
            )
            if config.print_output and not sim_res.streamed:
                print(sim_res.stdout, end="")
            print(f"Native cycles:  {sim_res.cycles:,}")
            if verify_output(
                sim_res.stdout, config.expected_output, required=config.test
            ):
                print("Output verify:  PASSED")
            print(f"Profile saved to: {config.profile_target}")
            if config.test:
                print("TEST: PASSED")
            return 0

        # Mode: Profile2 Native
        if getattr(config, "profile2_target", None) is not None:
            bin_path, entry_addr, elf_path = build_native(config, toolchain)
            sim_res = run_sim(
                toolchain,
                config.memory_ld,
                bin_path,
                entry=entry_addr,
                elf_path=elf_path,
                max_cycles=config.max_cycles,
                debug=False,
                stream_output=config.print_output,
                profile2=config.profile2_target,
            )
            if config.print_output and not sim_res.streamed:
                print(sim_res.stdout, end="")
            print(f"Native cycles:  {sim_res.cycles:,}")
            if verify_output(
                sim_res.stdout, config.expected_output, required=config.test
            ):
                print("Output verify:  PASSED")
            print(f"Profile2 saved to: {config.profile2_target}")
            if config.test:
                print("TEST: PASSED")
            return 0

        # Mode: Build Native
        if config.subcommand == "build" and config.mode == "native":
            bin_path, entry_addr, elf_path = build_native(config, toolchain)
            if not config.size_only:
                print(f"Native binary built: {bin_path} (entry: {entry_addr})")
            if config.size or config.size_only:
                print_native_size_report(toolchain, elf_path)
            return 0

        # Mode: Build SSEOCB
        if config.subcommand == "build" and config.mode == "sseocb":
            bin_path, entry_addr, elf_path = build_sseocb(config, toolchain)
            if not config.size_only:
                print(f"SSEOCB binary built: {bin_path} (entry: {entry_addr})")
            if config.size or config.size_only:
                print_sseocb_size_report(toolchain, elf_path)
            return 0

        # Mode: Run Native
        if config.mode == "native":
            bin_path, entry_addr, elf_path = build_native(config, toolchain)
            if config.size_only:
                print_native_size_report(toolchain, elf_path)
                return 0
            sim_res = run_sim(
                toolchain,
                config.memory_ld,
                bin_path,
                entry=entry_addr,
                elf_path=elf_path,
                max_cycles=config.max_cycles,
                debug=config.debug,
                stream_output=config.print_output,
            )
            if config.print_output and not sim_res.streamed:
                print(sim_res.stdout, end="")
            if not config.debug:
                print(f"Native cycles:  {sim_res.cycles:,}")
                if verify_output(
                    sim_res.stdout, config.expected_output, required=config.test
                ):
                    print("Output verify:  PASSED")
            if config.size:
                print_native_size_report(toolchain, elf_path)
            if config.test:
                print("TEST: PASSED")
            return 0

        # Mode: Run SSEOCB
        if config.mode == "sseocb":
            bin_path, entry_addr, elf_path = build_sseocb(config, toolchain)
            if config.size_only:
                print_sseocb_size_report(toolchain, elf_path)
                return 0
            sim_res = run_sim(
                toolchain,
                config.memory_ld,
                bin_path,
                entry=entry_addr,
                elf_path=elf_path,
                max_cycles=config.max_cycles,
                debug=config.debug,
                stream_output=config.print_output,
            )
            if config.print_output and not sim_res.streamed:
                print(sim_res.stdout, end="")
            if not config.debug:
                print(f"SSEOCB cycles:  {sim_res.cycles:,}")
                if verify_output(
                    sim_res.stdout, config.expected_output, required=config.test
                ):
                    print("Output verify:  PASSED")
            if config.size:
                print_sseocb_size_report(toolchain, elf_path)
            if config.test:
                print("TEST: PASSED")
            return 0

        # Mode: Run Benchmark (Native vs SSEOCB)
        if config.mode == "bench":
            native_bin, native_entry, native_elf = build_native(
                config, toolchain
            )
            sseocb_bin, entry_addr, elf_path = build_sseocb(config, toolchain)

            if config.size_only:
                print_sseocb_size_report(
                    toolchain, elf_path, native_elf_path=native_elf
                )
                return 0

            native_res = run_sim(
                toolchain,
                config.memory_ld,
                native_bin,
                entry=native_entry,
                elf_path=native_elf,
                max_cycles=config.max_cycles,
                debug=False,
                stream_output=False,
            )

            sseocb_res = run_sim(
                toolchain,
                config.memory_ld,
                sseocb_bin,
                entry=entry_addr,
                elf_path=elf_path,
                max_cycles=config.max_cycles,
                debug=False,
                stream_output=config.print_output,
            )

            if config.print_output and not sseocb_res.streamed:
                print(sseocb_res.stdout, end="")

            verified = verify_output(
                native_res.stdout, config.expected_output, required=config.test
            )
            verify_output(
                sseocb_res.stdout, config.expected_output, required=config.test
            )

            if native_res.stdout != sseocb_res.stdout:
                diff = "\n".join(
                    difflib.unified_diff(
                        native_res.stdout.splitlines(),
                        sseocb_res.stdout.splitlines(),
                        fromfile="native",
                        tofile="sseocb",
                        lineterm="",
                    )
                )
                raise ToolchainError(
                    f"Mismatch between native and SSEOCB outputs!\nDiff:\n{diff}"
                )

            slowdown = (
                sseocb_res.cycles / native_res.cycles
                if native_res.cycles > 0
                else 0.0
            )

            print("=== Benchmark Results ===")
            print(f"Native cycles:  {native_res.cycles:,}")
            print(f"SSEOCB cycles:  {sseocb_res.cycles:,}")
            print(f"Slowdown:       {slowdown:.2f}x")
            if verified:
                print("Output verify:  PASSED")
            if config.size:
                print_sseocb_size_report(
                    toolchain, elf_path, native_elf_path=native_elf
                )
            if config.test:
                print("TEST: PASSED")
            return 0

        raise ToolchainError(f"Unknown mode: {config.mode}")

    except (ToolchainError, ConfigError) as e:
        if config and config.test:
            print("TEST: FAILED")
        print(f"Error: {e}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
