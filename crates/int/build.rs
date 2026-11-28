use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=SSEOCB_PREFETCH_SIZE");
    println!("cargo:rerun-if-env-changed=SSEOCB_BLARIS_CHECKPOINTS_DIST_POW2");
    println!("cargo:rerun-if-env-changed=SSEOCB_BLARIS_LEVEL");
    println!("cargo:rerun-if-changed=../../vendor/blaris/src/blaris-decompress.c");
    println!("cargo:rerun-if-changed=../../vendor/blaris/include/blaris.h");
    println!("cargo:rerun-if-changed=../../vendor/blaris/include/config.h");

    if env::var_os("CARGO_FEATURE_BLARIS_DEC").is_some() {
        let out_dir = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR not set"));
        let manifest_dir =
            PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR not set"));
        let blaris_dir = manifest_dir.join("../../vendor/blaris");
        let blaris_level = env::var("SSEOCB_BLARIS_LEVEL").unwrap_or_else(|_| "7".to_string());
        let spread_log = env::var("SSEOCB_BLARIS_CHECKPOINTS_DIST_POW2")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());

        let obj_path = out_dir.join("blaris_decompress.o");
        let lib_path = out_dir.join("libblaris_decompress.a");

        let clang = env::var("CLANG").unwrap_or_else(|_| "clang".to_string());
        let llvm_ar = env::var("LLVM_AR").unwrap_or_else(|_| "llvm-ar".to_string());

        let mut cmd = Command::new(&clang);
        cmd.args([
            "--target=riscv32-unknown-elf",
            "-march=rv32e",
            "-mabi=ilp32e",
            "-Oz",
            "-ffreestanding",
            "-ffunction-sections",
            "-fdata-sections",
        ])
        .arg(format!("-I{}", blaris_dir.join("include").display()))
        .arg(format!("-DBLARIS_LEVEL={blaris_level}"))
        .arg("-DBLARIS_STREAM_OFFSET_SIZE=3");
        if let Some(spread_log) = spread_log {
            cmd.arg(format!("-DBLARIS_CHECKPOINTS_SPREAD_LOG={spread_log}"));
        }
        let status = cmd
            .arg("-c")
            .arg(blaris_dir.join("src/blaris-decompress.c"))
            .arg("-o")
            .arg(&obj_path)
            .status()
            .expect("failed to invoke clang for blaris-decompress.c");
        assert!(status.success(), "clang failed for blaris-decompress.c");

        let status = Command::new(&llvm_ar)
            .arg("rcs")
            .arg(&lib_path)
            .arg(&obj_path)
            .status()
            .expect("failed to invoke llvm-ar for libblaris_decompress.a");
        assert!(
            status.success(),
            "llvm-ar failed for libblaris_decompress.a"
        );

        println!("cargo:rustc-link-search=native={}", out_dir.display());
        println!("cargo:rustc-link-lib=static=blaris_decompress");
    }
}
