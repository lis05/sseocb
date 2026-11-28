from dataclasses import dataclass, field
import os
from pathlib import Path
import re
import shlex
import sys
import tomllib
from typing import Any, Dict, List, Optional, Set, Tuple


class ConfigError(RuntimeError):
    pass


def parse_addr(val: Any) -> int:
    if isinstance(val, int):
        return val
    s = str(val).strip()
    if s.startswith("0x") or s.startswith("0X"):
        return int(s, 16)
    return int(s)


def parse_size(val: Any) -> int:
    if isinstance(val, int):
        return val
    s = str(val).strip()
    multiplier = 1
    for suffix, mult in [
        ("GiB", 1024 * 1024 * 1024),
        ("G", 1024 * 1024 * 1024),
        ("GB", 1024 * 1024 * 1024),
        ("MiB", 1024 * 1024),
        ("M", 1024 * 1024),
        ("MB", 1024 * 1024),
        ("KiB", 1024),
        ("K", 1024),
        ("KB", 1024),
    ]:
        if s.endswith(suffix):
            multiplier = mult
            s = s[: -len(suffix)].strip()
            break
    return parse_addr(s) * multiplier


def parse_override_value(val_str: str) -> Any:
    val_str = val_str.strip()
    try:
        parsed = tomllib.loads(f"v = {val_str}")
        return parsed["v"]
    except Exception:
        return val_str


def parse_bool(val: Any, key_name: str) -> bool:
    if isinstance(val, bool):
        return val
    if isinstance(val, int):
        if val in (0, 1):
            return bool(val)
        raise ConfigError(
            f"Invalid boolean value for '{key_name}': {val}. Expected true or false."
        )
    if isinstance(val, str):
        v = val.strip().lower()
        if v in ("true", "1", "yes"):
            return True
        if v in ("false", "0", "no"):
            return False
    raise ConfigError(
        f"Invalid boolean value for '{key_name}': '{val}'. Expected true or false."
    )


def parse_str_list(val: Any, key_name: str) -> List[str]:
    if val is None:
        return []
    if isinstance(val, list):
        for item in val:
            if not isinstance(item, (str, int, float)):
                raise ConfigError(
                    f"Invalid item in list for '{key_name}': {item}. Expected strings."
                )
        return [str(x) for x in val]
    if isinstance(val, str):
        return shlex.split(val)
    raise ConfigError(
        f"Invalid list value for '{key_name}': {val}. Expected array of strings."
    )


def validate_opt_level(val: Any, key_name: str) -> str:
    s = str(val).strip()
    if s.startswith("-O"):
        s = s[2:]
    if s not in {"0", "1", "2", "3", "s", "z"}:
        raise ConfigError(
            f"Invalid optimization level for '{key_name}': '{val}'. "
            f"Expected one of: 0, 1, 2, 3, s, z"
        )
    return s


def validate_decompressor(val: Any) -> str:
    s = str(val).strip().lower()
    if s not in {"noop", "blaris", "graemi"}:
        raise ConfigError(
            f"Unsupported decompressor '{val}'. Expected one of: noop, blaris, graemi"
        )
    return s


VALID_SCHEMA: Dict[str, Set[str]] = {
    "paths": {
        "guest_obj",
        "guest_native_obj",
        "memory_ld",
        "guest_ld",
        "guest_native_ld",
        "output_dir",
        "expected_output",
    },
    "vp": {
        "entry",
        "vpbase",
        "vpsize",
        "profile",
        "include_sections",
        "prefetch_size",
        "gc_sections",
    },
    "guest": {
        "opt_level",
        "c_flags",
        "linker_flags",
        "outline",
    },
    "native": {
        "opt_level",
        "rvc",
        "c_flags",
        "linker_flags",
        "outline",
    },
    "decompressor": {
        "name",
        "blaris",
        "graemi",
    },
    "decompressor.blaris": {
        "checkpoints_dist_pow2",
    },
    "decompressor.graemi": {
        "checkpoints",
    },
    "sim": {
        "max_cycles",
    },
    "features": {
        "int",
        "tool",
        "sim",
        "rv32_isa",
        "rv32-isa",
    },
    "gn_split": {
        "enable",
        "budget",
        "profile",
    },
}


