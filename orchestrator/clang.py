import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
from typing import List, Optional

from orchestrator.config import Config, load_config


def find_tool(name: str) -> Path:
    found = shutil.which(name)
    if not found:
        raise RuntimeError(f"Required tool '{name}' not found in PATH")
    return Path(found)


def get_repo_root() -> Path:
    return Path(__file__).resolve().parent.parent


def get_tool_binary(
    repo_root: Path, tool_features: Optional[List[str]] = None
) -> Path:
    for candidate in [
        repo_root / "target" / "release" / "tool",
        repo_root / "target" / "debug" / "tool",
    ]:
        if candidate.exists() and os.access(candidate, os.X_OK):
            return candidate

    found = shutil.which("tool")
    if found:
        return Path(found)

    # Attempt to build tool via cargo if not found
    cargo = shutil.which("cargo")
    if cargo:
        build_cmd = [
            cargo,
            "build",
            "--release",
            "--manifest-path",
            str(repo_root / "Cargo.toml"),
            "-p",
            "tool",
        ]
        if tool_features:
            build_cmd.extend(["--features", ",".join(tool_features)])
        subprocess.run(build_cmd, check=True)
        release_bin = repo_root / "target" / "release" / "tool"
        if release_bin.exists():
            return release_bin

    raise RuntimeError("Could not find or build 'tool' binary")


def run_cmd(cmd: List[str], log: bool = False) -> int:
    if log:
        print(f"+ {shlex.join(cmd)}", flush=True)
    res = subprocess.run(cmd)
    return res.returncode


def run_clang_wrapper(argv: List[str]) -> int:
    usage = """\
Usage: o clang [--config <path>] [-D key=val...] <mode> [clang-args...]
Modes:
  guest         Compile guest C/assembly code to object with globalization
  native        Compile native C/assembly code to object
  guest-merge   Merge multiple guest object files into a relocatable .o
  native-merge  Merge multiple native object files into a relocatable .o
"""
    if not argv:
        print(usage, file=sys.stderr)
        return 1

    config_path: Optional[Path] = None
    overrides: List[str] = []

    # Parse any leading --config or -D options
    i = 0
    while i < len(argv):
        arg = argv[i]
        if arg in ("--config", "-c") and i + 1 < len(argv):
            config_path = Path(argv[i + 1])
            i += 2
        elif arg in ("-D", "--set") and i + 1 < len(argv):
            overrides.append(argv[i + 1])
            i += 2
        elif arg.startswith("-D"):
            overrides.append(arg[2:])
            i += 1
        else:
            break

    if i >= len(argv):
        print(usage, file=sys.stderr)
        return 1

    mode = argv[i]
    clang_args = argv[i + 1 :]

    config = load_config(config_path=config_path, overrides=overrides)
    clang = find_tool("clang")
    repo_root = get_repo_root()
    log = config.log or (os.environ.get("SSEOCB_LOG") == "1")

    common_flags = [
        "--target=riscv32",
        "-mabi=ilp32e",
        "-mno-relax",
        "-ffreestanding",
        "-nostdlib",
        "-ffunction-sections",
    ]

    has_compile_or_special = any(
        arg in ("-c", "-S", "-E", "-M", "-MM", "--version", "-v", "-###")
        for arg in clang_args
    )

    if mode == "guest":
        march = "rv32ec"
        opt = f"-O{config.guest_opt_level}"
        cmd = [
            str(clang),
            *common_flags,
            f"-march={march}",
            "-fno-optimize-sibling-calls",
            "-fno-addrsig",
            opt,
            *config.guest_c_flags,
        ]
        if not config.guest_outline:
            cmd.append("-mno-outline")
        if not has_compile_or_special:
            cmd.append("-c")
        cmd.extend(clang_args)

        ret = run_cmd(cmd, log=log)
        if ret != 0:
            return ret

        # Determine output object file for globalization
        out_obj: Optional[str] = None
        for idx, arg in enumerate(clang_args):
            if arg == "-o" and idx + 1 < len(clang_args):
                out_obj = clang_args[idx + 1]
                break
            elif not out_obj and arg.endswith((".c", ".s", ".S")):
                out_obj = f"{Path(arg).stem}.o"

        if out_obj and Path(out_obj).is_file():
            tool = get_tool_binary(repo_root, tool_features=config.tool_features)
            return run_cmd([str(tool), "globalize", out_obj], log=log)

        return 0

    elif mode == "native":
        march = "rv32ec" if config.native_rvc else "rv32e"
        opt = f"-O{config.native_opt_level}"
        cmd = [
            str(clang),
            *common_flags,
            f"-march={march}",
            "-fno-optimize-sibling-calls",
            "-fno-addrsig",
            opt,
            *config.native_c_flags,
        ]
        if not config.native_outline:
            cmd.append("-mno-outline")
        if not has_compile_or_special:
            cmd.append("-c")
        cmd.extend(clang_args)

        return run_cmd(cmd, log=log)

    elif mode == "guest-merge":
        march = "rv32ec"
        cmd = [
            str(clang),
            *common_flags,
            f"-march={march}",
            "-r",
            "-fuse-ld=lld",
            *config.guest_c_flags,
            *clang_args,
        ]
        return run_cmd(cmd, log=log)

    elif mode == "native-merge":
        march = "rv32ec" if config.native_rvc else "rv32e"
        cmd = [
            str(clang),
            *common_flags,
            f"-march={march}",
            "-r",
            "-fuse-ld=lld",
            *config.native_c_flags,
            *clang_args,
        ]
        return run_cmd(cmd, log=log)

    else:
        print(f"Error: Unknown mode '{mode}'", file=sys.stderr)
        print(usage, file=sys.stderr)
        return 1
