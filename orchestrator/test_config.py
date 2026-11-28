from pathlib import Path
import tempfile
import unittest
from orchestrator.config import Config, ConfigError, load_config, parse_size


class TestConfig(unittest.TestCase):
    def setUp(self):
        import os
        os.environ.pop("SSEOCB_OVERRIDES", None)
        os.environ.pop("SSEOCB_CONFIG", None)

    def tearDown(self):
        import os
        os.environ.pop("SSEOCB_OVERRIDES", None)
        os.environ.pop("SSEOCB_CONFIG", None)

    def test_default_config(self):
        cfg = load_config(config_path=None)
        self.assertEqual(cfg.entry, "_start")
        self.assertEqual(cfg.vpbase, 0xFFF00000)
        self.assertEqual(cfg.vpsize, 0x00100000)
        self.assertEqual(cfg.include_sections, [])
        self.assertEqual(cfg.guest_opt_level, "z")
        self.assertTrue(cfg.guest_outline)
        self.assertTrue(cfg.native_rvc)
        self.assertTrue(cfg.native_outline)
        self.assertEqual(cfg.decompressor, "noop")
        self.assertIsNone(cfg.blaris_checkpoints_dist_pow2)
        self.assertEqual(cfg.graemi_checkpoints, 0)
        self.assertEqual(cfg.prefetch_size, 8)
        self.assertTrue(cfg.gc_sections)
        self.assertEqual(cfg.max_cycles, 0)

    def test_size_parsing(self):
        self.assertEqual(parse_size("1MiB"), 1024 * 1024)
        self.assertEqual(parse_size("4KiB"), 4096)
        self.assertEqual(parse_size("0x1000"), 4096)
        self.assertEqual(parse_size(100), 100)

    def test_toml_file_loading_and_overrides(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            cfg_file = Path(tmpdir) / "config.toml"
            cfg_file.write_text("""
[paths]
guest_obj = "build/my_guest.o"
memory_ld = "custom_mem.ld"

[vp]
entry = "custom_entry"
vpbase = 0x80000000
vpsize = "2MiB"
include_sections = [".rodata", ".rodata.*"]
prefetch_size = 32
gc_sections = false

[guest]
opt_level = "2"

[native]
rvc = false

[decompressor]
name = "blaris"

[decompressor.blaris]
checkpoints_dist_pow2 = 8

[features]
int = ["no-safety-checks"]
""")
            cfg = load_config(config_path=cfg_file)
            self.assertEqual(cfg.guest_obj, (Path(tmpdir) / "build/my_guest.o").resolve())
            self.assertEqual(cfg.memory_ld, (Path(tmpdir) / "custom_mem.ld").resolve())
            self.assertEqual(cfg.entry, "custom_entry")
            self.assertEqual(cfg.vpbase, 0x80000000)
            self.assertEqual(cfg.vpsize, 2 * 1024 * 1024)
            self.assertEqual(cfg.include_sections, [".rodata", ".rodata.*"])
            self.assertEqual(cfg.prefetch_size, 32)
            self.assertFalse(cfg.gc_sections)
            self.assertEqual(cfg.guest_opt_level, "2")
            self.assertFalse(cfg.native_rvc)
            self.assertEqual(cfg.decompressor, "blaris")
            self.assertEqual(cfg.blaris_checkpoints_dist_pow2, 8)
            self.assertEqual(cfg.int_features, ["no-safety-checks"])

            # Test -D overrides
            cfg_overridden = load_config(
                config_path=cfg_file,
                overrides=[
                    "decompressor.name=graemi",
                    "decompressor.blaris.checkpoints_dist_pow2=10",
                    "guest.opt_level=3",
                    "guest.outline=false",
                    "native.rvc=false",
                    "native.outline=false",
                    "vp.prefetch_size=16",
                    "vp.gc_sections=true",
                ],
            )
            self.assertEqual(cfg_overridden.decompressor, "graemi")
            self.assertEqual(cfg_overridden.blaris_checkpoints_dist_pow2, 10)
            self.assertEqual(cfg_overridden.guest_opt_level, "3")
            self.assertFalse(cfg_overridden.guest_outline)
            self.assertFalse(cfg_overridden.native_rvc)
            self.assertFalse(cfg_overridden.native_outline)
            self.assertEqual(cfg_overridden.prefetch_size, 16)
            self.assertTrue(cfg_overridden.gc_sections)

    def test_invalid_schema_key(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            cfg_file = Path(tmpdir) / "config.toml"
            cfg_file.write_text("""
[decompresser]
name = "blaris"
""")
            with self.assertRaises(ConfigError):
                load_config(config_path=cfg_file)

    def test_type_validation_and_parsing(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            cfg_file = Path(tmpdir) / "config.toml"
            cfg_file.write_text("""
[guest]
opt_level = "-O2"
c_flags = ["-Wall", "-O2"]

[native]
rvc = "true"
""")
            cfg = load_config(config_path=cfg_file)
            self.assertEqual(cfg.guest_opt_level, "2")
            self.assertTrue(cfg.native_rvc)
            self.assertEqual(cfg.guest_c_flags, ["-Wall", "-O2"])

            # Test string c_flags via -D override splits into list rather than char array
            cfg_override = load_config(
                config_path=cfg_file,
                overrides=['guest.c_flags="-DFOO -DBAR"'],
            )
            self.assertEqual(cfg_override.guest_c_flags, ["-DFOO", "-DBAR"])

            # Test invalid opt_level rejected
            with self.assertRaises(ConfigError):
                load_config(config_path=cfg_file, overrides=["guest.opt_level=fast"])

            # Test guest.rvc rejected as unknown key
            with self.assertRaises(ConfigError):
                load_config(config_path=cfg_file, overrides=["guest.rvc=false"])

            # Test invalid boolean rejected
            with self.assertRaises(ConfigError):
                load_config(config_path=cfg_file, overrides=["native.rvc=invalid_bool"])

            # Test invalid decompressor rejected
            with self.assertRaises(ConfigError):
                load_config(config_path=cfg_file, overrides=["decompressor.name=unknown_lz"])

    def test_decompressor_shortcut_and_root_validation(self):
        with tempfile.TemporaryDirectory() as tmpdir:
            cfg_file = Path(tmpdir) / "config.toml"
            cfg_file.write_text("""
[paths]
guest_obj = "guest.o"

[decompressor.blaris]
checkpoints_dist_pow2 = 8
""")
            # Test -D decompressor=graemi shortcut
            cfg = load_config(config_path=cfg_file, overrides=["decompressor=graemi"])
            self.assertEqual(cfg.decompressor, "graemi")
            self.assertEqual(cfg.blaris_checkpoints_dist_pow2, 8)

            import os
            os.environ.pop("SSEOCB_OVERRIDES", None)

            # Test root decompressor string in toml
            cfg_file2 = Path(tmpdir) / "config2.toml"
            cfg_file2.write_text("""
decompressor = "blaris"
""")
            cfg2 = load_config(config_path=cfg_file2)
            self.assertEqual(cfg2.decompressor, "blaris")
            self.assertIsNone(cfg2.blaris_checkpoints_dist_pow2)

            # Test invalid root key
            cfg_file3 = Path(tmpdir) / "config3.toml"
            cfg_file3.write_text("""
invalid_root_key = "value"
""")
            with self.assertRaises(ConfigError) as ctx:
                load_config(config_path=cfg_file3)
            self.assertIn("root", str(ctx.exception))

    def test_vp_profile_config_and_cli(self):
        from orchestrator.cli import parse_cli_args
        with tempfile.TemporaryDirectory() as tmpdir:
            cfg_file = Path(tmpdir) / "config.toml"
            cfg_file.write_text("""
[vp]
profile = "prof.txt"
""")
            cfg = load_config(config_path=cfg_file)
            self.assertEqual(cfg.vp_profile, (Path(tmpdir) / "prof.txt").resolve())

            # CLI with --profile flag (no explicit path) -> should inherit vp_profile
            parsed_cfg, _ = parse_cli_args(["-c", str(cfg_file), "--profile"])
            self.assertEqual(parsed_cfg.profile_target, (Path(tmpdir) / "prof.txt").resolve())

            # CLI with explicit path -> overrides
            parsed_cfg2, _ = parse_cli_args(["-c", str(cfg_file), "--profile", "custom_prof.txt"])
            self.assertEqual(parsed_cfg2.profile_target, (Path.cwd() / "custom_prof.txt").resolve())

    def test_profile2_cli(self):
        from orchestrator.cli import parse_cli_args
        from orchestrator.toolchain import ToolchainError

        # Valid .dot path
        cfg, _ = parse_cli_args(["--profile2", "test.dot"])
        self.assertEqual(cfg.profile2_target, (Path.cwd() / "test.dot").resolve())

        # Valid .json path
        cfg2, _ = parse_cli_args(["--profile2", "test.json"])
        self.assertEqual(cfg2.profile2_target, (Path.cwd() / "test.json").resolve())

        # Invalid extension
        with self.assertRaises(ToolchainError):
            parse_cli_args(["--profile2", "test.txt"])

    def test_gn_split_config(self):
        # Default config
        cfg = load_config(config_path=None)
        self.assertFalse(cfg.gn_split_enable)
        self.assertEqual(cfg.gn_split_budget, 0)
        self.assertIsNone(cfg.gn_split_profile)

        # TOML config
        with tempfile.TemporaryDirectory() as tmpdir:
            cfg_file = Path(tmpdir) / "config.toml"
            cfg_file.write_text("""
[gn_split]
enable = true
budget = "5KiB"
profile = "profile2.json"
""")
            cfg = load_config(config_path=cfg_file)
            self.assertTrue(cfg.gn_split_enable)
            self.assertEqual(cfg.gn_split_budget, 5120)
            self.assertEqual(cfg.gn_split_profile, (Path(tmpdir) / "profile2.json").resolve())

            # Test -D overrides
            cfg_ov = load_config(
                config_path=cfg_file,
                overrides=[
                    "gn_split.enable=false",
                    "gn_split.budget=10KiB",
                    "gn_split.profile=custom_prof.json",
                ],
            )
            self.assertFalse(cfg_ov.gn_split_enable)
            self.assertEqual(cfg_ov.gn_split_budget, 10240)
            self.assertEqual(cfg_ov.gn_split_profile, (Path(tmpdir) / "custom_prof.json").resolve())

            # Test negative budget error
            with self.assertRaises(ConfigError):
                load_config(
                    config_path=cfg_file,
                    overrides=["gn_split.budget=-10"],
                )

if __name__ == "__main__":
    unittest.main()