def validate_dict_schema(data: Dict[str, Any], prefix: str = "") -> None:
    for key, val in data.items():
        if isinstance(val, dict):
            sub_prefix = f"{prefix}.{key}" if prefix else key
            if sub_prefix not in VALID_SCHEMA and not any(
                s.startswith(f"{sub_prefix}.") for s in VALID_SCHEMA
            ):
                raise ConfigError(
                    f"Unknown section '[{sub_prefix}]' in configuration. "
                    f"Valid sections: {', '.join(sorted(VALID_SCHEMA.keys()))}"
                )
            validate_dict_schema(val, sub_prefix)
        else:
            if not prefix:
                raise ConfigError(
                    f"Unknown key '{key}' at root of configuration. "
                    f"Did you forget a section header like [paths] or [vp]?"
                )
            if prefix not in VALID_SCHEMA:
                raise ConfigError(
                    f"Unknown section '[{prefix}]' in configuration."
                )
            if key not in VALID_SCHEMA[prefix]:
                valid_keys = ", ".join(sorted(VALID_SCHEMA[prefix]))
                raise ConfigError(
                    f"Unknown key '{key}' in section '[{prefix}]'. "
                    f"Valid keys for '[{prefix}]': {valid_keys}"
                )


def apply_override(data: Dict[str, Any], key_path: str, value: Any) -> None:
    # Support convenient -D decompressor=name shortcut
    if key_path == "decompressor":
        key_path = "decompressor.name"

    parts = key_path.strip().split(".")
    if not parts or any(not p for p in parts):
        raise ConfigError(f"Invalid override key format: '{key_path}'")
    curr = data
    for part in parts[:-1]:
        if part not in curr or not isinstance(curr[part], dict):
            curr[part] = {}
        curr = curr[part]
    curr[parts[-1]] = value


def find_config_file(explicit_path: Optional[Path] = None) -> Optional[Path]:
    if explicit_path is not None:
        p = explicit_path.resolve()
        if not p.exists():
            raise ConfigError(f"Specified config file does not exist: {p}")
        return p

    env_config = os.environ.get("SSEOCB_CONFIG")
    if env_config:
        p = Path(env_config).resolve()
        if not p.exists():
            raise ConfigError(f"Config file from SSEOCB_CONFIG does not exist: {p}")
        return p

    # Search current directory and parents
    curr = Path.cwd().resolve()
    for _ in range(5):
        candidate = curr / "config.toml"
        if candidate.exists():
            return candidate
        if curr.parent == curr:
            break
        curr = curr.parent

    return None


@dataclass
class Config:
    # Mode & Execution
    mode: str = "sseocb"  # "sseocb", "native", "bench"
    subcommand: str = "run"  # "run", "build"
    target: str = "sseocb"  # alias for mode

    # Paths (resolved relative to config_path or cwd)
    guest_obj: Path = field(default_factory=lambda: Path("artifacts/guest.o"))
    guest_native_obj: Optional[Path] = None
    memory_ld: Path = field(default_factory=lambda: Path("memory.ld"))
    guest_ld: Optional[Path] = None
    guest_native_ld: Optional[Path] = None
    output_dir: Path = field(default_factory=lambda: Path("artifacts"))
    expected_output: Optional[Path] = field(
        default_factory=lambda: Path("expected_output.txt")
    )

    # Virtual Program (vP) layout and entry point
    entry: str = "_start"
    vpbase: int = 0xFFF00000
    vpsize: int = 0x00100000
    vp_profile: Optional[Path] = None
    include_sections: List[str] = field(default_factory=list)
    prefetch_size: int = 8
    gc_sections: bool = True

    # Guest compilation & linking
    guest_opt_level: str = "z"
    guest_c_flags: List[str] = field(default_factory=list)
    guest_linker_flags: List[str] = field(default_factory=list)
    guest_outline: bool = True

    # Native compilation & linking
    native_opt_level: str = "z"
    native_rvc: bool = True
    native_c_flags: List[str] = field(default_factory=list)
    native_linker_flags: List[str] = field(default_factory=list)
    native_outline: bool = True

    # Decompressor & compressor parameters
    decompressor: str = "noop"
    blaris_checkpoints_dist_pow2: Optional[int] = None
    graemi_checkpoints: int = 0

    # Simulator
    max_cycles: int = 0

    # Rust features
    int_features: List[str] = field(default_factory=list)
    tool_features: List[str] = field(default_factory=list)
    sim_features: List[str] = field(default_factory=list)
    rv32_isa_features: List[str] = field(default_factory=list)

    # Runtime action flags
    build_only: bool = False
    print_output: bool = False
    debug: bool = False
    log: bool = False
    size: bool = False
    size_only: bool = False
    test: bool = False
    profile_target: Optional[Path] = None

    # GN-Splitter
    gn_split_enable: bool = False
    gn_split_budget: int = 0
    gn_split_profile: Optional[Path] = None

    # Path to config file used (if any)
    config_path: Optional[Path] = None

    @property
    def native_c(self) -> bool:
        return self.native_rvc

    @native_c.setter
    def native_c(self, value: bool) -> None:
        self.native_rvc = value


