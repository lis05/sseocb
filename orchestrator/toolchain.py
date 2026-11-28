import os
from pathlib import Path
import shlex
import shutil
import subprocess
import sys
from typing import Dict, List, Optional, Union


class ToolchainError(RuntimeError):
    pass


class Toolchain:
    def __init__(
        self,
        repo_root: Optional[Path] = None,
        log: bool = False,
        build_crates: bool = True,
        tool_features: Optional[List[str]] = None,
        sim_features: Optional[List[str]] = None,
        rv32_isa_features: Optional[List[str]] = None,
    ):
        if repo_root is None:
            repo_root = Path(__file__).resolve().parent.parent
        self.repo_root = repo_root
        self.log = log
        self.tool_features = tool_features or []
        self.sim_features = sim_features or []
        self.rv32_isa_features = rv32_isa_features or []

        self.clang = self._find_tool("clang")
        self.ld_lld = self._find_tool("ld.lld")
        self.llvm_ar = self._find_tool("llvm-ar")
        self.llvm_objcopy = self._find_tool("llvm-objcopy")
        self.llvm_readelf = self._find_tool("llvm-readelf")
        self.llvm_objdump = self._find_tool("llvm-objdump")
        self.llvm_size = self._find_tool("llvm-size")
        self.cargo = self._find_tool("cargo")
        self.clang_guest = self.repo_root / "scripts" / "clang-guest"
        self.gn_splitter = self.repo_root / "gn-splitter.py"

        self._host_crates_built = False
        if build_crates:
            self.build_host_crates()

        self.sim = self._get_target_bin("sim")
        self.tool = self._get_target_bin("tool")

    def _find_tool(self, name: str) -> Path:
        found = shutil.which(name)
        if not found:
            raise ToolchainError(f"Required tool '{name}' not found in PATH")
        return Path(found)

    def build_host_crates(self, force: bool = False) -> None:
        """Build crates/tool, crates/rv32-isa, and crates/sim in release mode before running anything."""
        if self._host_crates_built and not force:
            return

        has_any_features = bool(
            self.tool_features or self.sim_features or self.rv32_isa_features
        )
        if not has_any_features:
            self.run(
                [
                    self.cargo,
                    "build",
                    "--release",
                    "--manifest-path",
                    str(self.repo_root / "Cargo.toml"),
                    "-p",
                    "tool",
                    "-p",
                    "rv32-isa",
                    "-p",
                    "sim",
                ],
                cwd=self.repo_root,
            )
        else:
            packages = [
                ("rv32-isa", self.rv32_isa_features),
                ("tool", self.tool_features),
                ("sim", self.sim_features),
            ]
            for pkg, feats in packages:
                cmd = [
                    self.cargo,
                    "build",
                    "--release",
                    "--manifest-path",
                    str(self.repo_root / "Cargo.toml"),
                    "-p",
                    pkg,
                ]
                if feats:
                    cmd.extend(["--features", ",".join(feats)])
                self.run(cmd, cwd=self.repo_root)

        self._host_crates_built = True

    def _get_target_bin(self, crate_name: str) -> Path:
        bin_path = self.repo_root / "target" / "release" / crate_name
        self.build_host_crates()
        if not bin_path.exists():
            raise ToolchainError(f"Failed to find or build '{crate_name}' at {bin_path}")
        return bin_path

    def _ensure_target_bin(self, crate_name: str) -> Path:
        return self._get_target_bin(crate_name)

    def ensure_int_lib(
        self,
        decompressor: str = "noop",
        extra_features: Optional[List[str]] = None,
        prefetch_size: int = 8,
        blaris_checkpoints_dist_pow2: Optional[int] = None,
    ) -> Path:
        int_a = (
            self.repo_root
            / "target"
            / "riscv32e-unknown-none-elf"
            / "release"
            / "libint.a"
        )
        stamp_file = int_a.parent / ".decompressor"
        dec_norm = decompressor.lower()

        features = [f"{dec_norm}-dec"]
        if extra_features:
            features.extend(extra_features)
        feature_str = ",".join(features)
        feature_args = ["--no-default-features", "--features", feature_str]

        env = os.environ.copy()
        existing_rustflags = env.get("RUSTFLAGS", "")
        env["RUSTFLAGS"] = f"{existing_rustflags} -Zunstable-options -Cpanic=immediate-abort".strip()
        env["SSEOCB_PREFETCH_SIZE"] = str(prefetch_size)
        blaris_level = env.get("SSEOCB_BLARIS_LEVEL", "7")
        env["SSEOCB_BLARIS_LEVEL"] = blaris_level
        if blaris_checkpoints_dist_pow2 is not None:
            env["SSEOCB_BLARIS_CHECKPOINTS_DIST_POW2"] = str(blaris_checkpoints_dist_pow2)
        else:
            env.pop("SSEOCB_BLARIS_CHECKPOINTS_DIST_POW2", None)
        env["CLANG"] = str(self.clang)
        env["LLVM_AR"] = str(self.llvm_ar)

        self.run(
            [
                self.cargo,
                "+nightly",
                "build",
                "-p",
                "int",
                "--release",
                "--target",
                "riscv32e-unknown-none-elf",
                "-Z",
                "build-std=core,compiler_builtins",
                *feature_args,
            ],
            cwd=self.repo_root,
            env=env,
        )
        int_a.parent.mkdir(parents=True, exist_ok=True)
        stamp_file.write_text(
            f"{feature_str}:prefetch={prefetch_size}:blaris_level={blaris_level}:blaris={blaris_checkpoints_dist_pow2}"
        )

        if not int_a.exists():
            raise ToolchainError(f"Failed to find or build 'libint.a' at {int_a}")
        return int_a

    def ensure_blaris_compress(self, spread_log: Optional[int] = None) -> Path:
        blaris_dir = self.repo_root / "vendor" / "blaris"
        out_dir = self.repo_root / "target" / "blaris"
        out_dir.mkdir(parents=True, exist_ok=True)
        blaris_level = os.environ.get("SSEOCB_BLARIS_LEVEL", "7")
        spread_suffix = f"-s{spread_log}" if spread_log is not None else ""
        bin_path = out_dir / f"blaris-compress-l{blaris_level}{spread_suffix}-o3"
        flags = [f"-DBLARIS_LEVEL={blaris_level}", "-DBLARIS_STREAM_OFFSET_SIZE=3"]
        if spread_log is not None:
            flags.append(f"-DBLARIS_CHECKPOINTS_SPREAD_LOG={spread_log}")

        srcs = [
            blaris_dir / "blaris_compress_cli.c",
            blaris_dir / "src" / "blaris-compress.c",
            blaris_dir / "src" / "blaris-compress-common.c",
            blaris_dir / "src" / "blaris-compress-greedymaxhops.c",
            blaris_dir / "src" / "blaris-compress-optimal.c",
            blaris_dir / "include" / "blaris.h",
            blaris_dir / "include" / "config.h",
        ]
        needs_build = not bin_path.exists()
        if not needs_build:
            bin_mtime = bin_path.stat().st_mtime
            needs_build = any(s.stat().st_mtime > bin_mtime for s in srcs)

        if needs_build:
            self.run([
                self.clang,
                "-O3",
                f"-I{blaris_dir / 'include'}",
                *flags,
                blaris_dir / "blaris_compress_cli.c",
                blaris_dir / "src" / "blaris-compress.c",
                "-o",
                bin_path,
            ])
        return bin_path

    def run(
        self,
        cmd: List[Union[str, Path]],
        cwd: Optional[Path] = None,
        env: Optional[Dict[str, str]] = None,
        capture_output: bool = True,
        check: bool = True,
    ) -> subprocess.CompletedProcess:
        str_cmd = [str(x) for x in cmd]
        if self.log:
            print(f"+ {shlex.join(str_cmd)}", flush=True)
        res = subprocess.run(
            str_cmd,
            cwd=str(cwd) if cwd else None,
            env=env,
            capture_output=capture_output,
            text=True,
        )
        if self.log:
            if res.stdout:
                print(res.stdout, end="" if res.stdout.endswith("\n") else "\n", flush=True)
            if res.stderr:
                print(res.stderr, end="" if res.stderr.endswith("\n") else "\n", file=sys.stderr, flush=True)
        if check and res.returncode != 0:
            err_msg = (
                f"Command failed with exit code {res.returncode}:\n"
                f"Command: {shlex.join(str_cmd)}\n"
            )
            if res.stderr:
                err_msg += f"Stderr:\n{res.stderr}\n"
            if res.stdout:
                err_msg += f"Stdout:\n{res.stdout}\n"
            raise ToolchainError(err_msg)
        return res