def load_raw_config(config_file: Optional[Path]) -> Dict[str, Any]:
    if config_file is None or not config_file.exists():
        return {}
    try:
        with open(config_file, "rb") as f:
            return tomllib.load(f)
    except Exception as e:
        raise ConfigError(f"Failed to parse TOML file '{config_file}': {e}") from e


def load_config(
    config_path: Optional[Path] = None,
    overrides: Optional[List[str]] = None,
    mode: Optional[str] = None,
    subcommand: Optional[str] = None,
    cli_flags: Optional[Dict[str, Any]] = None,
) -> Config:
    resolved_config_file = find_config_file(config_path)
    base_dir = (
        resolved_config_file.parent.resolve()
        if resolved_config_file
        else Path.cwd().resolve()
    )

    data = load_raw_config(resolved_config_file)

    all_overrides = []
    # Apply overrides from environment variable SSEOCB_OVERRIDES if present
    env_overrides = os.environ.get("SSEOCB_OVERRIDES", "").strip()
    if env_overrides:
        for item in env_overrides.split(";"):
            item = item.strip()
            if not item:
                continue
            if "=" not in item:
                raise ConfigError(
                    f"Invalid override in SSEOCB_OVERRIDES: '{item}'. Expected 'key=value'"
                )
            k, v = item.split("=", 1)
            apply_override(data, k.strip(), parse_override_value(v))
            all_overrides.append(f"{k.strip()}={v.strip()}")

    # Apply overrides from CLI -D flags
    if overrides:
        for override in overrides:
            override = override.strip()
            if "=" not in override:
                raise ConfigError(
                    f"Invalid CLI override: '{override}'. Expected 'key=value'"
                )
            k, v = override.split("=", 1)
            apply_override(data, k.strip(), parse_override_value(v))
            all_overrides.append(f"{k.strip()}={v.strip()}")

    # Export resolved config and overrides for subprocesses (e.g. o clang / make)
    if resolved_config_file:
        os.environ["SSEOCB_CONFIG"] = str(resolved_config_file)
    if all_overrides:
        os.environ["SSEOCB_OVERRIDES"] = ";".join(all_overrides)

    # Normalize aliases / shortcuts
    if "decompressor" in data and isinstance(data["decompressor"], str):
        data["decompressor"] = {"name": data["decompressor"]}

    # Validate against schema
    validate_dict_schema(data)

    def resolve_opt_path(val: Optional[Any]) -> Optional[Path]:
        if val is None or val == "":
            return None
        p = Path(str(val))
        return p if p.is_absolute() else (base_dir / p).resolve()

    def resolve_req_path(val: Any, default: str) -> Path:
        s = str(val) if val is not None else default
        p = Path(s)
        return p if p.is_absolute() else (base_dir / p).resolve()

    paths_sec = data.get("paths", {})
    vp_sec = data.get("vp", {})
    guest_sec = data.get("guest", {})
    native_sec = data.get("native", {})
    dec_sec = data.get("decompressor", {})
    blaris_sec = dec_sec.get("blaris", {})
    graemi_sec = dec_sec.get("graemi", {})
    sim_sec = data.get("sim", {})
    feat_sec = data.get("features", {})
    gn_split_sec = data.get("gn_split", {})

    guest_opt = validate_opt_level(guest_sec.get("opt_level", "z"), "guest.opt_level")
    guest_outline = parse_bool(guest_sec.get("outline", True), "guest.outline")
    native_opt = validate_opt_level(native_sec.get("opt_level", "z"), "native.opt_level")
    native_rvc = parse_bool(native_sec.get("rvc", True), "native.rvc")
    native_outline = parse_bool(native_sec.get("outline", True), "native.outline")
    decompressor_name = validate_decompressor(dec_sec.get("name", "noop"))
    gn_split_enable = parse_bool(gn_split_sec.get("enable", False), "gn_split.enable")
    gn_split_budget = parse_size(gn_split_sec.get("budget", 0))
    if gn_split_budget < 0:
        raise ConfigError(f"gn_split.budget must be non-negative, got {gn_split_budget}")
    gn_split_profile = resolve_opt_path(gn_split_sec.get("profile"))
    gc_sections = parse_bool(vp_sec.get("gc_sections", True), "vp.gc_sections")

    try:
        prefetch_size = int(vp_sec.get("prefetch_size", 8))
    except (ValueError, TypeError):
        raise ConfigError(
            f"Invalid value for 'vp.prefetch_size': '{vp_sec.get('prefetch_size')}'. Must be an integer."
        )
    if prefetch_size < 0:
        raise ConfigError(f"vp.prefetch_size must be non-negative, got {prefetch_size}")

    raw_blaris_dist = blaris_sec.get("checkpoints_dist_pow2")
    blaris_checkpoints_dist_pow2: Optional[int] = None
    if raw_blaris_dist is not None:
        try:
            blaris_checkpoints_dist_pow2 = int(raw_blaris_dist)
        except (ValueError, TypeError):
            raise ConfigError(
                f"Invalid value for 'decompressor.blaris.checkpoints_dist_pow2': '{raw_blaris_dist}'. Must be an integer."
            )
        if not (0 <= blaris_checkpoints_dist_pow2 <= 30):
            raise ConfigError(
                f"decompressor.blaris.checkpoints_dist_pow2 must be between 0 and 30, got {blaris_checkpoints_dist_pow2}"
            )

    cfg = Config(
        config_path=resolved_config_file,
        guest_obj=resolve_req_path(
            paths_sec.get("guest_obj"), "artifacts/guest.o"
        ),
        guest_native_obj=resolve_opt_path(paths_sec.get("guest_native_obj")),
        memory_ld=resolve_req_path(paths_sec.get("memory_ld"), "memory.ld"),
        guest_ld=resolve_opt_path(paths_sec.get("guest_ld")),
        guest_native_ld=resolve_opt_path(paths_sec.get("guest_native_ld")),
        output_dir=resolve_req_path(paths_sec.get("output_dir"), "artifacts"),
        expected_output=(
            resolve_req_path(
                paths_sec.get("expected_output"), "expected_output.txt"
            )
            if paths_sec.get("expected_output") != ""
            else None
        ),
        entry=str(vp_sec.get("entry", "_start")),
        vpbase=parse_addr(vp_sec.get("vpbase", 0xFFF00000)),
        vpsize=parse_size(vp_sec.get("vpsize", 0x00100000)),
        vp_profile=resolve_opt_path(vp_sec.get("profile")),
        include_sections=parse_str_list(
            vp_sec.get("include_sections", []), "vp.include_sections"
        ),
        prefetch_size=prefetch_size,
        gc_sections=gc_sections,
        guest_opt_level=guest_opt,
        guest_c_flags=parse_str_list(guest_sec.get("c_flags", []), "guest.c_flags"),
        guest_linker_flags=parse_str_list(guest_sec.get("linker_flags", []), "guest.linker_flags"),
        guest_outline=guest_outline,
        native_opt_level=native_opt,
        native_rvc=native_rvc,
        native_c_flags=parse_str_list(native_sec.get("c_flags", []), "native.c_flags"),
        native_linker_flags=parse_str_list(native_sec.get("linker_flags", []), "native.linker_flags"),
        native_outline=native_outline,
        decompressor=decompressor_name,
        blaris_checkpoints_dist_pow2=blaris_checkpoints_dist_pow2,
        graemi_checkpoints=int(graemi_sec.get("checkpoints", 0)),
        max_cycles=int(sim_sec.get("max_cycles", 0)),
        int_features=parse_str_list(feat_sec.get("int", []), "features.int"),
        tool_features=parse_str_list(feat_sec.get("tool", []), "features.tool"),
        sim_features=parse_str_list(feat_sec.get("sim", []), "features.sim"),
        rv32_isa_features=parse_str_list(
            feat_sec.get("rv32_isa") if feat_sec.get("rv32_isa") is not None else feat_sec.get("rv32-isa", []),
            "features.rv32_isa",
        ),
        gn_split_enable=gn_split_enable,
        gn_split_budget=gn_split_budget,
        gn_split_profile=gn_split_profile,
    )

    if mode:
        cfg.mode = mode
        cfg.target = mode
    if subcommand:
        cfg.subcommand = subcommand

    if cli_flags:
        for k, v in cli_flags.items():
            if hasattr(cfg, k) and v is not None:
                setattr(cfg, k, v)

    # Normalize opt levels
    if cfg.guest_opt_level.startswith("-O"):
        cfg.guest_opt_level = cfg.guest_opt_level[2:]
    if cfg.native_opt_level.startswith("-O"):
        cfg.native_opt_level = cfg.native_opt_level[2:]

    return cfg
