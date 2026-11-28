use object::build::Id;
use object::elf;
use object::{Object, ObjectSection, ObjectSymbol, SectionKind};
use rv32_isa::Instruction;
use rvc_transcode::{c_op, encode_op, op};
use std::collections::{HashMap, HashSet};
use std::error::Error;
use std::fs;
use std::path::Path;

/// Returns the guest functions that need a PLT trampoline, mapped to their slot
/// offset (index * 4) in the PLT offset table. A function needs one if either:
/// - its address is taken inside `guest.o` (absolute / PC-relative address relocations), or
/// - `native.o` calls it directly (it's undefined in `native.o` but defined in `guest.o`).
///
/// Also verifies that no data objects (`STT_OBJECT`) reside in `.text` inside the guest code,
/// returning an error if any are detected.
fn get_addressable_symbols(
    guest_file: &object::File,
    native_file: Option<&object::File>,
    live_sections: Option<&HashSet<String>>,
) -> Result<HashMap<String, usize>, Box<dyn Error>> {
    let mut text_objects = Vec::new();
    for sym in guest_file.symbols() {
        if !sym.is_undefined()
            && sym.kind() == object::SymbolKind::Data
            && let object::SymbolSection::Section(sec_idx) = sym.section()
            && let Ok(sec) = guest_file.section_by_index(sec_idx)
            && sec.kind() == SectionKind::Text
        {
            let raw_name = sym.name().unwrap_or("");
            let name = if raw_name.is_empty() {
                "<unnamed>"
            } else {
                raw_name
            };
            let sec_name = sec.name().unwrap_or("<unknown>");
            text_objects.push(format!("'{name}' in section '{sec_name}'"));
        }
    }

    if !text_objects.is_empty() {
        return Err(format!(
            "Found data object(s) located in .text section inside guest code: {}. \
            Data objects cannot reside in vP because they cannot be dereferenced by native code. \
            Move them to .rodata or data sections.",
            text_objects.join(", ")
        )
        .into());
    }

    let mut res = HashSet::new();

    for section in guest_file.sections() {
        if let Some(live) = live_sections {
            if section.kind() == SectionKind::Text {
                if let Ok(sec_name) = section.name() {
                    if !live.contains(sec_name) {
                        continue;
                    }
                }
            }
        }
        for (_offset, reloc) in section.relocations() {
            if !match reloc.flags() {
                object::RelocationFlags::Elf { r_type } => {
                    matches!(
                        r_type,
                        elf::R_RISCV_32
                            | elf::R_RISCV_PCREL_HI20
                            | elf::R_RISCV_HI20
                            | elf::R_RISCV_32_PCREL
                            | elf::R_RISCV_PLT32
                    )
                }
                _ => false,
            } {
                continue;
            }
            if let object::RelocationTarget::Symbol(index) = reloc.target()
                && let Ok(sym) = guest_file.symbol_by_index(index)
                && !sym.is_undefined()
                && sym.kind() == object::SymbolKind::Text
                && let Ok(name) = sym.name()
            {
                if let Some(live) = live_sections {
                    if let object::SymbolSection::Section(sec_idx) = sym.section()
                        && let Ok(sym_sec) = guest_file.section_by_index(sec_idx)
                        && sym_sec.kind() == SectionKind::Text
                        && let Ok(sym_sec_name) = sym_sec.name()
                        && !live.contains(sym_sec_name)
                    {
                        continue;
                    }
                }
                res.insert(name.to_string());
            }
        }
    }

    if let Some(native) = native_file {
        let mut guest_text_symbols: HashMap<&str, Option<String>> = HashMap::new();
        for sym in guest_file.symbols() {
            if !sym.is_undefined()
                && sym.kind() == object::SymbolKind::Text
                && let Ok(name) = sym.name()
            {
                let sec_name = if let object::SymbolSection::Section(sec_idx) = sym.section()
                    && let Ok(sec) = guest_file.section_by_index(sec_idx)
                    && let Ok(sn) = sec.name()
                {
                    Some(sn.to_string())
                } else {
                    None
                };
                guest_text_symbols.insert(name, sec_name);
            }
        }

        for sym in native.symbols() {
            if sym.is_undefined()
                && let Ok(name) = sym.name()
                && let Some(sym_sec_name) = guest_text_symbols.get(name)
            {
                if let Some(live) = live_sections {
                    if let Some(sn) = sym_sec_name {
                        if !live.contains(sn) {
                            continue;
                        }
                    }
                }
                res.insert(name.to_string());
            }
        }
    }

    let mut sorted_symbols: Vec<String> = res.into_iter().collect();
    sorted_symbols.sort();

    Ok(sorted_symbols
        .into_iter()
        .enumerate()
        .map(|(i, val)| (val, i * 4))
        .collect())
}

fn emit_plt_for_addressable(symbols: &HashMap<String, usize>, dir: &Path) -> std::io::Result<()> {
    let mut trampolines = String::from(
        ".option norvc\n\
        .section .__sseocb_i.plt, \"ax\", @progbits\n.p2align 2\n\
        .globl __sseocb_i_trampolines\n__sseocb_i_trampolines:\n\n",
    );
    let mut linker = String::new();
    let mut wrap = String::new();

    let mut entries: Vec<(&String, &usize)> = symbols.iter().collect();
    entries.sort_by_key(|(_, num)| *num);

    for (sym, _) in entries {
        let plt_sym = format!("__sseocb_g_plt_{sym}");
        trampolines.push_str(&format!(
            ".global {plt_sym}\n\
            {plt_sym}:\n    \
            jal x31, __sseocb_i_plt_call\n\n"
        ));

        linker.push_str(&format!("__wrap_{sym} = {plt_sym};\n"));
        wrap.push_str(&format!("--wrap={sym}\n"));
    }
    trampolines.push_str(".globl __sseocb_i_trampolines_end\n__sseocb_i_trampolines_end:\n");

    fs::write(dir.join("trampolines.s"), trampolines)?;
    fs::write(dir.join("plt.ld"), linker)?;
    fs::write(dir.join("plt.wrap"), wrap)?;

    Ok(())
}

fn parse_addr(s: &str) -> Result<u64, Box<dyn Error>> {
    let s = s.trim();
    let val = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u64::from_str_radix(hex, 16)?
    } else {
        s.parse::<u64>()?
    };
    Ok(val)
}

fn parse_size(s: &str) -> Result<u64, Box<dyn Error>> {
    let s = s.trim();
    let (num_str, multiplier) = if let Some(rest) = s
        .strip_suffix("GiB")
        .or_else(|| s.strip_suffix('G'))
        .or_else(|| s.strip_suffix("GB"))
    {
        (rest, 1024 * 1024 * 1024)
    } else if let Some(rest) = s
        .strip_suffix("MiB")
        .or_else(|| s.strip_suffix('M'))
        .or_else(|| s.strip_suffix("MB"))
    {
        (rest, 1024 * 1024)
    } else if let Some(rest) = s
        .strip_suffix("KiB")
        .or_else(|| s.strip_suffix('K'))
        .or_else(|| s.strip_suffix("KB"))
    {
        (rest, 1024)
    } else {
        (s, 1)
    };

    let base_val = parse_addr(num_str)?;
    Ok(base_val * multiplier)
}

fn section_matches_pattern(pattern: &str, name: &str) -> bool {
    if pattern == name {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return name.starts_with(prefix);
    }
    false
}

fn collect_sections_for_vp(
    file: &object::File,
    dir: &Path,
    vpbase: u64,
    vpsize: u64,
    entry: &str,
    profile_path: Option<&Path>,
    include_sections: &[String],
    live_sections: Option<&HashSet<String>>,
) -> std::io::Result<()> {
    let mut guest_sections: Vec<String> = Vec::new();
    let mut text_sections_set: HashSet<String> = HashSet::new();
    for section in file.sections() {
        if let Ok(name) = section.name() {
            let is_text = section.kind() == SectionKind::Text;
            let is_included = !name.starts_with(".rel")
                && section.kind() != SectionKind::Metadata
                && include_sections
                    .iter()
                    .any(|pattern| section_matches_pattern(pattern, name));

            if is_text || is_included {
                if is_text {
                    if let Some(live) = live_sections {
                        if !live.contains(name) {
                            continue;
                        }
                    }
                    text_sections_set.insert(name.to_string());
                }
                guest_sections.push(name.to_string());
            }
        }
    }

    let ordered_sections = if let Some(prof_p) = profile_path {
        let content = fs::read_to_string(prof_p)?;
        let mut profile_sections = Vec::new();
        for line in content.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') {
                continue;
            }
            if let Some(sec_name) = trimmed.split_whitespace().next() {
                profile_sections.push(sec_name.to_string());
            }
        }

        let guest_set: HashSet<&str> = guest_sections.iter().map(|s| s.as_str()).collect();
        let mut ordered = Vec::new();
        let mut emitted = HashSet::new();

        // 1. Output intersection in profile order
        for sec in profile_sections {
            if guest_set.contains(sec.as_str()) && emitted.insert(sec.clone()) {
                ordered.push(sec);
            }
        }

        // 2. Output everything that's left in original guest.o order
        for sec in guest_sections {
            if emitted.insert(sec.clone()) {
                ordered.push(sec);
            }
        }

        ordered
    } else {
        guest_sections
    };

    let (ordered_text, ordered_non_text): (Vec<String>, Vec<String>) = ordered_sections
        .into_iter()
        .partition(|s| text_sections_set.contains(s));

    let mut script = format!(
        "MEMORY\n\
        {{\n    \
            __SSEOCB_G_VIRTUAL (rx) : ORIGIN = 0x{vpbase:08x}, LENGTH = 0x{vpsize:x}\n\
        }}\n\n\
        SECTIONS\n\
        {{\n    \
            .__sseocb_g.vP : {{\n",
    );
    for name in ordered_text {
        script.push_str(&format!("        KEEP(*({name}))\n"));
    }
    script.push_str(&format!(
        "        *guest-promoted.o(.text .text.*)\n\
                __sseocb_g_vptext_end = .;\n"
    ));
    for name in ordered_non_text {
        script.push_str(&format!("        KEEP(*({name}))\n"));
    }
    script.push_str(&format!(
        "        . = ALIGN(4);\n    \
            }} > __SSEOCB_G_VIRTUAL\n\n    \
            __sseocb_g_vpbase = ORIGIN(__SSEOCB_G_VIRTUAL);\n    \
            __sseocb_g_vpsize = SIZEOF(.__sseocb_g.vP);\n    \
            __sseocb_g_vpend  = ADDR(.__sseocb_g.vP) + SIZEOF(.__sseocb_g.vP);\n    \
            __sseocb_g_entry  = {entry} - __sseocb_g_vpbase;\n    \
            __sseocb_i_vpsize = SIZEOF(.__sseocb_g.vP);\n\
        }}\n"
    ));

    fs::write(dir.join("virtual.ld"), script)?;

    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn run_pre(
    input_file: &str,
    native_file_path: Option<&str>,
    output_dir: &str,
    vpbase: u64,
    vpsize: u64,
    entry: &str,
    profile_file: Option<&str>,
    include_sections: &[String],
    live_sections_file: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let data = fs::read(input_file)?;
    let file = object::File::parse(&*data)?;

    let live_sections_set: Option<HashSet<String>> = match live_sections_file {
        Some(p) => {
            let content = fs::read_to_string(p)?;
            Some(
                content
                    .lines()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect(),
            )
        }
        None => None,
    };

    let native_data = native_file_path.map(fs::read).transpose()?;
    let native_file = native_data
        .as_deref()
        .map(object::File::parse)
        .transpose()?;

    println!("Sections:");
    for section in file.sections() {
        println!("  {}", section.name()?);
    }

    let addressable_symbols =
        get_addressable_symbols(&file, native_file.as_ref(), live_sections_set.as_ref())?;
    println!("Addressable ({} symbols):", addressable_symbols.len());
    let mut sorted_symbols: Vec<(&String, &usize)> = addressable_symbols.iter().collect();
    sorted_symbols.sort_by_key(|(_, num)| *num);
    for (symbol, num) in sorted_symbols {
        println!("  {}: {}", num, symbol);
    }

    let output_dir = Path::new(output_dir);
    fs::create_dir_all(output_dir)?;

    emit_plt_for_addressable(&addressable_symbols, output_dir)?;
    collect_sections_for_vp(
        &file,
        output_dir,
        vpbase,
        vpsize,
        entry,
        profile_file.map(Path::new),
        include_sections,
        live_sections_set.as_ref(),
    )?;

    let mut slots_json = serde_json::to_string_pretty(&addressable_symbols)?;
    slots_json.push('\n');
    fs::write(output_dir.join("plt_index.json"), slots_json)?;

    Ok(())
}

fn run_promote(
    input_path: &str,
    output_path: &str,
    target_arch: Option<&str>,
) -> Result<(), Box<dyn Error>> {
    let mut data = fs::read(input_path)?;
    if data.len() < 52 {
        return Err(format!(
            "File '{}' is too small to be a valid ELF header",
            input_path
        )
        .into());
    }

    if data[0..4] != elf::ELFMAG {
        return Err(format!("File '{}' is not an ELF binary", input_path).into());
    }

    if data[4] != 1 {
        return Err(format!(
            "File '{}' is not a 32-bit ELF binary (class: {})",
            input_path, data[4]
        )
        .into());
    }

    let e_machine = u16::from_le_bytes(data[18..20].try_into()?);
    if e_machine != elf::EM_RISCV.0 {
        return Err(format!("ELF machine is not RISC-V (e_machine = 0x{:x})", e_machine).into());
    }

    let flags_offset = 36;
    let orig_flags = u32::from_le_bytes(data[flags_offset..flags_offset + 4].try_into()?);

    let target = target_arch.unwrap_or("rv32i");
    let new_flags = match target {
        "rv32i" => orig_flags & !elf::EF_RISCV_RVE.0,
        "rv32e" => orig_flags | elf::EF_RISCV_RVE.0,
        "rv32ic" => (orig_flags & !elf::EF_RISCV_RVE.0) | elf::EF_RISCV_RVC.0,
        "rv32ec" => orig_flags | elf::EF_RISCV_RVE.0 | elf::EF_RISCV_RVC.0,
        other => {
            return Err(format!(
                "Unknown target architecture '{}'. Expected 'rv32i', 'rv32e', 'rv32ic', or 'rv32ec'",
                other
            )
            .into());
        }
    };
    data[flags_offset..flags_offset + 4].copy_from_slice(&new_flags.to_le_bytes());

    // Also update architecture string in .riscv.attributes if present
    let (from_str, to_str) = match target {
        "rv32i" | "rv32ic" => (b"rv32e", b"rv32i"),
        "rv32e" | "rv32ec" => (b"rv32i", b"rv32e"),
        _ => unreachable!(),
    };
    if let Ok(file) = object::File::parse(&*data)
        && let Some(sec) = file.section_by_name(".riscv.attributes")
        && let Some((offset, size)) = sec.file_range()
    {
        let start = offset as usize;
        let end = (offset + size) as usize;
        if end <= data.len() {
            let mut i = start;
            while i + from_str.len() <= end {
                if &data[i..i + from_str.len()] == from_str {
                    data[i..i + to_str.len()].copy_from_slice(to_str);
                    i += to_str.len();
                } else {
                    i += 1;
                }
            }
        }
    }

    fs::write(output_path, data)?;
    println!(
        "Promoted '{}' -> '{}' to {} (EF_RISCV_RVE: 0x{:x} -> 0x{:x})",
        input_path, output_path, target, orig_flags, new_flags
    );

    Ok(())
}

fn remap_register(reg: &mut usize) -> Result<(), Box<dyn Error>> {
    if *reg > 15 {
        return Err(format!("register x{} exceeds x15; expected RV32E input", *reg).into());
    }
    if *reg != 0 {
        *reg += 15;
    }
    Ok(())
}

fn remap_instruction(instr: &mut Instruction) -> Result<(), Box<dyn Error>> {
    match instr {
        Instruction::lui { rd, .. } | Instruction::auipc { rd, .. } => {
            remap_register(rd)?;
        }
        Instruction::jal { rd, .. } => {
            remap_register(rd)?;
        }
        Instruction::jalr { rd, rs1, .. } => {
            remap_register(rd)?;
            remap_register(rs1)?;
        }
        Instruction::beq { rs1, rs2, .. }
        | Instruction::bne { rs1, rs2, .. }
        | Instruction::blt { rs1, rs2, .. }
        | Instruction::bge { rs1, rs2, .. }
        | Instruction::bltu { rs1, rs2, .. }
        | Instruction::bgeu { rs1, rs2, .. } => {
            remap_register(rs1)?;
            remap_register(rs2)?;
        }
        Instruction::lb { rd, rs1, .. }
        | Instruction::lh { rd, rs1, .. }
        | Instruction::lw { rd, rs1, .. }
        | Instruction::lbu { rd, rs1, .. }
        | Instruction::lhu { rd, rs1, .. } => {
            remap_register(rd)?;
            remap_register(rs1)?;
        }
        Instruction::sb { rs1, rs2, .. }
        | Instruction::sh { rs1, rs2, .. }
        | Instruction::sw { rs1, rs2, .. } => {
            remap_register(rs1)?;
            remap_register(rs2)?;
        }
        Instruction::addi { rd, rs1, .. }
        | Instruction::slti { rd, rs1, .. }
        | Instruction::sltiu { rd, rs1, .. }
        | Instruction::xori { rd, rs1, .. }
        | Instruction::ori { rd, rs1, .. }
        | Instruction::andi { rd, rs1, .. }
        | Instruction::slli { rd, rs1, .. }
        | Instruction::srli { rd, rs1, .. }
        | Instruction::srai { rd, rs1, .. } => {
            remap_register(rd)?;
            remap_register(rs1)?;
        }
        Instruction::add { rd, rs1, rs2 }
        | Instruction::sub { rd, rs1, rs2 }
        | Instruction::sll { rd, rs1, rs2 }
        | Instruction::slt { rd, rs1, rs2 }
        | Instruction::sltu { rd, rs1, rs2 }
        | Instruction::xor { rd, rs1, rs2 }
        | Instruction::srl { rd, rs1, rs2 }
        | Instruction::sra { rd, rs1, rs2 }
        | Instruction::or { rd, rs1, rs2 }
        | Instruction::and { rd, rs1, rs2 } => {
            remap_register(rd)?;
            remap_register(rs1)?;
            remap_register(rs2)?;
        }
        Instruction::fence | Instruction::ecall | Instruction::ebreak | Instruction::unimp => {}
    }
    Ok(())
}

fn run_remap(input_path: &str, output_path: &str) -> Result<(), Box<dyn Error>> {
    let mut data = fs::read(input_path)?;
    if data.len() < 52 {
        return Err(format!(
            "File '{}' is too small to be a valid ELF header",
            input_path
        )
        .into());
    }

    if data[0..4] != elf::ELFMAG {
        return Err(format!("File '{}' is not an ELF binary", input_path).into());
    }

    if data[4] != 1 {
        return Err(format!(
            "File '{}' is not a 32-bit ELF binary (class: {})",
            input_path, data[4]
        )
        .into());
    }

    let e_machine = u16::from_le_bytes(data[18..20].try_into()?);
    if e_machine != elf::EM_RISCV.0 {
        return Err(format!("ELF machine is not RISC-V (e_machine = 0x{:x})", e_machine).into());
    }

    let file = object::File::parse(&*data)?;

    let mut exec_sections: Vec<(String, usize, usize)> = Vec::new();
    for section in file.sections() {
        let is_exec = match section.flags() {
            object::SectionFlags::Elf { sh_flags, .. } => (sh_flags.0 & elf::SHF_EXECINSTR.0) != 0,
            _ => false,
        };
        if is_exec && let Some((offset, size)) = section.file_range() {
            let name = section.name().unwrap_or("<unnamed>").to_string();
            exec_sections.push((name, offset as usize, size as usize));
        }
    }

    let mut total_instructions_remapped = 0;
    let section_count = exec_sections.len();

    for (name, offset, size) in exec_sections {
        let end = offset + size;
        let mut pos = offset;

        while pos + 4 <= end {
            let raw = u32::from_le_bytes(data[pos..pos + 4].try_into()?);
            if raw == 0 {
                // Zero alignment padding, leave as-is
                pos += 4;
                continue;
            }

            match rv32_isa::parse(raw) {
                Some(mut instr) => {
                    remap_instruction(&mut instr)?;
                    let new_raw = instr.encode();
                    data[pos..pos + 4].copy_from_slice(&new_raw.to_le_bytes());
                    total_instructions_remapped += 1;
                }
                None => {
                    return Err(format!(
                        "section '{}' contains unparseable instruction word 0x{:08x} at file offset 0x{:08x}",
                        name, raw, pos
                    )
                    .into());
                }
            }
            pos += 4;
        }
    }

    fs::write(output_path, &data)?;
    println!(
        "Remapped '{}' -> '{}': patched {} instructions across {} executable sections",
        input_path, output_path, total_instructions_remapped, section_count
    );

    Ok(())
}

fn run_post(linked_elf_path: &str, output_dir: &str) -> Result<(), Box<dyn Error>> {
    let out_dir = Path::new(output_dir);
    let index_path = out_dir.join("plt_index.json");
    if !index_path.exists() {
        return Err(format!("Missing 'plt_index.json' in '{}'", output_dir).into());
    }

    let index_content = fs::read_to_string(&index_path)?;
    let slots: HashMap<String, usize> = serde_json::from_str(&index_content)?;

    let elf_data = fs::read(linked_elf_path)?;
    let file = object::File::parse(&*elf_data)?;

    let vp_section = file
        .sections()
        .find(|s| s.name().map(|n| n == ".__sseocb_g.vP").unwrap_or(false))
        .ok_or_else(|| "Section '.__sseocb_g.vP' not found in linked ELF".to_string())?;

    let vp_base = vp_section.address();

    let mut symbol_map = HashMap::new();
    for sym in file.symbols() {
        if !sym.is_undefined()
            && let Ok(name) = sym.name()
        {
            symbol_map.insert(name.to_string(), sym.address());
        }
    }

    let mut entries: Vec<(&String, &usize)> = slots.iter().collect();
    entries.sort_by_key(|(_, slot)| *slot);

    let mut s_content = String::from(
        ".section .__sseocb_i.plt_offsets, \"a\", @progbits\n\
        .p2align 2\n\
        .global __sseocb_i_plt_offsets\n\
        __sseocb_i_plt_offsets:\n",
    );

    for (sym_name, slot) in entries {
        let sym_addr = symbol_map.get(sym_name).ok_or_else(|| {
            format!(
                "Symbol '{}' for slot {} not found in linked ELF",
                sym_name, slot
            )
        })?;

        if *sym_addr < vp_base {
            return Err(format!(
                "Symbol '{}' address 0x{:08x} is below __sseocb_g.vP base 0x{:08x}",
                sym_name, sym_addr, vp_base
            )
            .into());
        }

        let offset = sym_addr - vp_base;
        println!(
            "Slot {}: '{}' at 0x{:08x} (vP offset: 0x{:08x})",
            slot, sym_name, sym_addr, offset
        );

        s_content.push_str(&format!(
            "    .word 0x{:08x} /* slot {}: {} */\n",
            offset, slot, sym_name
        ));
    }

    let plt_vp_path = out_dir.join("plt_vP.s");
    fs::write(&plt_vp_path, s_content)?;
    println!("Generated '{}'", plt_vp_path.display());

    let vp_data = vp_section.data()?;
    let vp_raw_path = out_dir.join("vP_raw.bin");
    fs::write(&vp_raw_path, vp_data)?;
    let vp_raw_abs = fs::canonicalize(&vp_raw_path).unwrap_or_else(|_| vp_raw_path.clone());
    println!(
        "Extracted '.__sseocb_g.vP' ({} bytes) -> '{}'",
        vp_data.len(),
        vp_raw_abs.display()
    );

    let vp_path = out_dir.join("vP.s");
    let vp = format!(
        ".section .__sseocb_i.vP, \"a\", @progbits\n\
        .globl __sseocb_i_vpbase\n\
        .globl __sseocb_i_vpend\n\
        .p2align 2\n\
        __sseocb_i_vpbase:\n    \
            .incbin \"{}\"\n\
        __sseocb_i_vpend:\n",
        vp_raw_abs.display()
    );
    fs::write(&vp_path, vp)?;
    println!("Generated '{}'", vp_path.display());
    Ok(())
}

#[inline(always)]
fn encode_r(op: u8, rd: usize, mut rs1: usize, mut rs2: usize) -> u32 {
    if matches!(op, op::OP_ADD | op::OP_XOR | op::OP_OR | op::OP_AND) && rs1 > rs2 {
        std::mem::swap(&mut rs1, &mut rs2);
    }
    (encode_op(op) as u32)
        | (((rd as u32) & 0xF) << 8)
        | (((rs1 as u32) & 0xF) << 12)
        | (((rs2 as u32) & 0xF) << 16)
}

#[inline(always)]
fn encode_i(op: u8, rd: usize, rs1: usize, imm: i32) -> u32 {
    (encode_op(op) as u32)
        | (((rd as u32) & 0xF) << 8)
        | (((rs1 as u32) & 0xF) << 12)
        | (((imm as u32) & 0xFFF) << 20)
}

#[inline(always)]
fn encode_s(op: u8, rs1: usize, rs2: usize, imm: i32) -> u32 {
    (encode_op(op) as u32)
        | (((rs1 as u32) & 0xF) << 8)
        | (((rs2 as u32) & 0xF) << 12)
        | (((imm as u32) & 0xFFF) << 20)
}

#[inline(always)]
fn encode_b(op: u8, mut rs1: usize, mut rs2: usize, offset: i32) -> u32 {
    if matches!(op, op::OP_BEQ | op::OP_BNE) && rs1 > rs2 {
        std::mem::swap(&mut rs1, &mut rs2);
    }
    let imm12 = ((offset >> 1) as u32) & 0xFFF;
    (encode_op(op) as u32)
        | (((rs1 as u32) & 0xF) << 8)
        | (((rs2 as u32) & 0xF) << 12)
        | (imm12 << 20)
}

#[inline(always)]
fn encode_u(op: u8, rd: usize, imm: i32) -> u32 {
    let imm20 = ((imm as u32) >> 12) & 0xFFFFF;
    (encode_op(op) as u32) | (((rd as u32) & 0xF) << 8) | (imm20 << 12)
}

#[inline(always)]
fn encode_j(op: u8, rd: usize, vp_offset: u32) -> u32 {
    let imm20 = (vp_offset >> 1) & 0xFFFFF;
    (encode_op(op) as u32) | (((rd as u32) & 0xF) << 8) | (imm20 << 12)
}

fn transcode_rvc(raw: u16) -> Result<u16, String> {
    if raw == 0 {
        return Ok(0);
    }

    let op = raw & 0x3;
    let funct3 = (raw >> 13) & 0x7;

    match op {
        // Quadrant 0
        0 => match funct3 {
            0 => {
                // C.ADDI4SPN
                let rd_p = ((raw >> 2) & 0x7) as u16;
                let nzuimm = (((raw >> 7) & 0xF) << 6)
                    | (((raw >> 11) & 0x3) << 4)
                    | (((raw >> 5) & 0x1) << 3)
                    | (((raw >> 6) & 0x1) << 2);
                if nzuimm == 0 {
                    return Err(format!("Invalid C.ADDI4SPN with zero imm: 0x{:04x}", raw));
                }
                let uimm8 = (nzuimm >> 2) & 0xFF;
                Ok((c_op::C_ADDI4SPN as u16) | (rd_p << 5) | (uimm8 << 8))
            }
            2 => {
                // C.LW
                let rd_p = ((raw >> 2) & 0x7) as u16;
                let rs1_p = ((raw >> 7) & 0x7) as u16;
                let uimm = (((raw >> 5) & 0x1) << 6)
                    | (((raw >> 10) & 0x7) << 3)
                    | (((raw >> 6) & 0x1) << 2);
                let uimm5 = (uimm >> 2) & 0x1F;
                Ok((c_op::C_LW as u16) | (rd_p << 5) | (rs1_p << 8) | (uimm5 << 11))
            }
            6 => {
                // C.SW
                let rs2_p = ((raw >> 2) & 0x7) as u16;
                let rs1_p = ((raw >> 7) & 0x7) as u16;
                let uimm = (((raw >> 5) & 0x1) << 6)
                    | (((raw >> 10) & 0x7) << 3)
                    | (((raw >> 6) & 0x1) << 2);
                let uimm5 = (uimm >> 2) & 0x1F;
                Ok((c_op::C_SW as u16) | (rs2_p << 5) | (rs1_p << 8) | (uimm5 << 11))
            }
            _ => Err(format!("Unknown quadrant 0 RVC instruction: 0x{:04x}", raw)),
        },

        // Quadrant 1
        1 => match funct3 {
            0 => {
                // C.ADDI (or C.NOP if rd==0 and imm==0)
                let rd = ((raw >> 7) & 0x1F) as u16;
                if rd >= 16 {
                    return Err(format!("Register x{} exceeds x15 in C.ADDI", rd));
                }
                let raw_imm = (((raw >> 12) & 0x1) << 5) | ((raw >> 2) & 0x1F);
                Ok((c_op::C_ADDI as u16) | (rd << 5) | ((raw_imm as u16 & 0x3F) << 10))
            }
            1 => {
                // C.JAL
                let o11 = (raw >> 12) & 1;
                let o4 = (raw >> 11) & 1;
                let o9_8 = (raw >> 9) & 0x3;
                let o10 = (raw >> 8) & 1;
                let o6 = (raw >> 7) & 1;
                let o7 = (raw >> 6) & 1;
                let o3_1 = (raw >> 3) & 0x7;
                let o5 = (raw >> 2) & 1;
                let raw_offset = (o11 << 11)
                    | (o10 << 10)
                    | (o9_8 << 8)
                    | (o7 << 7)
                    | (o6 << 6)
                    | (o5 << 5)
                    | (o4 << 4)
                    | (o3_1 << 1);
                let off11 = (raw_offset >> 1) & 0x7FF;
                Ok((c_op::C_JAL as u16) | (off11 << 5))
            }
            2 => {
                // C.LI
                let rd = ((raw >> 7) & 0x1F) as u16;
                if rd >= 16 {
                    return Err(format!("Register x{} exceeds x15 in C.LI", rd));
                }
                let raw_imm = (((raw >> 12) & 0x1) << 5) | ((raw >> 2) & 0x1F);
                Ok((c_op::C_LI as u16) | (rd << 5) | ((raw_imm as u16 & 0x3F) << 10))
            }
            3 => {
                let rd = ((raw >> 7) & 0x1F) as u16;
                if rd == 2 {
                    // C.ADDI16SP
                    let o9 = (raw >> 12) & 1;
                    let o4 = (raw >> 6) & 1;
                    let o6 = (raw >> 5) & 1;
                    let o8_7 = (raw >> 3) & 0x3;
                    let o5 = (raw >> 2) & 1;
                    let raw_imm = (o9 << 9) | (o8_7 << 7) | (o6 << 6) | (o5 << 5) | (o4 << 4);
                    if raw_imm == 0 {
                        return Err(format!("Invalid C.ADDI16SP with zero imm: 0x{:04x}", raw));
                    }
                    let imm6 = (raw_imm >> 4) & 0x3F;
                    Ok((c_op::C_ADDI16SP as u16) | (2 << 5) | (imm6 << 10))
                } else {
                    // C.LUI
                    if rd >= 16 {
                        return Err(format!("Register x{} exceeds x15 in C.LUI", rd));
                    }
                    let o17 = (raw >> 12) & 1;
                    let o16_12 = (raw >> 2) & 0x1F;
                    let raw_imm = (o17 << 5) | o16_12;
                    if raw_imm == 0 {
                        return Err(format!("Invalid C.LUI with zero imm: 0x{:04x}", raw));
                    }
                    let imm6 = raw_imm & 0x3F;
                    Ok((c_op::C_LUI as u16) | (rd << 5) | (imm6 << 10))
                }
            }
            4 => {
                let subop = (raw >> 10) & 0x3;
                let rs1_p = ((raw >> 7) & 0x7) as u16;
                let rd_4b = rs1_p + 8;
                match subop {
                    0 => {
                        // C.SRLI
                        if ((raw >> 12) & 1) != 0 {
                            return Err(format!("Invalid C.SRLI with shamt[5]=1: 0x{:04x}", raw));
                        }
                        let shamt = ((raw >> 2) & 0x1F) as u16;
                        Ok((c_op::C_SRLI as u16) | (rd_4b << 5) | (shamt << 10))
                    }
                    1 => {
                        // C.SRAI
                        if ((raw >> 12) & 1) != 0 {
                            return Err(format!("Invalid C.SRAI with shamt[5]=1: 0x{:04x}", raw));
                        }
                        let shamt = ((raw >> 2) & 0x1F) as u16;
                        Ok((c_op::C_SRAI as u16) | (rd_4b << 5) | (shamt << 10))
                    }
                    2 => {
                        // C.ANDI
                        let raw_imm = (((raw >> 12) & 0x1) << 5) | ((raw >> 2) & 0x1F);
                        let imm6 = raw_imm & 0x3F;
                        Ok((c_op::C_ANDI as u16) | (rd_4b << 5) | (imm6 << 10))
                    }
                    3 => {
                        if ((raw >> 12) & 1) != 0 {
                            return Err(format!(
                                "Invalid RVC CA instruction with bit12=1: 0x{:04x}",
                                raw
                            ));
                        }
                        let funct2 = (raw >> 5) & 0x3;
                        let rs2_p = ((raw >> 2) & 0x7) as u16;
                        let rs2_4b = rs2_p + 8;
                        let op = match funct2 {
                            0 => c_op::C_SUB,
                            1 => c_op::C_XOR,
                            2 => c_op::C_OR,
                            3 => c_op::C_AND,
                            _ => unreachable!(),
                        };
                        Ok((op as u16) | (rd_4b << 5) | (rs2_4b << 9))
                    }
                    _ => unreachable!(),
                }
            }
            5 => {
                // C.J
                let o11 = (raw >> 12) & 1;
                let o4 = (raw >> 11) & 1;
                let o9_8 = (raw >> 9) & 0x3;
                let o10 = (raw >> 8) & 1;
                let o6 = (raw >> 7) & 1;
                let o7 = (raw >> 6) & 1;
                let o3_1 = (raw >> 3) & 0x7;
                let o5 = (raw >> 2) & 1;
                let raw_offset = (o11 << 11)
                    | (o10 << 10)
                    | (o9_8 << 8)
                    | (o7 << 7)
                    | (o6 << 6)
                    | (o5 << 5)
                    | (o4 << 4)
                    | (o3_1 << 1);
                let off11 = (raw_offset >> 1) & 0x7FF;
                Ok((c_op::C_J as u16) | (off11 << 5))
            }
            6 => {
                // C.BEQZ
                let rs1_p = ((raw >> 7) & 0x7) as u16;
                let o8 = (raw >> 12) & 1;
                let o4_3 = (raw >> 10) & 0x3;
                let o7_6 = (raw >> 5) & 0x3;
                let o2_1 = (raw >> 3) & 0x3;
                let o5 = (raw >> 2) & 1;
                let raw_offset = (o8 << 8) | (o7_6 << 6) | (o5 << 5) | (o4_3 << 3) | (o2_1 << 1);
                let off8 = (raw_offset >> 1) & 0xFF;
                Ok((c_op::C_BEQZ as u16) | (rs1_p << 5) | (off8 << 8))
            }
            7 => {
                // C.BNEZ
                let rs1_p = ((raw >> 7) & 0x7) as u16;
                let o8 = (raw >> 12) & 1;
                let o4_3 = (raw >> 10) & 0x3;
                let o7_6 = (raw >> 5) & 0x3;
                let o2_1 = (raw >> 3) & 0x3;
                let o5 = (raw >> 2) & 1;
                let raw_offset = (o8 << 8) | (o7_6 << 6) | (o5 << 5) | (o4_3 << 3) | (o2_1 << 1);
                let off8 = (raw_offset >> 1) & 0xFF;
                Ok((c_op::C_BNEZ as u16) | (rs1_p << 5) | (off8 << 8))
            }
            _ => Err(format!("Unknown quadrant 1 RVC instruction: 0x{:04x}", raw)),
        },

        // Quadrant 2
        2 => match funct3 {
            0 => {
                // C.SLLI
                if ((raw >> 12) & 1) != 0 {
                    return Err(format!("Invalid C.SLLI with shamt[5]=1: 0x{:04x}", raw));
                }
                let rd = ((raw >> 7) & 0x1F) as u16;
                if rd >= 16 {
                    return Err(format!("Register x{} exceeds x15 in C.SLLI", rd));
                }
                let shamt = ((raw >> 2) & 0x1F) as u16;
                Ok((c_op::C_SLLI as u16) | (rd << 5) | (shamt << 10))
            }
            2 => {
                // C.LWSP
                let rd = ((raw >> 7) & 0x1F) as u16;
                if rd == 0 {
                    return Err(format!("Invalid C.LWSP with rd=0: 0x{:04x}", raw));
                }
                if rd >= 16 {
                    return Err(format!("Register x{} exceeds x15 in C.LWSP", rd));
                }
                let uimm = (((raw >> 2) & 0x3) << 6)
                    | (((raw >> 12) & 1) << 5)
                    | (((raw >> 4) & 0x7) << 2);
                let uimm6 = (uimm >> 2) & 0x3F;
                Ok((c_op::C_LWSP as u16) | (rd << 5) | (uimm6 << 10))
            }
            4 => {
                let bit12 = (raw >> 12) & 1;
                let rs1 = ((raw >> 7) & 0x1F) as u16;
                let rs2 = ((raw >> 2) & 0x1F) as u16;
                if rs1 >= 16 || rs2 >= 16 {
                    return Err(format!(
                        "Register exceeds x15 in RVC quadrant 2: rs1={}, rs2={}",
                        rs1, rs2
                    ));
                }
                if bit12 == 0 {
                    if rs2 == 0 {
                        // C.JR
                        if rs1 == 0 {
                            return Err(format!("Invalid C.JR with rs1=0: 0x{:04x}", raw));
                        }
                        Ok((c_op::C_JR as u16) | (rs1 << 5))
                    } else {
                        // C.MV
                        Ok((c_op::C_MV as u16) | (rs1 << 5) | (rs2 << 9))
                    }
                } else if rs2 == 0 {
                    if rs1 == 0 {
                        // C.EBREAK
                        Ok(c_op::C_EBREAK as u16)
                    } else {
                        // C.JALR
                        Ok((c_op::C_JALR as u16) | (rs1 << 5))
                    }
                } else {
                    // C.ADD
                    Ok((c_op::C_ADD as u16) | (rs1 << 5) | (rs2 << 9))
                }
            }
            6 => {
                // C.SWSP
                let rs2 = ((raw >> 2) & 0x1F) as u16;
                if rs2 >= 16 {
                    return Err(format!("Register x{} exceeds x15 in C.SWSP", rs2));
                }
                let uimm = (((raw >> 7) & 0x3) << 6) | (((raw >> 9) & 0xF) << 2);
                let uimm6 = (uimm >> 2) & 0x3F;
                Ok((c_op::C_SWSP as u16) | (rs2 << 5) | (uimm6 << 10))
            }
            _ => Err(format!("Unknown quadrant 2 RVC instruction: 0x{:04x}", raw)),
        },
        _ => Err(format!("Invalid RVC opcode: 0x{:04x}", raw)),
    }
}

fn transcode_rv32(instr: Instruction, cur_pc: u32, vpbase: u32) -> Result<u32, String> {
    match instr {
        Instruction::lui { rd, imm } => {
            if rd >= 16 {
                return Err(format!("rd >= 16 in lui: {rd}"));
            }
            Ok(encode_u(op::OP_LUI, rd, imm))
        }
        Instruction::auipc { rd, imm } => {
            if rd >= 16 {
                return Err(format!("rd >= 16 in auipc: {rd}"));
            }
            Ok(encode_u(op::OP_AUIPC, rd, imm))
        }
        Instruction::jal { rd, imm } => {
            if rd >= 16 {
                return Err(format!("rd >= 16 in jal: {rd}"));
            }
            let target_pc = cur_pc.wrapping_add_signed(imm);
            let vp_offset = target_pc.wrapping_sub(vpbase);
            if vp_offset >= (1 << 21) || (vp_offset & 1) != 0 {
                return Err(format!(
                    "JAL target 0x{:08x} (vp_offset 0x{:x}) out of 2MiB range or misaligned at PC 0x{:08x}",
                    target_pc, vp_offset, cur_pc
                ));
            }
            Ok(encode_j(op::OP_JAL, rd, vp_offset))
        }
        Instruction::jalr { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in jalr: rd={rd}, rs1={rs1}"));
            }
            Ok(encode_i(op::OP_JALR, rd, rs1, imm))
        }
        Instruction::beq { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in beq"));
            }
            Ok(encode_b(op::OP_BEQ, rs1, rs2, imm))
        }
        Instruction::bne { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in bne"));
            }
            Ok(encode_b(op::OP_BNE, rs1, rs2, imm))
        }
        Instruction::blt { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in blt"));
            }
            Ok(encode_b(op::OP_BLT, rs1, rs2, imm))
        }
        Instruction::bge { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in bge"));
            }
            Ok(encode_b(op::OP_BGE, rs1, rs2, imm))
        }
        Instruction::bltu { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in bltu"));
            }
            Ok(encode_b(op::OP_BLTU, rs1, rs2, imm))
        }
        Instruction::bgeu { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in bgeu"));
            }
            Ok(encode_b(op::OP_BGEU, rs1, rs2, imm))
        }
        Instruction::lb { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in lb"));
            }
            Ok(encode_i(op::OP_LB, rd, rs1, imm))
        }
        Instruction::lh { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in lh"));
            }
            Ok(encode_i(op::OP_LH, rd, rs1, imm))
        }
        Instruction::lw { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in lw"));
            }
            Ok(encode_i(op::OP_LW, rd, rs1, imm))
        }
        Instruction::lbu { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in lbu"));
            }
            Ok(encode_i(op::OP_LBU, rd, rs1, imm))
        }
        Instruction::lhu { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in lhu"));
            }
            Ok(encode_i(op::OP_LHU, rd, rs1, imm))
        }
        Instruction::sb { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sb"));
            }
            Ok(encode_s(op::OP_SB, rs1, rs2, imm))
        }
        Instruction::sh { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sh"));
            }
            Ok(encode_s(op::OP_SH, rs1, rs2, imm))
        }
        Instruction::sw { rs1, rs2, imm } => {
            if rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sw"));
            }
            Ok(encode_s(op::OP_SW, rs1, rs2, imm))
        }
        Instruction::addi { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in addi"));
            }
            if rd == 0 && rs1 == 0 && imm == 0 {
                Ok(encode_op(op::OP_NOP) as u32)
            } else {
                Ok(encode_i(op::OP_ADDI, rd, rs1, imm))
            }
        }
        Instruction::slti { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in slti"));
            }
            Ok(encode_i(op::OP_SLTI, rd, rs1, imm))
        }
        Instruction::sltiu { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in sltiu"));
            }
            Ok(encode_i(op::OP_SLTIU, rd, rs1, imm))
        }
        Instruction::xori { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in xori"));
            }
            Ok(encode_i(op::OP_XORI, rd, rs1, imm))
        }
        Instruction::ori { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in ori"));
            }
            Ok(encode_i(op::OP_ORI, rd, rs1, imm))
        }
        Instruction::andi { rd, rs1, imm } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in andi"));
            }
            Ok(encode_i(op::OP_ANDI, rd, rs1, imm))
        }
        Instruction::slli { rd, rs1, shamt } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in slli"));
            }
            Ok(encode_i(op::OP_SLLI, rd, rs1, shamt as i32))
        }
        Instruction::srli { rd, rs1, shamt } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in srli"));
            }
            Ok(encode_i(op::OP_SRLI, rd, rs1, shamt as i32))
        }
        Instruction::srai { rd, rs1, shamt } => {
            if rd >= 16 || rs1 >= 16 {
                return Err(format!("reg >= 16 in srai"));
            }
            Ok(encode_i(op::OP_SRAI, rd, rs1, shamt as i32))
        }
        Instruction::add { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in add"));
            }
            Ok(encode_r(op::OP_ADD, rd, rs1, rs2))
        }
        Instruction::sub { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sub"));
            }
            Ok(encode_r(op::OP_SUB, rd, rs1, rs2))
        }
        Instruction::sll { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sll"));
            }
            Ok(encode_r(op::OP_SLL, rd, rs1, rs2))
        }
        Instruction::slt { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in slt"));
            }
            Ok(encode_r(op::OP_SLT, rd, rs1, rs2))
        }
        Instruction::sltu { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sltu"));
            }
            Ok(encode_r(op::OP_SLTU, rd, rs1, rs2))
        }
        Instruction::xor { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in xor"));
            }
            Ok(encode_r(op::OP_XOR, rd, rs1, rs2))
        }
        Instruction::srl { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in srl"));
            }
            Ok(encode_r(op::OP_SRL, rd, rs1, rs2))
        }
        Instruction::sra { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in sra"));
            }
            Ok(encode_r(op::OP_SRA, rd, rs1, rs2))
        }
        Instruction::or { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in or"));
            }
            Ok(encode_r(op::OP_OR, rd, rs1, rs2))
        }
        Instruction::and { rd, rs1, rs2 } => {
            if rd >= 16 || rs1 >= 16 || rs2 >= 16 {
                return Err(format!("reg >= 16 in and"));
            }
            Ok(encode_r(op::OP_AND, rd, rs1, rs2))
        }
        Instruction::fence => Ok(encode_op(op::OP_FENCE) as u32),
        Instruction::ecall => Ok(encode_op(op::OP_ECALL) as u32),
        Instruction::ebreak => Ok(encode_op(op::OP_EBREAK) as u32),
        Instruction::unimp => Ok(encode_op(op::OP_UNIMP) as u32),
    }
}

fn run_transcode(elf_path: &str) -> Result<(), Box<dyn Error>> {
    let mut data = fs::read(elf_path)?;
    let file = object::File::parse(&*data)?;

    let mut vpbase = None;
    let mut vpend = None;
    let mut vptext_end = None;

    for sym in file.symbols() {
        if let Ok(name) = sym.name() {
            if name == "__sseocb_g_vpbase" {
                vpbase = Some(sym.address());
            } else if name == "__sseocb_g_vpend" {
                vpend = Some(sym.address());
            } else if name == "__sseocb_g_vptext_end" {
                vptext_end = Some(sym.address());
            }
        }
    }

    let vp_sec = file
        .sections()
        .find(|s| s.name().map(|n| n == ".__sseocb_g.vP").unwrap_or(false))
        .ok_or_else(|| "Section '.__sseocb_g.vP' not found in ELF".to_string())?;

    let vpbase = vpbase.ok_or_else(|| "Symbol '__sseocb_g_vpbase' not found in ELF".to_string())?;
    let vpend = vpend.ok_or_else(|| "Symbol '__sseocb_g_vpend' not found in ELF".to_string())?;
    let vptext_end = vptext_end.unwrap_or(vpend);

    let (file_offset, file_size) = vp_sec
        .file_range()
        .ok_or_else(|| "Section '.__sseocb_g.vP' has no file range".to_string())?;

    let exec_size = (vptext_end.saturating_sub(vpbase) as usize).min(file_size as usize);
    let start_pos = file_offset as usize;
    let end_pos = start_pos + exec_size;
    let sec_addr = vpbase as u32;

    drop(file);

    let mut rvc_count = 0;
    let mut rv32_count = 0;
    let mut auipc_jalr_count = 0;
    let mut pos = start_pos;

    while pos < end_pos {
        let b0 = data[pos];
        if (b0 & 0b11) != 0b11 {
            // 2-byte compressed instruction
            if pos + 2 > end_pos {
                break;
            }
            let raw16 = u16::from_le_bytes(data[pos..pos + 2].try_into().unwrap());
            let transcoded = transcode_rvc(raw16).map_err(|e| {
                format!(
                    "Failed to transcode RVC at offset 0x{:x} (raw 0x{:04x}): {}",
                    pos, raw16, e
                )
            })?;
            data[pos..pos + 2].copy_from_slice(&transcoded.to_le_bytes());
            rvc_count += 1;
            pos += 2;
            continue;
        }

        if pos + 4 > end_pos {
            break;
        }

        let raw = u32::from_le_bytes(data[pos..pos + 4].try_into().unwrap());
        let op_code = rv32_isa::opcode(raw);
        let cur_pc = sec_addr.wrapping_add((pos - start_pos) as u32);

        // Check for 8-byte AUIPC + JALR pair
        if op_code == rv32_isa::opcode::AUIPC && rv32_isa::rd(raw) != 0 && pos + 8 <= end_pos {
            let raw2 = u32::from_le_bytes(data[pos + 4..pos + 8].try_into().unwrap());
            if (data[pos + 4] & 0b11) == 0b11
                && rv32_isa::opcode(raw2) == rv32_isa::opcode::JALR
                && rv32_isa::funct3(raw2) == rv32_isa::funct3::JALR
                && rv32_isa::rs1(raw2) == rv32_isa::rd(raw)
            {
                let auipc_rd = rv32_isa::rd(raw);
                let jalr_rd = rv32_isa::rd(raw2);
                if auipc_rd >= 16 || jalr_rd >= 16 {
                    return Err(format!("Register >= 16 in AUIPC+JALR at 0x{:x}", pos).into());
                }
                let imm_u = rv32_isa::imm_u(raw);
                let imm_i = rv32_isa::imm_i(raw2);
                let auipc_pc = cur_pc.wrapping_add_signed(imm_u);
                let target_pc = auipc_pc.wrapping_add_signed(imm_i) & !1;

                let word0 = (encode_op(op::OP_AUIPC_JALR) as u32)
                    | (((auipc_rd as u32) & 0xF) << 8)
                    | (((jalr_rd as u32) & 0xF) << 12);
                let word1 = target_pc;

                data[pos..pos + 4].copy_from_slice(&word0.to_le_bytes());
                data[pos + 4..pos + 8].copy_from_slice(&word1.to_le_bytes());
                auipc_jalr_count += 1;
                pos += 8;
                continue;
            }
        }

        // Standard 4-byte instruction
        let transcoded32 = if raw == 0 {
            encode_op(op::OP_NOP) as u32
        } else if op_code == rv32_isa::opcode::FENCE {
            encode_op(op::OP_FENCE) as u32
        } else {
            let instr = rv32_isa::parse(raw).ok_or_else(|| {
                format!(
                    "Failed to parse RV32 instruction 0x{:08x} at file offset 0x{:x}",
                    raw, pos
                )
            })?;
            transcode_rv32(instr, cur_pc, vpbase as u32).map_err(|e| {
                format!(
                    "Failed to transcode RV32 at offset 0x{:x} (raw 0x{:08x}): {}",
                    pos, raw, e
                )
            })?
        };

        data[pos..pos + 4].copy_from_slice(&transcoded32.to_le_bytes());
        rv32_count += 1;
        pos += 4;
    }

    fs::write(elf_path, &data)?;
    println!(
        "Transcoded '{}': {} RVC, {} RV32, {} AUIPC+JALR pairs (exec text: 0x{:x}..0x{:x})",
        elf_path, rvc_count, rv32_count, auipc_jalr_count, vpbase, vptext_end
    );

    Ok(())
}

fn run_compress_graemi(
    input_path: &str,
    output_path: &str,
    checkpoints: Option<usize>,
) -> Result<(), Box<dyn Error>> {
    let in_data = fs::read(input_path)?;
    // Use specified checkpoints or default to 1% checkpoints for speed
    let checkpoints = match checkpoints {
        Some(cp) if cp > 0 => cp,
        _ => (in_data.len() / 100).max(1),
    };
    let mut out_data = vec![0u8; graemi_compress::compress_bound(in_data.len(), checkpoints)];
    let size = graemi_compress::compress(&in_data, &mut out_data, checkpoints);
    out_data.truncate(size);
    fs::write(output_path, out_data)?;
    println!(
        "Graemi compressed '{}' ({} bytes) -> '{}' ({} bytes, {:.2}%, {} checkpoints)",
        input_path,
        in_data.len(),
        output_path,
        size,
        if in_data.is_empty() {
            100.0
        } else {
            (size as f64 / in_data.len() as f64) * 100.0
        },
        checkpoints
    );
    Ok(())
}

fn fnv1a_hash(parts: &[&[u8]]) -> u64 {
    const FNV_OFFSET_BASIS: u64 = 0xcbf29ce484222325;
    const FNV_PRIME: u64 = 0x100000001b3;

    let mut hash = FNV_OFFSET_BASIS;
    for part in parts {
        for &byte in *part {
            hash ^= byte as u64;
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    hash
}

/// Promotes every static (`STB_LOCAL`) function in an ELF object whose address is taken
/// to a global symbol named `__sseocb_s_<file>_<hash>_<name>` by parsing the object with
/// `object::build::elf::Builder` and writing out a fresh object file.
///
/// This lets `ld --wrap` intercept references to static functions (which it
/// otherwise ignores), while the file-name prefix and deterministic hash prevent
/// identically named statics from different translation units from colliding.
/// Static functions that do not have their address taken are kept local.
fn run_globalize(file_path: &str) -> Result<(), Box<dyn Error>> {
    let data = fs::read(file_path)?;
    let parsed = object::File::parse(&*data)?;

    // Identify symbols targeted by address relocations (i.e. address-taken).
    let mut address_taken_indices = HashSet::new();
    let mut address_taken_names = HashSet::new();

    for section in parsed.sections() {
        for (_offset, reloc) in section.relocations() {
            let is_address_reloc = match reloc.flags() {
                object::RelocationFlags::Elf { r_type } => matches!(
                    r_type,
                    elf::R_RISCV_32
                        | elf::R_RISCV_PCREL_HI20
                        | elf::R_RISCV_HI20
                        | elf::R_RISCV_32_PCREL
                        | elf::R_RISCV_PLT32
                ),
                _ => false,
            };
            if !is_address_reloc {
                continue;
            }
            if let object::RelocationTarget::Symbol(index) = reloc.target() {
                if index.0 > 0 {
                    address_taken_indices.insert(index.0 - 1);
                }
                if let Ok(sym) = parsed.symbol_by_index(index)
                    && let Ok(name) = sym.name()
                {
                    address_taken_names.insert(name.to_string());
                }
            }
        }
    }

    let mut builder = object::build::elf::Builder::read(&*data)?;

    // Determine the source filename from the STT_FILE symbol (e.g. "main.c"),
    // falling back to the object file path.
    let source_name = builder
        .symbols
        .iter()
        .find(|s| s.st_type() == elf::STT_FILE)
        .and_then(|s| std::str::from_utf8(&s.name).ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| file_path.to_string());
    let base_name = Path::new(&source_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("obj")
        .to_string();
    let sanitized: String = base_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();

    // Promote only named, defined, local function symbols whose address is taken.
    // `Builder::write` automatically reorders STB_LOCAL before STB_GLOBAL,
    // updates `.symtab`'s `sh_info`, rebuilds `.strtab`, and remaps relocations.
    let mut modified = false;
    for (sym_idx, sym) in builder.symbols.iter_mut().enumerate() {
        let Ok(name) = std::str::from_utf8(&sym.name) else {
            continue;
        };
        if sym.st_bind() == elf::STB_LOCAL
            && sym.st_type() == elf::STT_FUNC
            && sym.section.is_some()
            && !name.is_empty()
            && !name.starts_with("__sseocb_s_")
            && address_taken_indices.contains(&sym_idx)
            && address_taken_names.contains(name)
        {
            let content: &[u8] = if let Some(sec_id) = sym.section {
                let sec = builder.sections.get(sec_id);
                match &sec.data {
                    object::build::elf::SectionData::Data(d) => {
                        let start = sym.st_value as usize;
                        let end = (start + sym.st_size as usize).min(d.len());
                        if start < end {
                            &d[start..end]
                        } else if start < d.len() {
                            &d[start..]
                        } else {
                            &d[..]
                        }
                    }
                    _ => &[],
                }
            } else {
                &[]
            };

            let offset_bytes = sym.st_value.to_le_bytes();
            let hash = fnv1a_hash(&[
                content,
                base_name.as_bytes(),
                file_path.as_bytes(),
                &offset_bytes,
            ]);
            let hash_hex = format!("{:016x}", hash);
            let hash_8 = &hash_hex[..8];

            sym.name = format!("__sseocb_s_{sanitized}_{hash_8}_{name}")
                .into_bytes()
                .into();
            sym.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
            modified = true;
        }
    }

    if !modified {
        return Ok(());
    }

    // Clang objects often share a single .strtab for both symbol and section names.
    // `object::build::elf::Builder::write` requires a dedicated SectionString
    // section (.shstrtab), so ensure one exists if it was omitted.
    let has_shstrtab = builder
        .sections
        .iter()
        .any(|s| matches!(s.data, object::build::elf::SectionData::SectionString));
    if !has_shstrtab {
        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;
    }

    let mut out = Vec::with_capacity(data.len());
    builder.write(&mut out)?;
    fs::write(file_path, &out)?;
    Ok(())
}

fn read_elf_file(path: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let bytes = fs::read(path)?;
    // If it contains SHT_LLVM_ADDRSIG (0x6fff4c03), strip it via llvm-objcopy
    let has_addrsig = bytes.windows(4).any(|w| w == 0x6fff4c03u32.to_le_bytes());
    if has_addrsig {
        let temp_dir = std::env::temp_dir();
        let temp_file = temp_dir.join(format!(
            "sseocb_split_{}_{}.o",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let status = std::process::Command::new("llvm-objcopy")
            .arg("-R")
            .arg(".llvm_addrsig")
            .arg(path)
            .arg(&temp_file)
            .status();
        if let Ok(st) = status
            && st.success()
        {
            let stripped = fs::read(&temp_file)?;
            let _ = fs::remove_file(temp_file);
            return Ok(stripped);
        }
    }
    Ok(bytes)
}

fn copy_header(src: &object::build::elf::Header, dst: &mut object::build::elf::Header) {
    dst.os_abi = src.os_abi;
    dst.abi_version = src.abi_version;
    dst.e_type = src.e_type;
    dst.e_machine = src.e_machine;
    dst.e_entry = src.e_entry;
    dst.e_flags = src.e_flags;
    dst.e_phoff = src.e_phoff;
}

fn get_sanitized_file_name(
    builder: &object::build::elf::Builder,
    file_path: &str,
) -> (String, String) {
    let source_name = builder
        .symbols
        .iter()
        .find(|s| s.st_type() == elf::STT_FILE)
        .and_then(|s| std::str::from_utf8(s.name.as_slice()).ok())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| file_path.to_string());
    let base_name = Path::new(&source_name)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("obj")
        .to_string();
    let sanitized: String = base_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    (base_name, sanitized)
}

fn compute_promoted_name(
    sanitized_file: &str,
    base_name: &str,
    file_path: &str,
    content: &[u8],
    st_value: u64,
    sym_idx: usize,
    sym_name: &str,
) -> String {
    let offset_bytes = st_value.to_le_bytes();
    let sym_idx_bytes = sym_idx.to_le_bytes();
    let hash = fnv1a_hash(&[
        content,
        base_name.as_bytes(),
        file_path.as_bytes(),
        &offset_bytes,
        &sym_idx_bytes,
    ]);
    let hash_hex = format!("{:016x}", hash);
    let hash_8 = &hash_hex[..8];

    let sanitized_sym: String = sym_name
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    let clean_sym = if sanitized_sym.trim_matches('_').is_empty() {
        "local".to_string()
    } else {
        sanitized_sym
    };

    format!("__sseocb_s_{sanitized_file}_{hash_8}_{clean_sym}")
}

#[derive(Debug)]
struct SplitArgs {
    guest_path: String,
    native_path: Option<String>,
    split_path: String,
    out_guest_path: String,
    out_native_path: String,
    entry: String,
}

fn parse_split_args(args: &[String]) -> Result<SplitArgs, Box<dyn Error>> {
    let mut guest_path = None;
    let mut native_path = None;
    let mut split_path = None;
    let mut out_guest_path = None;
    let mut out_native_path = None;
    let mut entry = "_start".to_string();

    let mut i = 0;
    let mut positionals = Vec::new();
    while i < args.len() {
        match args[i].as_str() {
            "--split" => {
                i += 1;
                if i >= args.len() {
                    return Err("Missing value for --split".into());
                }
                split_path = Some(args[i].clone());
            }
            "--out-guest" => {
                i += 1;
                if i >= args.len() {
                    return Err("Missing value for --out-guest".into());
                }
                out_guest_path = Some(args[i].clone());
            }
            "--out-native" => {
                i += 1;
                if i >= args.len() {
                    return Err("Missing value for --out-native".into());
                }
                out_native_path = Some(args[i].clone());
            }
            "--native" | "--guest-native" => {
                i += 1;
                if i >= args.len() {
                    return Err("Missing value for --native".into());
                }
                native_path = Some(args[i].clone());
            }
            "--entry" => {
                i += 1;
                if i >= args.len() {
                    return Err("Missing value for --entry".into());
                }
                entry = args[i].clone();
            }
            "--guest" => {
                i += 1;
                if i >= args.len() {
                    return Err("Missing value for --guest".into());
                }
                guest_path = Some(args[i].clone());
            }
            other if !other.starts_with('-') => {
                positionals.push(other.to_string());
            }
            other => {
                return Err(format!("Unknown option for split: '{}'", other).into());
            }
        }
        i += 1;
    }

    if split_path.is_none() && out_guest_path.is_none() && out_native_path.is_none() {
        if positionals.len() == 5 {
            guest_path = Some(positionals[0].clone());
            native_path = Some(positionals[1].clone());
            split_path = Some(positionals[2].clone());
            out_guest_path = Some(positionals[3].clone());
            out_native_path = Some(positionals[4].clone());
        } else if positionals.len() == 4 {
            guest_path = Some(positionals[0].clone());
            split_path = Some(positionals[1].clone());
            out_guest_path = Some(positionals[2].clone());
            out_native_path = Some(positionals[3].clone());
        }
    } else if guest_path.is_none() && !positionals.is_empty() {
        guest_path = Some(positionals[0].clone());
        if native_path.is_none() && positionals.len() > 1 {
            native_path = Some(positionals[1].clone());
        }
    }

    let guest_path = guest_path.ok_or("Missing guest input object file")?;
    let split_path = split_path.ok_or("Missing split mapping JSON (--split)")?;
    let out_guest_path = out_guest_path.ok_or("Missing output guest file (--out-guest)")?;
    let out_native_path = out_native_path.ok_or("Missing output native file (--out-native)")?;

    Ok(SplitArgs {
        guest_path,
        native_path,
        split_path,
        out_guest_path,
        out_native_path,
        entry,
    })
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash)]
enum Destination {
    Guest,
    Native,
}

#[derive(Copy, Clone, PartialEq, Eq, Debug, Hash)]
enum SecDest {
    Guest,
    Native,
    Both,
}

struct SplitInputFile<'data> {
    path: String,
    base_name: String,
    sanitized: String,
    builder: object::build::elf::Builder<'data>,
}

fn is_outlined_name(name: &str) -> bool {
    name.contains("OUTLINED_FUNCTION_") || name.contains(".OUTLINED_")
}

fn is_non_call_jump_reloc(reloc: &object::build::elf::Relocation, sec_bytes: &[u8]) -> bool {
    let offset = reloc.r_offset as usize;
    match reloc.r_type {
        elf::R_RISCV_RVC_JUMP | elf::R_RISCV_RVC_BRANCH | elf::R_RISCV_BRANCH => true,
        elf::R_RISCV_JAL => {
            if offset + 4 <= sec_bytes.len() {
                let insn = u32::from_le_bytes(sec_bytes[offset..offset + 4].try_into().unwrap());
                ((insn >> 7) & 0x1F) != 1
            } else {
                false
            }
        }
        elf::R_RISCV_CALL | elf::R_RISCV_CALL_PLT => {
            if offset + 8 <= sec_bytes.len() {
                let insn2 =
                    u32::from_le_bytes(sec_bytes[offset + 4..offset + 8].try_into().unwrap());
                ((insn2 >> 7) & 0x1F) != 1
            } else {
                false
            }
        }
        _ => false,
    }
}

/// Enforces that OUTLINED_FUNCTION_* sections and tail-call/jump edges never cross
/// the Native <-> Guest boundary by demoting affected Native sections to Guest.
fn enforce_split_boundary_invariants(
    input_files: &[SplitInputFile<'_>],
    sec_dest: &mut HashMap<(usize, usize), SecDest>,
) {
    let mut global_defs: HashMap<&[u8], (usize, usize)> = HashMap::new();
    for (f_idx, file) in input_files.iter().enumerate() {
        for sym in file.builder.symbols.iter() {
            if sym.st_bind() != elf::STB_LOCAL
                && let Some(sec_id) = sym.section
            {
                let key = (f_idx, sec_id.index());
                if matches!(sec_dest.get(&key), Some(SecDest::Guest | SecDest::Native)) {
                    global_defs.entry(sym.name.as_slice()).or_insert(key);
                }
            }
        }
    }

    let mut sec_names: HashMap<(usize, usize), &str> = HashMap::new();
    for (f_idx, file) in input_files.iter().enumerate() {
        for sec in file.builder.sections.iter() {
            sec_names.insert(
                (f_idx, sec.id().index()),
                std::str::from_utf8(sec.name.as_slice()).unwrap_or(""),
            );
        }
    }

    let mut constrained_edges: Vec<((usize, usize), (usize, usize), &'static str)> = Vec::new();
    for (f_idx, file) in input_files.iter().enumerate() {
        for sec in file.builder.sections.iter() {
            let object::build::elf::SectionData::Relocation(ref relocs) = sec.data else {
                continue;
            };
            let Some(caller_sec_id) = sec.sh_info_section else {
                continue;
            };
            let caller_key = (f_idx, caller_sec_id.index());
            if !matches!(
                sec_dest.get(&caller_key),
                Some(SecDest::Guest | SecDest::Native)
            ) {
                continue;
            }

            let caller_sec = file.builder.sections.get(caller_sec_id);
            let caller_name = std::str::from_utf8(caller_sec.name.as_slice()).unwrap_or("");
            let caller_bytes: &[u8] = match &caller_sec.data {
                object::build::elf::SectionData::Data(d) => d.as_ref(),
                _ => &[],
            };

            for reloc in relocs {
                let Some(sym_id) = reloc.symbol else {
                    continue;
                };
                let sym = file.builder.symbols.get(sym_id);
                let callee_key = if let Some(def_sec_id) = sym.section {
                    (f_idx, def_sec_id.index())
                } else if sym.st_bind() != elf::STB_LOCAL {
                    let Some(&k) = global_defs.get(sym.name.as_slice()) else {
                        continue;
                    };
                    k
                } else {
                    continue;
                };

                if callee_key == caller_key
                    || !matches!(
                        sec_dest.get(&callee_key),
                        Some(SecDest::Guest | SecDest::Native)
                    )
                {
                    continue;
                }

                let callee_name = sec_names.get(&callee_key).copied().unwrap_or("");
                let sym_name = std::str::from_utf8(sym.name.as_slice()).unwrap_or("");

                if is_outlined_name(caller_name)
                    || is_outlined_name(callee_name)
                    || is_outlined_name(sym_name)
                {
                    constrained_edges.push((caller_key, callee_key, "outlined function"));
                } else if is_non_call_jump_reloc(reloc, caller_bytes) {
                    constrained_edges.push((caller_key, callee_key, "tail-call/jump"));
                }
            }
        }
    }

    loop {
        let mut changed = false;
        for &(u, v, reason) in &constrained_edges {
            let du = sec_dest[&u];
            let dv = sec_dest[&v];
            if du != dv {
                if du == SecDest::Native {
                    sec_dest.insert(u, SecDest::Guest);
                    changed = true;
                    println!(
                        "Note: forcing '{}' to guest mode ({} edge with '{}')",
                        sec_names.get(&u).copied().unwrap_or(""),
                        reason,
                        sec_names.get(&v).copied().unwrap_or("")
                    );
                }
                if dv == SecDest::Native {
                    sec_dest.insert(v, SecDest::Guest);
                    changed = true;
                    println!(
                        "Note: forcing '{}' to guest mode ({} edge with '{}')",
                        sec_names.get(&v).copied().unwrap_or(""),
                        reason,
                        sec_names.get(&u).copied().unwrap_or("")
                    );
                }
            }
        }
        if !changed {
            break;
        }
    }
}

fn run_split(args: &[String]) -> Result<(), Box<dyn Error>> {
    let split_args = parse_split_args(args)?;

    let split_json_data = fs::read_to_string(&split_args.split_path)?;
    let split_map: HashMap<String, String> = serde_json::from_str(&split_json_data)?;

    let guest_bytes = read_elf_file(&split_args.guest_path)?;
    let native_bytes = if let Some(ref p) = split_args.native_path {
        Some(read_elf_file(p)?)
    } else {
        None
    };

    let guest_builder = object::build::elf::Builder::read(guest_bytes.as_slice())?;
    let native_builder = if let Some(ref b) = native_bytes {
        Some(object::build::elf::Builder::read(b.as_slice())?)
    } else {
        None
    };

    let mut input_files = Vec::new();
    let (gb_name, gs_name) = get_sanitized_file_name(&guest_builder, &split_args.guest_path);
    input_files.push(SplitInputFile {
        path: split_args.guest_path.clone(),
        base_name: gb_name,
        sanitized: gs_name,
        builder: guest_builder,
    });
    if let Some(nb) = native_builder {
        let p = split_args.native_path.as_ref().unwrap();
        let (nb_name, ns_name) = get_sanitized_file_name(&nb, p);
        input_files.push(SplitInputFile {
            path: p.clone(),
            base_name: nb_name,
            sanitized: ns_name,
            builder: nb,
        });
    }

    // Identify which section defines the entry symbol
    let mut entry_sec_loc: Option<(usize, usize)> = None;
    for (f_idx, file) in input_files.iter().enumerate() {
        for sym in file.builder.symbols.iter() {
            if sym.name.as_slice() == split_args.entry.as_bytes()
                && let Some(sec_id) = sym.section
            {
                entry_sec_loc = Some((f_idx, sec_id.index()));
                break;
            }
        }
        if entry_sec_loc.is_some() {
            break;
        }
    }

    // Classify non-metadata sections
    let mut sec_dest: HashMap<(usize, usize), SecDest> = HashMap::new();

    for (f_idx, file) in input_files.iter().enumerate() {
        for sec in file.builder.sections.iter() {
            if matches!(
                sec.data,
                object::build::elf::SectionData::SectionString
                    | object::build::elf::SectionData::String
                    | object::build::elf::SectionData::Symbol
                    | object::build::elf::SectionData::SymbolSectionIndex
                    | object::build::elf::SectionData::Relocation(_)
            ) || sec.sh_type == elf::SHT_RELA
            {
                continue;
            }

            let is_entry = entry_sec_loc == Some((f_idx, sec.id().index()));
            let is_exec = (sec.sh_flags.0 & elf::SHF_EXECINSTR.0) != 0;
            let is_alloc = (sec.sh_flags.0 & elf::SHF_ALLOC.0) != 0;
            let sec_name = std::str::from_utf8(sec.name.as_slice()).unwrap_or("");

            let dest = if is_entry {
                if let Some(mode) = split_map.get(sec_name)
                    && mode == "native"
                {
                    println!(
                        "Note: forcing entry section '{}' to guest mode (defines entry symbol '{}')",
                        sec_name, split_args.entry
                    );
                }
                SecDest::Guest
            } else if is_exec {
                match split_map.get(sec_name).map(|s| s.as_str()) {
                    Some("native") => SecDest::Native,
                    Some("guest") => SecDest::Guest,
                    _ => {
                        if f_idx == 0 {
                            SecDest::Guest
                        } else {
                            SecDest::Native
                        }
                    }
                }
            } else if is_alloc {
                // All non-executable allocatable sections (.rodata*, .data*, .bss*) go to Guest
                SecDest::Guest
            } else {
                // Non-alloc metadata (.riscv.attributes, .comment, .note.GNU-stack)
                SecDest::Both
            };

            sec_dest.insert((f_idx, sec.id().index()), dest);
        }
    }

    enforce_split_boundary_invariants(&input_files, &mut sec_dest);

    // Detect cross-unit references & determine symbol promotions
    let mut promoted_names: HashMap<(usize, usize), String> = HashMap::new();

    for (f_idx, file) in input_files.iter().enumerate() {
        for sec in file.builder.sections.iter() {
            if let object::build::elf::SectionData::Relocation(ref relocs) = sec.data {
                let Some(target_sec_id) = sec.sh_info_section else {
                    continue;
                };
                let Some(&target_dest) = sec_dest.get(&(f_idx, target_sec_id.index())) else {
                    continue;
                };
                let target_dest = match target_dest {
                    SecDest::Guest => Destination::Guest,
                    SecDest::Native => Destination::Native,
                    SecDest::Both => continue,
                };

                for reloc in relocs {
                    let Some(sym_id) = reloc.symbol else {
                        continue;
                    };
                    let sym = file.builder.symbols.get(sym_id);
                    let Some(def_sec_id) = sym.section else {
                        continue;
                    };
                    let Some(&def_dest) = sec_dest.get(&(f_idx, def_sec_id.index())) else {
                        continue;
                    };
                    let def_dest = match def_dest {
                        SecDest::Guest => Destination::Guest,
                        SecDest::Native => Destination::Native,
                        SecDest::Both => continue,
                    };

                    if target_dest != def_dest && sym.st_bind() == elf::STB_LOCAL {
                        let sym_name = std::str::from_utf8(sym.name.as_slice()).unwrap_or("");
                        let global_name = if sym_name.starts_with("__sseocb_s_") {
                            sym_name.to_string()
                        } else {
                            let content: &[u8] = match &file.builder.sections.get(def_sec_id).data {
                                object::build::elf::SectionData::Data(d) => {
                                    let start = sym.st_value as usize;
                                    let end = (start + sym.st_size as usize).min(d.len());
                                    if start < end {
                                        &d[start..end]
                                    } else if start < d.len() {
                                        &d[start..]
                                    } else {
                                        &d[..]
                                    }
                                }
                                _ => &[],
                            };
                            compute_promoted_name(
                                &file.sanitized,
                                &file.base_name,
                                &file.path,
                                content,
                                sym.st_value,
                                sym_id.index(),
                                sym_name,
                            )
                        };
                        promoted_names.insert((f_idx, sym_id.index()), global_name);
                    }
                }
            }
        }
    }

    // Initialize builders
    let endian = input_files[0].builder.endian;
    let is_64 = input_files[0].builder.is_64;

    let mut builder_guest = object::build::elf::Builder::new(endian, is_64);
    copy_header(&input_files[0].builder.header, &mut builder_guest.header);

    let mut builder_native = object::build::elf::Builder::new(endian, is_64);
    if input_files.len() > 1 {
        copy_header(&input_files[1].builder.header, &mut builder_native.header);
    } else {
        copy_header(&input_files[0].builder.header, &mut builder_native.header);
    }

    fn init_builder_metadata<'a>(
        builder: &mut object::build::elf::Builder<'a>,
    ) -> object::build::elf::SectionId {
        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = object::build::elf::SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = object::build::elf::SectionData::Symbol;
        symtab.id()
    }

    let symtab_guest_id = init_builder_metadata(&mut builder_guest);
    let symtab_native_id = init_builder_metadata(&mut builder_native);

    // Copy non-relocation sections to builders
    let mut sec_map: HashMap<(usize, usize, Destination), object::build::elf::SectionId> =
        HashMap::new();
    let mut guest_exec_count = 0;
    let mut native_exec_count = 0;
    let mut guest_has_attributes = false;
    let mut native_has_attributes = false;

    for (f_idx, file) in input_files.iter().enumerate() {
        for sec in file.builder.sections.iter() {
            let Some(&dest) = sec_dest.get(&(f_idx, sec.id().index())) else {
                continue;
            };
            let is_exec = (sec.sh_flags.0 & elf::SHF_EXECINSTR.0) != 0;
            let is_attr = sec.name.as_slice() == b".riscv.attributes";

            if (dest == SecDest::Guest || dest == SecDest::Both)
                && (!is_attr || !guest_has_attributes)
            {
                if is_attr {
                    guest_has_attributes = true;
                }
                if is_exec {
                    guest_exec_count += 1;
                }
                let new_sec = builder_guest.sections.add();
                new_sec.name = sec.name.clone();
                new_sec.sh_type = sec.sh_type;
                new_sec.sh_flags = sec.sh_flags;
                new_sec.sh_addralign = sec.sh_addralign;
                new_sec.sh_entsize = sec.sh_entsize;
                let mut data = sec.data.clone();
                if (sec.sh_flags.0 & elf::SHF_EXECINSTR.0 != 0)
                    && let object::build::elf::SectionData::Data(ref mut bytes) = data
                    && bytes.len() % 4 != 0
                {
                    bytes.to_mut().extend_from_slice(&[0x01, 0x00]); // c.nop padding
                }
                new_sec.data = data;
                sec_map.insert((f_idx, sec.id().index(), Destination::Guest), new_sec.id());
            }
            if (dest == SecDest::Native || dest == SecDest::Both)
                && (!is_attr || !native_has_attributes)
            {
                if is_attr {
                    native_has_attributes = true;
                }
                if is_exec {
                    native_exec_count += 1;
                }
                let new_sec = builder_native.sections.add();
                new_sec.name = sec.name.clone();
                new_sec.sh_type = sec.sh_type;
                new_sec.sh_flags = sec.sh_flags;
                new_sec.sh_addralign = sec.sh_addralign;
                new_sec.sh_entsize = sec.sh_entsize;
                let mut data = sec.data.clone();
                if (sec.sh_flags.0 & elf::SHF_EXECINSTR.0 != 0)
                    && let object::build::elf::SectionData::Data(ref mut bytes) = data
                    && bytes.len() % 4 != 0
                {
                    bytes.to_mut().extend_from_slice(&[0x01, 0x00]); // c.nop padding
                }
                new_sec.data = data;
                sec_map.insert((f_idx, sec.id().index(), Destination::Native), new_sec.id());
            }
        }
    }

    if guest_exec_count == 0 {
        let text = builder_guest.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SectionFlags(elf::SHF_ALLOC.0 | elf::SHF_EXECINSTR.0);
        text.sh_addralign = 4;
        text.data = object::build::elf::SectionData::Data((&[][..]).into());
    }
    if native_exec_count == 0 {
        let text = builder_native.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SectionFlags(elf::SHF_ALLOC.0 | elf::SHF_EXECINSTR.0);
        text.sh_addralign = 4;
        text.data = object::build::elf::SectionData::Data((&[][..]).into());
    }

    // Populate symbols and copy relocations for each destination
    for out_dest in [Destination::Guest, Destination::Native] {
        let (builder, symtab_id) = match out_dest {
            Destination::Guest => (&mut builder_guest, symtab_guest_id),
            Destination::Native => (&mut builder_native, symtab_native_id),
        };

        let mut sym_map: HashMap<(usize, usize), object::build::elf::SymbolId> = HashMap::new();
        let mut undef_sym_map: HashMap<String, object::build::elf::SymbolId> = HashMap::new();

        // 1. Add all defined symbols whose section is in out_dest
        for (f_idx, file) in input_files.iter().enumerate() {
            for sym in file.builder.symbols.iter() {
                if let Some(old_sec_id) = sym.section {
                    if let Some(&new_sec_id) = sec_map.get(&(f_idx, old_sec_id.index(), out_dest)) {
                        let (name, binding, other, st_type) =
                            if let Some(pname) = promoted_names.get(&(f_idx, sym.id().index())) {
                                let t = if sym.st_type() == elf::STT_SECTION {
                                    elf::STT_NOTYPE
                                } else {
                                    sym.st_type()
                                };
                                (
                                    pname.as_bytes().to_vec().into(),
                                    elf::STB_GLOBAL,
                                    elf::SymbolOther::from(elf::STV_DEFAULT),
                                    t,
                                )
                            } else {
                                (sym.name.clone(), sym.st_bind(), sym.st_other, sym.st_type())
                            };

                        let new_sym = builder.symbols.add();
                        new_sym.name = name;
                        new_sym.section = Some(new_sec_id);
                        new_sym.set_st_info(binding, st_type);
                        new_sym.st_other = other;
                        new_sym.st_value = sym.st_value;
                        new_sym.st_size = sym.st_size;
                        sym_map.insert((f_idx, sym.id().index()), new_sym.id());
                    }
                } else if sym.st_shndx == elf::SHN_ABS && sym.st_type() == elf::STT_FILE {
                    let primary = match out_dest {
                        Destination::Guest => f_idx == 0,
                        Destination::Native => f_idx == input_files.len() - 1,
                    };
                    if primary {
                        let new_sym = builder.symbols.add();
                        new_sym.name = sym.name.clone();
                        new_sym.set_st_info(sym.st_bind(), sym.st_type());
                        new_sym.st_shndx = elf::SHN_ABS;
                        sym_map.insert((f_idx, sym.id().index()), new_sym.id());
                    }
                }
            }
        }

        // 2. Add undefined symbols needed by relocations in out_dest
        for (f_idx, file) in input_files.iter().enumerate() {
            for sec in file.builder.sections.iter() {
                if let object::build::elf::SectionData::Relocation(ref relocs) = sec.data {
                    let Some(target_sec_id) = sec.sh_info_section else {
                        continue;
                    };
                    if !sec_map.contains_key(&(f_idx, target_sec_id.index(), out_dest)) {
                        continue;
                    }

                    for reloc in relocs {
                        let Some(old_sym_id) = reloc.symbol else {
                            continue;
                        };
                        if sym_map.contains_key(&(f_idx, old_sym_id.index())) {
                            continue;
                        }

                        let old_sym = file.builder.symbols.get(old_sym_id);
                        let (global_name, st_bind, st_type) =
                            if let Some(pname) = promoted_names.get(&(f_idx, old_sym_id.index())) {
                                let t = if old_sym.st_type() == elf::STT_SECTION {
                                    elf::STT_NOTYPE
                                } else {
                                    old_sym.st_type()
                                };
                                (pname.clone(), elf::STB_GLOBAL, t)
                            } else if let Ok(s) = std::str::from_utf8(old_sym.name.as_slice()) {
                                (s.to_string(), old_sym.st_bind(), old_sym.st_type())
                            } else {
                                (
                                    format!("__sseocb_anon_{}", old_sym_id.index()),
                                    old_sym.st_bind(),
                                    old_sym.st_type(),
                                )
                            };

                        let undef_id =
                            *undef_sym_map.entry(global_name.clone()).or_insert_with(|| {
                                let s = builder.symbols.add();
                                s.name = global_name.into_bytes().into();
                                s.set_st_info(st_bind, st_type);
                                s.st_shndx = elf::SHN_UNDEF;
                                s.id()
                            });
                        sym_map.insert((f_idx, old_sym_id.index()), undef_id);
                    }
                }
            }
        }

        // 3. Copy and remap relocations
        for (f_idx, file) in input_files.iter().enumerate() {
            for sec in file.builder.sections.iter() {
                if let object::build::elf::SectionData::Relocation(ref relocs) = sec.data {
                    let Some(target_sec_id) = sec.sh_info_section else {
                        continue;
                    };
                    let Some(&new_info_sec_id) =
                        sec_map.get(&(f_idx, target_sec_id.index(), out_dest))
                    else {
                        continue;
                    };

                    let mut new_relocs = Vec::with_capacity(relocs.len());
                    for r in relocs {
                        let new_sym = r.symbol.map(|old_id| {
                            *sym_map.get(&(f_idx, old_id.index())).unwrap_or_else(|| {
                                panic!(
                                    "Relocation symbol {:?} in file {} section {:?} not found in sym_map",
                                    old_id.index(), f_idx, sec.name
                                );
                            })
                        });
                        new_relocs.push(object::build::elf::Relocation {
                            r_offset: r.r_offset,
                            symbol: new_sym,
                            r_type: r.r_type,
                            r_addend: r.r_addend,
                        });
                    }

                    let new_rel_sec = builder.sections.add();
                    new_rel_sec.name = sec.name.clone();
                    new_rel_sec.sh_type = sec.sh_type;
                    new_rel_sec.sh_flags = sec.sh_flags;
                    new_rel_sec.sh_addralign = sec.sh_addralign;
                    new_rel_sec.sh_entsize = sec.sh_entsize;
                    new_rel_sec.sh_info_section = Some(new_info_sec_id);
                    new_rel_sec.sh_link_section = Some(symtab_id);
                    new_rel_sec.data = object::build::elf::SectionData::Relocation(new_relocs);
                }
            }
        }
    }

    if let Some(parent) = Path::new(&split_args.out_guest_path).parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Some(parent) = Path::new(&split_args.out_native_path).parent() {
        let _ = fs::create_dir_all(parent);
    }

    let mut guest_buf = Vec::new();
    builder_guest.write(&mut guest_buf)?;
    fs::write(&split_args.out_guest_path, guest_buf)?;

    let mut native_buf = Vec::new();
    builder_native.write(&mut native_buf)?;
    fs::write(&split_args.out_native_path, native_buf)?;

    println!("=== Tool Split Summary ===");
    println!("Guest input:          {}", split_args.guest_path);
    if let Some(ref p) = split_args.native_path {
        println!("Native input:         {}", p);
    }
    println!("Split JSON:           {}", split_args.split_path);
    println!("Entry symbol:         {}", split_args.entry);
    println!("Output guest:         {}", split_args.out_guest_path);
    println!("Output native:        {}", split_args.out_native_path);
    println!("Guest exec sections:  {}", guest_exec_count);
    println!("Native exec sections: {}", native_exec_count);
    println!("Promoted symbols:     {}", promoted_names.len());

    Ok(())
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 2 {
        eprintln!(
            "Usage: tool <pre|post|transcode|promote|remap|globalize|split|compress-graemi> <args...>"
        );
        eprintln!("  tool globalize <input.o>");
        eprintln!(
            "  tool split <guest.o> --split <split.json> --out-guest <guest-split.o> --out-native <guest-native-split.o> [--native <guest-native.o>] [--entry <symbol>]"
        );
        eprintln!(
            "  tool pre <input.o> <output_dir> [--native <native.o>] [--vpbase <addr>] [--vpsize <size>] [--entry <symbol>]"
        );
        eprintln!("  tool post <linked_o> <output_dir>");
        eprintln!("  tool transcode <elf_path>");
        eprintln!("  tool promote <input.o> <output.o> [rv32i|rv32e|rv32ic|rv32ec]");
        eprintln!("  tool remap <input.o> <output.o>");
        eprintln!("  tool compress-graemi <input.bin> <output.bin>");
        std::process::exit(1);
    }

    match args[1].as_str() {
        "split" => {
            if args.len() < 3 {
                eprintln!(
                    "Usage: tool split <guest.o> --split <split.json> --out-guest <guest-split.o> --out-native <guest-native-split.o> [--native <guest-native.o>] [--entry <symbol>]"
                );
                std::process::exit(1);
            }
            run_split(&args[2..])?;
        }
        "globalize" => {
            if args.len() < 3 {
                eprintln!("Usage: tool globalize <input.o>");
                std::process::exit(1);
            }
            run_globalize(&args[2])?;
        }
        "compress-graemi" => {
            if args.len() < 4 {
                eprintln!("Usage: tool compress-graemi <input.bin> <output.bin> [checkpoints]");
                std::process::exit(1);
            }
            let checkpoints = if args.len() >= 5 {
                Some(args[4].parse::<usize>()?)
            } else {
                None
            };
            run_compress_graemi(&args[2], &args[3], checkpoints)?;
        }
        "promote" => {
            if args.len() < 4 {
                eprintln!("Usage: tool promote <input.o> <output.o> [rv32i|rv32e|rv32ic|rv32ec]");
                std::process::exit(1);
            }
            let target_arch = args.get(4).map(|s| s.as_str());
            run_promote(&args[2], &args[3], target_arch)?;
        }
        "remap" => {
            if args.len() < 4 {
                eprintln!("Usage: tool remap <input.o> <output.o>");
                std::process::exit(1);
            }
            run_remap(&args[2], &args[3])?;
        }
        "pre" => {
            if args.len() < 4 {
                eprintln!(
                    "Usage: tool pre <input.o> <output_dir> [--native <native.o>] [--vpbase <addr>] [--vpsize <size>] [--entry <symbol>] [--profile <profile.txt>]"
                );
                std::process::exit(1);
            }

            let mut native_file: Option<String> = None;
            let mut vpbase = 0xFFF0_0000u64; // Default: 4 GiB - 1 MiB
            let mut vpsize = 0x0010_0000u64; // Default: 1 MiB
            let mut entry = "_start".to_string(); // Default: _start
            let mut profile_file: Option<String> = None;
            let mut include_sections: Vec<String> = Vec::new();
            let mut live_sections_file: Option<String> = None;

            let mut i = 4;
            while i < args.len() {
                match args[i].as_str() {
                    "--live-sections" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --live-sections");
                            std::process::exit(1);
                        }
                        live_sections_file = Some(args[i].clone());
                    }
                    "--include-section" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --include-section");
                            std::process::exit(1);
                        }
                        include_sections.push(args[i].clone());
                    }
                    "--include-sections" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --include-sections");
                            std::process::exit(1);
                        }
                        for s in args[i].split(',') {
                            let trimmed = s.trim();
                            if !trimmed.is_empty() {
                                include_sections.push(trimmed.to_string());
                            }
                        }
                    }
                    "--native" | "--guest-native" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --native");
                            std::process::exit(1);
                        }
                        native_file = Some(args[i].clone());
                    }
                    "--vpbase" | "--vp-base" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --vpbase");
                            std::process::exit(1);
                        }
                        vpbase = parse_addr(&args[i])?;
                    }
                    "--vpsize" | "--vp-size" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --vpsize");
                            std::process::exit(1);
                        }
                        vpsize = parse_size(&args[i])?;
                    }
                    "--entry" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --entry");
                            std::process::exit(1);
                        }
                        entry = args[i].clone();
                    }
                    "--profile" => {
                        i += 1;
                        if i >= args.len() {
                            eprintln!("Missing value for --profile");
                            std::process::exit(1);
                        }
                        profile_file = Some(args[i].clone());
                    }
                    other => {
                        eprintln!("Unknown option '{}'", other);
                        std::process::exit(1);
                    }
                }
                i += 1;
            }

            run_pre(
                &args[2],
                native_file.as_deref(),
                &args[3],
                vpbase,
                vpsize,
                &entry,
                profile_file.as_deref(),
                &include_sections,
                live_sections_file.as_deref(),
            )?;
        }
        "post" => {
            if args.len() < 4 {
                eprintln!("Usage: tool post <linked_o> <output_dir>");
                std::process::exit(1);
            }
            run_post(&args[2], &args[3])?;
        }
        "transcode" | "bcj-filter" => {
            if args.len() < 3 {
                eprintln!("Usage: tool transcode <elf_path>");
                std::process::exit(1);
            }
            run_transcode(&args[2])?;
        }
        other => {
            eprintln!(
                "Unknown command: '{}'. Expected 'pre', 'post', 'transcode', 'promote', 'remap', 'globalize', or 'compress-graemi'",
                other
            );
            std::process::exit(1);
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_remap_register() {
        let mut r = 0;
        remap_register(&mut r).unwrap();
        assert_eq!(r, 0); // x0 is unchanged

        let mut r = 1;
        remap_register(&mut r).unwrap();
        assert_eq!(r, 16); // x1 -> x16

        let mut r = 15;
        remap_register(&mut r).unwrap();
        assert_eq!(r, 30); // x15 -> x30

        let mut r = 16;
        assert!(remap_register(&mut r).is_err()); // x16 rejected

        let mut r = 31;
        assert!(remap_register(&mut r).is_err()); // x31 rejected
    }

    #[test]
    fn test_remap_instruction_r_type() {
        let mut instr = Instruction::add {
            rd: 1,
            rs1: 2,
            rs2: 3,
        };
        remap_instruction(&mut instr).unwrap();
        assert_eq!(
            instr,
            Instruction::add {
                rd: 16,
                rs1: 17,
                rs2: 18
            }
        );

        let mut instr_zero = Instruction::sub {
            rd: 0,
            rs1: 1,
            rs2: 15,
        };
        remap_instruction(&mut instr_zero).unwrap();
        assert_eq!(
            instr_zero,
            Instruction::sub {
                rd: 0,
                rs1: 16,
                rs2: 30
            }
        );
    }

    #[test]
    fn test_remap_instruction_i_type() {
        let mut instr = Instruction::addi {
            rd: 1,
            rs1: 0,
            imm: 42,
        };
        remap_instruction(&mut instr).unwrap();
        assert_eq!(
            instr,
            Instruction::addi {
                rd: 16,
                rs1: 0,
                imm: 42
            }
        );

        let mut instr_load = Instruction::lw {
            rd: 10,
            rs1: 2,
            imm: -4,
        };
        remap_instruction(&mut instr_load).unwrap();
        assert_eq!(
            instr_load,
            Instruction::lw {
                rd: 25,
                rs1: 17,
                imm: -4
            }
        );

        let mut instr_shift = Instruction::slli {
            rd: 15,
            rs1: 5,
            shamt: 2,
        };
        remap_instruction(&mut instr_shift).unwrap();
        assert_eq!(
            instr_shift,
            Instruction::slli {
                rd: 30,
                rs1: 20,
                shamt: 2
            }
        );
    }

    #[test]
    fn test_remap_instruction_s_type() {
        let mut instr = Instruction::sw {
            rs1: 2,
            rs2: 1,
            imm: 12,
        };
        remap_instruction(&mut instr).unwrap();
        assert_eq!(
            instr,
            Instruction::sw {
                rs1: 17,
                rs2: 16,
                imm: 12
            }
        );
    }

    #[test]
    fn test_remap_instruction_b_type() {
        let mut instr = Instruction::beq {
            rs1: 1,
            rs2: 2,
            imm: -8,
        };
        remap_instruction(&mut instr).unwrap();
        assert_eq!(
            instr,
            Instruction::beq {
                rs1: 16,
                rs2: 17,
                imm: -8
            }
        );
    }

    #[test]
    fn test_remap_instruction_u_and_j_type() {
        let mut instr_lui = Instruction::lui {
            rd: 15,
            imm: 0x12345000,
        };
        remap_instruction(&mut instr_lui).unwrap();
        assert_eq!(
            instr_lui,
            Instruction::lui {
                rd: 30,
                imm: 0x12345000
            }
        );

        let mut instr_jal = Instruction::jal { rd: 1, imm: 100 };
        remap_instruction(&mut instr_jal).unwrap();
        assert_eq!(instr_jal, Instruction::jal { rd: 16, imm: 100 });
    }

    #[test]
    fn test_remap_instruction_system() {
        let mut fence = Instruction::fence;
        remap_instruction(&mut fence).unwrap();
        assert_eq!(fence, Instruction::fence);

        let mut ebreak = Instruction::ebreak;
        remap_instruction(&mut ebreak).unwrap();
        assert_eq!(ebreak, Instruction::ebreak);

        let mut unimp = Instruction::unimp;
        remap_instruction(&mut unimp).unwrap();
        assert_eq!(unimp, Instruction::unimp);
    }

    #[test]
    fn test_remap_instruction_rejects_above_x15() {
        let mut instr = Instruction::add {
            rd: 16,
            rs1: 1,
            rs2: 2,
        };
        assert!(remap_instruction(&mut instr).is_err());

        let mut instr = Instruction::lw {
            rd: 1,
            rs1: 20,
            imm: 0,
        };
        assert!(remap_instruction(&mut instr).is_err());
    }

    #[test]
    fn test_compress_graemi() {
        let temp_dir = std::env::temp_dir();
        let in_path = temp_dir.join("test_sseocb_graemi_in.bin");
        let out_path = temp_dir.join("test_sseocb_graemi_out.bin");

        let original_data =
            b"Hello, Graemi compression inside SSEOCB tool! Repeated Repeated Repeated data!";
        fs::write(&in_path, original_data).unwrap();

        run_compress_graemi(in_path.to_str().unwrap(), out_path.to_str().unwrap(), None).unwrap();

        let compressed_data = fs::read(&out_path).unwrap();
        assert!(!compressed_data.is_empty());

        for offset in (0..original_data.len()).step_by(4) {
            let win = (original_data.len() - offset).min(4);
            let mut buf = [0u8; 4];
            let ok = graemi_decompress::decompress(&compressed_data, &mut buf[..win], offset);
            assert!(ok, "failed to decompress at offset {offset}");
            assert_eq!(
                &buf[..win],
                &original_data[offset..offset + win],
                "mismatch at offset {offset}"
            );
        }

        let _ = fs::remove_file(in_path);
        let _ = fs::remove_file(out_path);
    }

    /// Builds a minimal 32-bit little-endian RISC-V ELF relocatable object
    /// using `object::build::elf::Builder` with a `.text` section and custom symbols.
    fn build_test_elf(
        file_name: Option<&[u8]>,
        defined_funcs: &[(&[u8], bool)],
        undefined_syms: &[&[u8]],
        address_taken_syms: &[&[u8]],
    ) -> Vec<u8> {
        use object::build::elf::SectionData;

        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, false);
        builder.header.e_type = elf::ET_REL;
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = SectionData::Symbol;
        let symtab_id = symtab.id();

        let text = builder.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        text.sh_addralign = 4;
        text.data =
            SectionData::Data((&[0x13u8, 0x00, 0x00, 0x00, 0x67, 0x80, 0x00, 0x00][..]).into());
        let text_id = text.id();

        if let Some(fname) = file_name {
            let s = builder.symbols.add();
            s.name = fname.into();
            s.set_st_info(elf::STB_LOCAL, elf::STT_FILE);
            s.st_shndx = elf::SHN_ABS;
        }

        let mut relocs = Vec::new();
        for &(name, is_global) in defined_funcs {
            let s = builder.symbols.add();
            s.name = name.into();
            let bind = if is_global {
                elf::STB_GLOBAL
            } else {
                elf::STB_LOCAL
            };
            s.set_st_info(bind, elf::STT_FUNC);
            s.section = Some(text_id);
            if address_taken_syms.contains(&name) {
                relocs.push(object::build::elf::Relocation {
                    r_offset: 0,
                    symbol: Some(s.id()),
                    r_type: elf::R_RISCV_PCREL_HI20,
                    r_addend: 0,
                });
            }
        }

        if !relocs.is_empty() {
            let rel_sec = builder.sections.add();
            rel_sec.name = (&b".rela.text"[..]).into();
            rel_sec.sh_type = elf::SHT_RELA;
            rel_sec.sh_flags = elf::SectionFlags(0);
            rel_sec.sh_info_section = Some(text_id);
            rel_sec.sh_link_section = Some(symtab_id);
            rel_sec.sh_addralign = 4;
            rel_sec.data = SectionData::Relocation(relocs);
        }

        for &name in undefined_syms {
            let s = builder.symbols.add();
            s.name = name.into();
            s.set_st_info(elf::STB_GLOBAL, elf::STT_NOTYPE);
        }

        let mut buf = Vec::new();
        builder.write(&mut buf).unwrap();
        buf
    }

    #[test]
    fn test_globalize_elf() {
        let test_o = std::env::temp_dir().join("test_globalize_unit.o");
        let elf_bytes = build_test_elf(
            Some(b"test.c"),
            &[(b"foo", false), (b"bar", true)],
            &[],
            &[b"foo"],
        );

        fs::write(&test_o, elf_bytes).unwrap();
        run_globalize(test_o.to_str().unwrap()).unwrap();

        let updated = fs::read(&test_o).unwrap();
        let parsed = object::File::parse(&*updated).unwrap();
        let sym = parsed
            .symbols()
            .find(|s| {
                if let Ok(name) = s.name() {
                    name.starts_with("__sseocb_s_test_c_") && name.ends_with("_foo")
                } else {
                    false
                }
            })
            .expect("Renamed symbol not found");
        assert!(sym.is_global());

        let _ = fs::remove_file(test_o);
    }

    #[test]
    fn test_globalize_offset_differentiation() {
        let test_o = std::env::temp_dir().join("test_globalize_offset_unit.o");

        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, true);
        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = object::build::elf::SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = object::build::elf::SectionData::Symbol;
        let symtab_id = symtab.id();

        let text = builder.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        text.sh_addralign = 4;
        text.data = object::build::elf::SectionData::Data(
            (&[
                0x13, 0x00, 0x00, 0x00, 0x67, 0x80, 0x00, 0x00, // func 1 at offset 0
                0x13, 0x00, 0x00, 0x00, 0x67, 0x80, 0x00,
                0x00, // func 2 at offset 8 (identical)
            ][..])
                .into(),
        );
        let text_id = text.id();

        let s_file = builder.symbols.add();
        s_file.name = (&b"common.c"[..]).into();
        s_file.set_st_info(elf::STB_LOCAL, elf::STT_FILE);
        s_file.st_shndx = elf::SHN_ABS;

        let s1 = builder.symbols.add();
        s1.name = (&b"helper"[..]).into();
        s1.set_st_info(elf::STB_LOCAL, elf::STT_FUNC);
        s1.section = Some(text_id);
        s1.st_value = 0;
        s1.st_size = 8;
        let s1_id = s1.id();

        let s2 = builder.symbols.add();
        s2.name = (&b"helper"[..]).into();
        s2.set_st_info(elf::STB_LOCAL, elf::STT_FUNC);
        s2.section = Some(text_id);
        s2.st_value = 8;
        s2.st_size = 8;
        let s2_id = s2.id();

        let rel_sec = builder.sections.add();
        rel_sec.name = (&b".rela.text"[..]).into();
        rel_sec.sh_type = elf::SHT_RELA;
        rel_sec.sh_flags = elf::SectionFlags(0);
        rel_sec.sh_info_section = Some(text_id);
        rel_sec.sh_link_section = Some(symtab_id);
        rel_sec.sh_addralign = 4;
        rel_sec.data = object::build::elf::SectionData::Relocation(vec![
            object::build::elf::Relocation {
                r_offset: 0,
                symbol: Some(s1_id),
                r_type: elf::R_RISCV_PCREL_HI20,
                r_addend: 0,
            },
            object::build::elf::Relocation {
                r_offset: 4,
                symbol: Some(s2_id),
                r_type: elf::R_RISCV_PCREL_HI20,
                r_addend: 0,
            },
        ]);

        let mut buf = Vec::new();
        builder.write(&mut buf).unwrap();
        fs::write(&test_o, buf).unwrap();

        run_globalize(test_o.to_str().unwrap()).unwrap();

        let updated = fs::read(&test_o).unwrap();
        let parsed = object::File::parse(&*updated).unwrap();
        let names: Vec<String> = parsed
            .symbols()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .filter(|n| n.starts_with("__sseocb_s_common_c_") && n.ends_with("_helper"))
            .collect();

        assert_eq!(names.len(), 2);
        assert_ne!(names[0], names[1]);

        let _ = fs::remove_file(test_o);
    }

    #[test]
    fn test_globalize_ignores_non_address_taken_static() {
        let test_o = std::env::temp_dir().join("test_globalize_non_addr_taken.o");
        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, true);
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = object::build::elf::SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = object::build::elf::SectionData::Symbol;
        let symtab_id = symtab.id();

        let text = builder.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        text.sh_addralign = 4;
        text.data = object::build::elf::SectionData::Data((&[0x13, 0x00, 0x00, 0x00][..]).into());
        let text_id = text.id();

        let s = builder.symbols.add();
        s.name = (&b"internal_helper"[..]).into();
        s.set_st_info(elf::STB_LOCAL, elf::STT_FUNC);
        s.section = Some(text_id);
        let s_id = s.id();

        // Direct call relocation (R_RISCV_CALL_PLT) - NOT address taken!
        let rel_sec = builder.sections.add();
        rel_sec.name = (&b".rela.text"[..]).into();
        rel_sec.sh_type = elf::SHT_RELA;
        rel_sec.sh_flags = elf::SectionFlags(0);
        rel_sec.sh_info_section = Some(text_id);
        rel_sec.sh_link_section = Some(symtab_id);
        rel_sec.sh_addralign = 4;
        rel_sec.data =
            object::build::elf::SectionData::Relocation(vec![object::build::elf::Relocation {
                r_offset: 0,
                symbol: Some(s_id),
                r_type: elf::R_RISCV_CALL_PLT,
                r_addend: 0,
            }]);

        let mut buf = Vec::new();
        builder.write(&mut buf).unwrap();
        fs::write(&test_o, buf).unwrap();

        run_globalize(test_o.to_str().unwrap()).unwrap();

        let updated = fs::read(&test_o).unwrap();
        let parsed = object::File::parse(&*updated).unwrap();
        let sym = parsed
            .symbols()
            .find(|s| s.name() == Ok("internal_helper"))
            .expect("Symbol should retain original name");
        assert_eq!(sym.scope(), object::SymbolScope::Compilation); // Still local!

        let _ = fs::remove_file(test_o);
    }

    #[test]
    fn test_get_addressable_symbols_with_native() {
        let guest_elf = build_test_elf(None, &[(b"guest_func", true)], &[], &[]);
        let native_elf = build_test_elf(None, &[], &[b"guest_func", b"unrelated_func"], &[]);

        let parsed_guest = object::File::parse(&*guest_elf).unwrap();
        let parsed_native = object::File::parse(&*native_elf).unwrap();

        let addressable =
            get_addressable_symbols(&parsed_guest, Some(&parsed_native), None).unwrap();
        assert!(addressable.contains_key("guest_func"));
        assert!(!addressable.contains_key("unrelated_func"));
    }

    #[test]
    fn test_get_addressable_symbols_with_live_sections() {
        let guest_elf = build_test_elf(
            None,
            &[(b"guest_func", true), (b"dead_func", true)],
            &[],
            &[],
        );
        let native_elf = build_test_elf(None, &[], &[b"guest_func", b"dead_func"], &[]);

        let parsed_guest = object::File::parse(&*guest_elf).unwrap();
        let parsed_native = object::File::parse(&*native_elf).unwrap();

        let mut live = HashSet::new();
        live.insert(".text".to_string());

        let addressable =
            get_addressable_symbols(&parsed_guest, Some(&parsed_native), Some(&live)).unwrap();
        // Since build_test_elf puts all funcs in .text, both are in .text
        assert!(addressable.contains_key("guest_func"));

        let empty_live = HashSet::new();
        let addressable_none =
            get_addressable_symbols(&parsed_guest, Some(&parsed_native), Some(&empty_live))
                .unwrap();
        assert!(addressable_none.is_empty());
    }

    #[test]
    fn test_get_addressable_symbols_rejects_object_in_text() {
        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, true);
        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = object::build::elf::SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = object::build::elf::SectionData::Symbol;
        let _symtab_id = symtab.id();

        let text = builder.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        text.sh_addralign = 4;
        text.data = object::build::elf::SectionData::Data((&[0x13, 0x00, 0x00, 0x00][..]).into());
        let text_id = text.id();

        // Add a function in .text
        let s_func = builder.symbols.add();
        s_func.name = (&b"my_func"[..]).into();
        s_func.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        s_func.section = Some(text_id);

        // Add an object in .text
        let s_obj = builder.symbols.add();
        s_obj.name = (&b"bad_array"[..]).into();
        s_obj.set_st_info(elf::STB_GLOBAL, elf::STT_OBJECT);
        s_obj.section = Some(text_id);

        let mut buf = Vec::new();
        builder.write(&mut buf).unwrap();

        let parsed = object::File::parse(&*buf).unwrap();
        let err = get_addressable_symbols(&parsed, None, None).unwrap_err();
        assert!(err.to_string().contains("bad_array"));
        assert!(err.to_string().contains(".text"));
    }

    #[test]
    fn test_get_addressable_symbols_allows_object_in_rodata() {
        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, true);
        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = object::build::elf::SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = object::build::elf::SectionData::Symbol;
        let _symtab_id = symtab.id();

        let rodata = builder.sections.add();
        rodata.name = (&b".rodata"[..]).into();
        rodata.sh_type = elf::SHT_PROGBITS;
        rodata.sh_flags = elf::SHF_ALLOC;
        rodata.sh_addralign = 4;
        rodata.data = object::build::elf::SectionData::Data((&[0x42, 0x00, 0x00, 0x00][..]).into());
        let rodata_id = rodata.id();

        // Add an object in .rodata
        let s_obj = builder.symbols.add();
        s_obj.name = (&b"good_array"[..]).into();
        s_obj.set_st_info(elf::STB_GLOBAL, elf::STT_OBJECT);
        s_obj.section = Some(rodata_id);

        let mut buf = Vec::new();
        builder.write(&mut buf).unwrap();

        let parsed = object::File::parse(&*buf).unwrap();
        assert!(get_addressable_symbols(&parsed, None, None).is_ok());
    }

    #[test]
    fn test_get_addressable_symbols_allows_non_executable_section_named_text() {
        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, true);
        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = object::build::elf::SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = object::build::elf::SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = object::build::elf::SectionData::Symbol;
        let _symtab_id = symtab.id();

        // Section is named .text, but lacks SHF_EXECINSTR (only SHF_ALLOC)
        let text = builder.sections.add();
        text.name = (&b".text"[..]).into();
        text.sh_type = elf::SHT_PROGBITS;
        text.sh_flags = elf::SHF_ALLOC;
        text.sh_addralign = 4;
        text.data = object::build::elf::SectionData::Data((&[0x42, 0x00, 0x00, 0x00][..]).into());
        let text_id = text.id();

        // Add an object in this non-executable .text section
        let s_obj = builder.symbols.add();
        s_obj.name = (&b"data_in_non_exec_text"[..]).into();
        s_obj.set_st_info(elf::STB_GLOBAL, elf::STT_OBJECT);
        s_obj.section = Some(text_id);

        let mut buf = Vec::new();
        builder.write(&mut buf).unwrap();

        let parsed = object::File::parse(&*buf).unwrap();
        // Since it is not executable (SectionKind is not Text), it will not be collected into vP,
        // and get_addressable_symbols should succeed without error.
        assert!(get_addressable_symbols(&parsed, None, None).is_ok());
    }

    #[test]
    fn test_post_ignores_undefined_symbols() {
        let elf_bytes = build_test_elf(None, &[(b"my_func", true)], &[b"my_func"], &[]);
        let parsed = object::File::parse(&*elf_bytes).unwrap();

        let mut symbol_map = HashMap::new();
        for sym in parsed.symbols() {
            if !sym.is_undefined()
                && let Ok(name) = sym.name()
            {
                symbol_map.insert(name.to_string(), sym.address());
            }
        }

        assert!(symbol_map.contains_key("my_func"));
        assert_eq!(symbol_map.get("my_func"), Some(&0));
    }

    #[test]
    fn test_promote_rv32ic_and_rv32ec() {
        let test_in = std::env::temp_dir().join("test_promote_in.o");
        let test_out = std::env::temp_dir().join("test_promote_out.o");

        let elf_bytes = build_test_elf(Some(b"test.c"), &[(b"foo", true)], &[], &[]);
        fs::write(&test_in, elf_bytes).unwrap();

        // Promote to rv32ic
        run_promote(
            test_in.to_str().unwrap(),
            test_out.to_str().unwrap(),
            Some("rv32ic"),
        )
        .unwrap();
        let out_bytes = fs::read(&test_out).unwrap();
        let flags = u32::from_le_bytes(out_bytes[36..40].try_into().unwrap());
        assert_eq!(flags & elf::EF_RISCV_RVE.0, 0);
        assert_ne!(flags & elf::EF_RISCV_RVC.0, 0);

        // Promote to rv32ec
        run_promote(
            test_in.to_str().unwrap(),
            test_out.to_str().unwrap(),
            Some("rv32ec"),
        )
        .unwrap();
        let out_bytes = fs::read(&test_out).unwrap();
        let flags = u32::from_le_bytes(out_bytes[36..40].try_into().unwrap());
        assert_ne!(flags & elf::EF_RISCV_RVE.0, 0);
        assert_ne!(flags & elf::EF_RISCV_RVC.0, 0);

        let _ = fs::remove_file(test_in);
        let _ = fs::remove_file(test_out);
    }

    #[test]
    fn test_collect_sections_for_vp_with_profile() {
        use object::build::elf::SectionData;

        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, false);
        builder.header.e_type = elf::ET_REL;
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        for name in [
            &b".text"[..],
            &b".text.cold"[..],
            &b".text.hot"[..],
            &b".text.medium"[..],
        ] {
            let s = builder.sections.add();
            s.name = name.into();
            s.sh_type = elf::SHT_PROGBITS;
            s.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
            s.sh_addralign = 4;
            s.data = SectionData::Data((&[0x13, 0x00, 0x00, 0x00][..]).into());
        }

        let mut elf_bytes = Vec::new();
        builder.write(&mut elf_bytes).unwrap();
        let elf_file = object::File::parse(&*elf_bytes).unwrap();

        let temp_dir = std::env::temp_dir().join("test_vp_profile");
        fs::create_dir_all(&temp_dir).unwrap();
        let profile_path = temp_dir.join("profile.txt");
        fs::write(
            &profile_path,
            ".text.hot 5000\n.text.medium 1000\n.text.nonexistent 500\n",
        )
        .unwrap();

        // 1. With profile
        collect_sections_for_vp(
            &elf_file,
            &temp_dir,
            0xfff00000,
            0x100000,
            "_start",
            Some(&profile_path),
            &[],
            None,
        )
        .unwrap();

        let ld_content = fs::read_to_string(temp_dir.join("virtual.ld")).unwrap();
        let keeps: Vec<&str> = ld_content
            .lines()
            .filter_map(|l| {
                let trimmed = l.trim();
                if trimmed.starts_with("KEEP(*(") && trimmed.ends_with("))") {
                    Some(&trimmed[7..trimmed.len() - 2])
                } else {
                    None
                }
            })
            .collect();

        // Profile specified .text.hot then .text.medium.
        // Remaining in original order: .text, .text.cold.
        assert_eq!(
            keeps,
            vec![".text.hot", ".text.medium", ".text", ".text.cold"]
        );

        // 2. Without profile
        collect_sections_for_vp(
            &elf_file,
            &temp_dir,
            0xfff00000,
            0x100000,
            "_start",
            None,
            &[],
            None,
        )
        .unwrap();
        let ld_content_no_prof = fs::read_to_string(temp_dir.join("virtual.ld")).unwrap();
        let keeps_no_prof: Vec<&str> = ld_content_no_prof
            .lines()
            .filter_map(|l| {
                let trimmed = l.trim();
                if trimmed.starts_with("KEEP(*(") && trimmed.ends_with("))") {
                    Some(&trimmed[7..trimmed.len() - 2])
                } else {
                    None
                }
            })
            .collect();
        assert_eq!(
            keeps_no_prof,
            vec![".text", ".text.cold", ".text.hot", ".text.medium"]
        );

        let _ = fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_collect_sections_for_vp_with_include_sections() {
        use object::build::elf::SectionData;

        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, false);
        builder.header.e_type = elf::ET_REL;
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        for (name, is_text) in [
            (&b".text"[..], true),
            (&b".rodata"[..], false),
            (&b".rodata.str1.1"[..], false),
            (&b".srodata.foo"[..], false),
            (&b".data"[..], false),
        ] {
            let s = builder.sections.add();
            s.name = name.into();
            s.sh_type = elf::SHT_PROGBITS;
            s.sh_flags = if is_text {
                elf::SHF_ALLOC | elf::SHF_EXECINSTR
            } else {
                elf::SHF_ALLOC
            };
            s.sh_addralign = 4;
            s.data = SectionData::Data((&[0x13, 0x00, 0x00, 0x00][..]).into());
        }

        let mut elf_bytes = Vec::new();
        builder.write(&mut elf_bytes).unwrap();
        let elf_file = object::File::parse(&*elf_bytes).unwrap();

        let temp_dir = std::env::temp_dir().join("test_vp_include_sections");
        fs::create_dir_all(&temp_dir).unwrap();

        // 1. Exact matching (.rodata) and wildcard (.rodata.*)
        let includes = vec![".rodata".to_string(), ".rodata.*".to_string()];
        collect_sections_for_vp(
            &elf_file, &temp_dir, 0xfff00000, 0x100000, "_start", None, &includes, None,
        )
        .unwrap();

        let ld_content = fs::read_to_string(temp_dir.join("virtual.ld")).unwrap();
        let keeps: Vec<&str> = ld_content
            .lines()
            .filter_map(|l| {
                let trimmed = l.trim();
                if trimmed.starts_with("KEEP(*(") && trimmed.ends_with("))") {
                    Some(&trimmed[7..trimmed.len() - 2])
                } else {
                    None
                }
            })
            .collect();

        assert_eq!(keeps, vec![".text", ".rodata", ".rodata.str1.1"]);

        // 2. Exact matching only (.rodata) - .rodata.str1.1 must NOT match without a star!
        let includes_exact = vec![".rodata".to_string(), ".srodata.*".to_string()];
        collect_sections_for_vp(
            &elf_file,
            &temp_dir,
            0xfff00000,
            0x100000,
            "_start",
            None,
            &includes_exact,
            None,
        )
        .unwrap();

        let ld_content_exact = fs::read_to_string(temp_dir.join("virtual.ld")).unwrap();
        let keeps_exact: Vec<&str> = ld_content_exact
            .lines()
            .filter_map(|l| {
                let trimmed = l.trim();
                if trimmed.starts_with("KEEP(*(") && trimmed.ends_with("))") {
                    Some(&trimmed[7..trimmed.len() - 2])
                } else {
                    None
                }
            })
            .collect();

        assert_eq!(keeps_exact, vec![".text", ".rodata", ".srodata.foo"]);

        let _ = fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_collect_sections_for_vp_with_live_sections() {
        use object::build::elf::SectionData;

        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, false);
        builder.header.e_type = elf::ET_REL;
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        for (name, is_text) in [
            (&b".text.live1"[..], true),
            (&b".text.dead"[..], true),
            (&b".text.live2"[..], true),
            (&b".rodata.str"[..], false),
        ] {
            let s = builder.sections.add();
            s.name = name.into();
            s.sh_type = elf::SHT_PROGBITS;
            s.sh_flags = if is_text {
                elf::SHF_ALLOC | elf::SHF_EXECINSTR
            } else {
                elf::SHF_ALLOC
            };
            s.sh_addralign = 4;
            s.data = SectionData::Data((&[0x13, 0x00, 0x00, 0x00][..]).into());
        }

        let mut elf_bytes = Vec::new();
        builder.write(&mut elf_bytes).unwrap();
        let elf_file = object::File::parse(&*elf_bytes).unwrap();

        let temp_dir = std::env::temp_dir().join("test_vp_live_sections");
        fs::create_dir_all(&temp_dir).unwrap();

        let mut live = HashSet::new();
        live.insert(".text.live1".to_string());
        live.insert(".text.live2".to_string());

        let includes = vec![".rodata.*".to_string()];
        collect_sections_for_vp(
            &elf_file,
            &temp_dir,
            0xfff00000,
            0x100000,
            "_start",
            None,
            &includes,
            Some(&live),
        )
        .unwrap();

        let ld_content = fs::read_to_string(temp_dir.join("virtual.ld")).unwrap();
        let keeps: Vec<&str> = ld_content
            .lines()
            .filter_map(|l| {
                let trimmed = l.trim();
                if trimmed.starts_with("KEEP(*(") && trimmed.ends_with("))") {
                    Some(&trimmed[7..trimmed.len() - 2])
                } else {
                    None
                }
            })
            .collect();

        // .text.dead must be excluded, live sections and included rodata must be present
        assert_eq!(keeps, vec![".text.live1", ".text.live2", ".rodata.str"]);
        assert!(ld_content.contains("*guest-promoted.o(.text .text.*)"));

        let _ = fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_split_routing_and_promotion() {
        use object::build::elf::SectionData;

        let temp_dir = std::env::temp_dir().join(format!("test_split_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);

        let guest_o_path = temp_dir.join("guest.o");
        let split_json_path = temp_dir.join("split.json");
        let out_guest_path = temp_dir.join("guest-split.o");
        let out_native_path = temp_dir.join("guest-native-split.o");

        // Build guest.o with Builder
        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, false);
        builder.header.e_type = elf::ET_REL;
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = SectionData::Symbol;
        let symtab_id = symtab.id();

        let file_sym = builder.symbols.add();
        file_sym.name = (&b"test_unit.c"[..]).into();
        file_sym.set_st_info(elf::STB_LOCAL, elf::STT_FILE);
        file_sym.st_shndx = elf::SHN_ABS;

        // .text._start (entry)
        let sec_start = builder.sections.add();
        sec_start.name = (&b".text._start"[..]).into();
        sec_start.sh_type = elf::SHT_PROGBITS;
        sec_start.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_start.sh_addralign = 4;
        sec_start.data = SectionData::Data((&[0x13, 0, 0, 0][..]).into());
        let sec_start_id = sec_start.id();

        let sym_start = builder.symbols.add();
        sym_start.name = (&b"_start"[..]).into();
        sym_start.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        sym_start.section = Some(sec_start_id);

        // .text.guest_func
        let sec_guest = builder.sections.add();
        sec_guest.name = (&b".text.guest_func"[..]).into();
        sec_guest.sh_type = elf::SHT_PROGBITS;
        sec_guest.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_guest.sh_addralign = 4;
        sec_guest.data = SectionData::Data((&[0x13, 0, 0, 0][..]).into());
        let sec_guest_id = sec_guest.id();

        let sym_guest = builder.symbols.add();
        sym_guest.name = (&b"guest_func"[..]).into();
        sym_guest.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        sym_guest.section = Some(sec_guest_id);

        // .rodata.str (local string, non-exec alloc section)
        let sec_rodata = builder.sections.add();
        sec_rodata.name = (&b".rodata.str"[..]).into();
        sec_rodata.sh_type = elf::SHT_PROGBITS;
        sec_rodata.sh_flags = elf::SHF_ALLOC;
        sec_rodata.sh_addralign = 4;
        sec_rodata.data = SectionData::Data((&b"hello\0"[..]).into());
        let sec_rodata_id = sec_rodata.id();

        let sym_local_str = builder.symbols.add();
        sym_local_str.name = (&b".L.str"[..]).into();
        sym_local_str.set_st_info(elf::STB_LOCAL, elf::STT_OBJECT);
        sym_local_str.section = Some(sec_rodata_id);
        sym_local_str.st_size = 6;
        let sym_local_str_id = sym_local_str.id();

        // .text.native_func
        let sec_native = builder.sections.add();
        sec_native.name = (&b".text.native_func"[..]).into();
        sec_native.sh_type = elf::SHT_PROGBITS;
        sec_native.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_native.sh_addralign = 4;
        sec_native.data = SectionData::Data((&[0x13, 0, 0, 0][..]).into());
        let sec_native_id = sec_native.id();

        let sym_native = builder.symbols.add();
        sym_native.name = (&b"native_func"[..]).into();
        sym_native.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        sym_native.section = Some(sec_native_id);

        // Relocation in native_func referencing local .L.str in .rodata.str
        let rel_sec = builder.sections.add();
        rel_sec.name = (&b".rela.text.native_func"[..]).into();
        rel_sec.sh_type = elf::SHT_RELA;
        rel_sec.sh_flags = elf::SHF_INFO_LINK;
        rel_sec.sh_info_section = Some(sec_native_id);
        rel_sec.sh_link_section = Some(symtab_id);
        rel_sec.sh_addralign = 4;
        rel_sec.data = SectionData::Relocation(vec![object::build::elf::Relocation {
            r_offset: 0,
            symbol: Some(sym_local_str_id),
            r_type: elf::R_RISCV_HI20,
            r_addend: 0,
        }]);

        let mut guest_bytes = Vec::new();
        builder.write(&mut guest_bytes).unwrap();
        fs::write(&guest_o_path, guest_bytes).unwrap();

        // split.json
        // Intentionally mark .text._start as "native" to test that it is forced to "guest"
        let split_json = r#"{
            ".text._start": "native",
            ".text.guest_func": "guest",
            ".text.native_func": "native"
        }"#;
        fs::write(&split_json_path, split_json).unwrap();

        // Run split
        let args = vec![
            guest_o_path.to_str().unwrap().to_string(),
            "--split".to_string(),
            split_json_path.to_str().unwrap().to_string(),
            "--out-guest".to_string(),
            out_guest_path.to_str().unwrap().to_string(),
            "--out-native".to_string(),
            out_native_path.to_str().unwrap().to_string(),
            "--entry".to_string(),
            "_start".to_string(),
        ];
        run_split(&args).unwrap();

        // Verify guest-split.o
        let out_guest_bytes = fs::read(&out_guest_path).unwrap();
        let elf_guest = object::File::parse(out_guest_bytes.as_slice()).unwrap();

        let guest_sec_names: Vec<String> = elf_guest
            .sections()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .collect();

        // .text._start forced to guest, .text.guest_func in guest, .rodata.str in guest
        assert!(guest_sec_names.contains(&".text._start".to_string()));
        assert!(guest_sec_names.contains(&".text.guest_func".to_string()));
        assert!(guest_sec_names.contains(&".rodata.str".to_string()));
        assert!(!guest_sec_names.contains(&".text.native_func".to_string()));

        // Check promoted symbol in guest-split.o
        let promoted_sym = elf_guest
            .symbols()
            .find(|s| s.name().unwrap_or("").starts_with("__sseocb_s_"))
            .expect("Promoted symbol not found in guest-split.o");
        assert!(promoted_sym.is_global());

        // Verify guest-native-split.o
        let out_native_bytes = fs::read(&out_native_path).unwrap();
        let elf_native = object::File::parse(out_native_bytes.as_slice()).unwrap();

        let native_sec_names: Vec<String> = elf_native
            .sections()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .collect();

        assert!(native_sec_names.contains(&".text.native_func".to_string()));
        assert!(!native_sec_names.contains(&".text._start".to_string()));
        assert!(!native_sec_names.contains(&".text.guest_func".to_string()));
        assert!(!native_sec_names.contains(&".rodata.str".to_string()));

        // In native-split.o, the promoted symbol should exist as UNDEFINED and GLOBAL
        let undef_promoted = elf_native
            .symbols()
            .find(|s| s.name().unwrap_or("").starts_with("__sseocb_s_"))
            .expect("Promoted undef symbol not found in guest-native-split.o");
        assert!(undef_promoted.is_undefined());
        assert!(undef_promoted.is_global());
        assert_eq!(promoted_sym.name().unwrap(), undef_promoted.name().unwrap());

        let _ = fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_split_dual_inputs() {
        use object::build::elf::SectionData;

        let temp_dir = std::env::temp_dir().join(format!("test_split_dual_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);

        let guest_o_path = temp_dir.join("guest.o");
        let native_o_path = temp_dir.join("guest-native.o");
        let split_json_path = temp_dir.join("split.json");
        let out_guest_path = temp_dir.join("guest-split.o");
        let out_native_path = temp_dir.join("guest-native-split.o");

        // 1. Build guest.o: defines _start, guest_calc, and .rodata
        let mut b_guest = object::build::elf::Builder::new(object::Endianness::Little, false);
        b_guest.header.e_type = elf::ET_REL;
        b_guest.header.e_machine = elf::EM_RISCV;

        let shstrtab1 = b_guest.sections.add();
        shstrtab1.name = (&b".shstrtab"[..]).into();
        shstrtab1.sh_type = elf::SHT_STRTAB;
        shstrtab1.data = SectionData::SectionString;

        let strtab1 = b_guest.sections.add();
        strtab1.name = (&b".strtab"[..]).into();
        strtab1.sh_type = elf::SHT_STRTAB;
        strtab1.data = SectionData::String;
        let strtab1_id = strtab1.id();

        let symtab1 = b_guest.sections.add();
        symtab1.name = (&b".symtab"[..]).into();
        symtab1.sh_type = elf::SHT_SYMTAB;
        symtab1.sh_link_section = Some(strtab1_id);
        symtab1.data = SectionData::Symbol;

        let sec_start = b_guest.sections.add();
        sec_start.name = (&b".text._start"[..]).into();
        sec_start.sh_type = elf::SHT_PROGBITS;
        sec_start.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_start.sh_addralign = 4;
        sec_start.data = SectionData::Data((&[0x13, 0, 0, 0][..]).into());
        let sec_start_id = sec_start.id();

        let sym_start = b_guest.symbols.add();
        sym_start.name = (&b"_start"[..]).into();
        sym_start.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        sym_start.section = Some(sec_start_id);

        let sec_calc = b_guest.sections.add();
        sec_calc.name = (&b".text.guest_calc"[..]).into();
        sec_calc.sh_type = elf::SHT_PROGBITS;
        sec_calc.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_calc.sh_addralign = 4;
        sec_calc.data = SectionData::Data((&[0x13, 0, 0, 0][..]).into());
        let sec_calc_id = sec_calc.id();

        let sym_calc = b_guest.symbols.add();
        sym_calc.name = (&b"guest_calc"[..]).into();
        sym_calc.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        sym_calc.section = Some(sec_calc_id);

        let mut guest_bytes = Vec::new();
        b_guest.write(&mut guest_bytes).unwrap();
        fs::write(&guest_o_path, guest_bytes).unwrap();

        // 2. Build guest-native.o: defines helper_native
        let mut b_native = object::build::elf::Builder::new(object::Endianness::Little, false);
        b_native.header.e_type = elf::ET_REL;
        b_native.header.e_machine = elf::EM_RISCV;

        let shstrtab2 = b_native.sections.add();
        shstrtab2.name = (&b".shstrtab"[..]).into();
        shstrtab2.sh_type = elf::SHT_STRTAB;
        shstrtab2.data = SectionData::SectionString;

        let strtab2 = b_native.sections.add();
        strtab2.name = (&b".strtab"[..]).into();
        strtab2.sh_type = elf::SHT_STRTAB;
        strtab2.data = SectionData::String;
        let strtab2_id = strtab2.id();

        let symtab2 = b_native.sections.add();
        symtab2.name = (&b".symtab"[..]).into();
        symtab2.sh_type = elf::SHT_SYMTAB;
        symtab2.sh_link_section = Some(strtab2_id);
        symtab2.data = SectionData::Symbol;

        let sec_hlp = b_native.sections.add();
        sec_hlp.name = (&b".text.helper_native"[..]).into();
        sec_hlp.sh_type = elf::SHT_PROGBITS;
        sec_hlp.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_hlp.sh_addralign = 4;
        sec_hlp.data = SectionData::Data((&[0x13, 0, 0, 0][..]).into());
        let sec_hlp_id = sec_hlp.id();

        let sym_hlp = b_native.symbols.add();
        sym_hlp.name = (&b"helper_native"[..]).into();
        sym_hlp.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
        sym_hlp.section = Some(sec_hlp_id);

        let mut native_bytes = Vec::new();
        b_native.write(&mut native_bytes).unwrap();
        fs::write(&native_o_path, native_bytes).unwrap();

        // 3. split.json: route helper_native to native, guest_calc to guest
        let split_json = r#"{
            ".text.guest_calc": "guest",
            ".text.helper_native": "native"
        }"#;
        fs::write(&split_json_path, split_json).unwrap();

        let args = vec![
            guest_o_path.to_str().unwrap().to_string(),
            "--native".to_string(),
            native_o_path.to_str().unwrap().to_string(),
            "--split".to_string(),
            split_json_path.to_str().unwrap().to_string(),
            "--out-guest".to_string(),
            out_guest_path.to_str().unwrap().to_string(),
            "--out-native".to_string(),
            out_native_path.to_str().unwrap().to_string(),
            "--entry".to_string(),
            "_start".to_string(),
        ];
        run_split(&args).unwrap();

        // Verify guest-split.o contains _start and guest_calc, not helper_native
        let out_g_bytes = fs::read(&out_guest_path).unwrap();
        let elf_g = object::File::parse(out_g_bytes.as_slice()).unwrap();
        let g_names: Vec<String> = elf_g
            .sections()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .collect();
        assert!(g_names.contains(&".text._start".to_string()));
        assert!(g_names.contains(&".text.guest_calc".to_string()));
        assert!(!g_names.contains(&".text.helper_native".to_string()));

        // Verify guest-native-split.o contains helper_native, not _start or guest_calc
        let out_n_bytes = fs::read(&out_native_path).unwrap();
        let elf_n = object::File::parse(out_n_bytes.as_slice()).unwrap();
        let n_names: Vec<String> = elf_n
            .sections()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .collect();
        assert!(n_names.contains(&".text.helper_native".to_string()));
        assert!(!n_names.contains(&".text._start".to_string()));
        assert!(!n_names.contains(&".text.guest_calc".to_string()));

        let _ = fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_transcode() {
        use object::build::elf::SectionData;

        let temp_dir = std::env::temp_dir().join(format!("test_transcode_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);
        let elf_path = temp_dir.join("test_transcode.o");

        let mut b = object::build::elf::Builder::new(object::Endianness::Little, false);
        b.header.e_type = elf::ET_REL;
        b.header.e_machine = elf::EM_RISCV;

        let shstrtab = b.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        let strtab = b.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = SectionData::String;
        let strtab_id = strtab.id();

        let symtab = b.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = SectionData::Symbol;

        // Build executable section .__sseocb_g.vP at 0xfff00000
        let sec_vp = b.sections.add();
        sec_vp.name = (&b".__sseocb_g.vP"[..]).into();
        sec_vp.sh_type = elf::SHT_PROGBITS;
        sec_vp.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
        sec_vp.sh_addr = 0xfff0_0000;
        sec_vp.sh_addralign = 4;

        let mut sec_bytes = vec![0u8; 0x140]; // 0x100 text + 0x40 rodata

        // Offset 0: JAL x1, +0x20
        // Target: 0xfff00020
        let orig_jal = rv32_isa::Instruction::jal { rd: 1, imm: 0x20 }.encode();
        sec_bytes[0..4].copy_from_slice(&orig_jal.to_le_bytes());

        // Offset 4: 2 compressed instructions (c.nop = 0x0001)
        sec_bytes[4..6].copy_from_slice(&0x0001u16.to_le_bytes());
        sec_bytes[6..8].copy_from_slice(&0x0001u16.to_le_bytes());

        // Offset 8: AUIPC x1, target = 0x0010_0054
        // Offset 12: JALR x1, x1
        let cur_pc = 0xfff0_0008u32;
        let target = 0x0010_0054u32;
        let offset = target.wrapping_sub(cur_pc);
        let hi20 = offset.wrapping_add(0x800) & !0xFFF;
        let lo12 = ((offset.wrapping_sub(hi20) as i32) << 20) >> 20;
        let orig_auipc = rv32_isa::Instruction::auipc {
            rd: 1,
            imm: hi20 as i32,
        }
        .encode();
        let orig_jalr = rv32_isa::Instruction::jalr {
            rd: 1,
            rs1: 1,
            imm: lo12,
        }
        .encode();
        sec_bytes[8..12].copy_from_slice(&orig_auipc.to_le_bytes());
        sec_bytes[12..16].copy_from_slice(&orig_jalr.to_le_bytes());

        // Offset 16: AUIPC x2 + Offset 20: ADDI x2 (standalone, not followed by JALR)
        let standalone_auipc = rv32_isa::Instruction::auipc { rd: 2, imm: 0x1000 }.encode();
        let standalone_addi = rv32_isa::Instruction::addi {
            rd: 2,
            rs1: 2,
            imm: 42,
        }
        .encode();
        sec_bytes[16..20].copy_from_slice(&standalone_auipc.to_le_bytes());
        sec_bytes[20..24].copy_from_slice(&standalone_addi.to_le_bytes());

        // Offset 0x100+ (rodata, beyond vptext_end): place bytes that look like JAL
        sec_bytes[0x100..0x104].copy_from_slice(&orig_jal.to_le_bytes());

        sec_vp.data = SectionData::Data(sec_bytes.into());
        let sec_vp_id = sec_vp.id();

        // Add symbols: __sseocb_g_vpbase, __sseocb_g_vptext_end, __sseocb_g_vpend
        let sym_base = b.symbols.add();
        sym_base.name = (&b"__sseocb_g_vpbase"[..]).into();
        sym_base.section = Some(sec_vp_id);
        sym_base.st_value = 0xfff0_0000;
        sym_base.set_st_info(elf::STB_GLOBAL, elf::STT_NOTYPE);

        let sym_text_end = b.symbols.add();
        sym_text_end.name = (&b"__sseocb_g_vptext_end"[..]).into();
        sym_text_end.section = Some(sec_vp_id);
        sym_text_end.st_value = 0xfff0_0100;
        sym_text_end.set_st_info(elf::STB_GLOBAL, elf::STT_NOTYPE);

        let sym_end = b.symbols.add();
        sym_end.name = (&b"__sseocb_g_vpend"[..]).into();
        sym_end.section = Some(sec_vp_id);
        sym_end.st_value = 0xfff0_0140;
        sym_end.set_st_info(elf::STB_GLOBAL, elf::STT_NOTYPE);

        let mut buf = Vec::new();
        b.write(&mut buf).unwrap();
        fs::write(&elf_path, buf).unwrap();

        // Run transcode
        run_transcode(elf_path.to_str().unwrap()).unwrap();

        let filtered_bytes = fs::read(&elf_path).unwrap();
        let filtered_elf = object::File::parse(filtered_bytes.as_slice()).unwrap();
        let sec = filtered_elf.section_by_name(".__sseocb_g.vP").unwrap();
        let data = sec.data().unwrap();

        // 1. Check JAL at offset 0:
        // target_pc = 0xfff00020, vp_offset = 0x20
        // imm20 = 0x20 >> 1 = 0x10
        let expected_jal = (encode_op(op::OP_JAL) as u32) | (1 << 8) | (0x10 << 12);
        let filtered_jal = u32::from_le_bytes(data[0..4].try_into().unwrap());
        assert_eq!(filtered_jal, expected_jal);

        // 2. Check compressed instructions at offset 4 and 6:
        // c.nop (0x0001) transcoded to C_ADDI with rd=0, imm=0 -> 0x0000
        assert_eq!(u16::from_le_bytes(data[4..6].try_into().unwrap()), 0x0000);
        assert_eq!(u16::from_le_bytes(data[6..8].try_into().unwrap()), 0x0000);

        // 3. Check AUIPC + JALR at offset 8 and 12:
        // Transcoded into 8-byte instruction!
        // Word 0: encode_op(OP_AUIPC_JALR) | (1 << 8) | (1 << 12)
        // Word 1: target_pc = 0x0010_0054
        let expected_word0 = (encode_op(op::OP_AUIPC_JALR) as u32) | (1 << 8) | (1 << 12);
        let filtered_w0 = u32::from_le_bytes(data[8..12].try_into().unwrap());
        let filtered_w1 = u32::from_le_bytes(data[12..16].try_into().unwrap());
        assert_eq!(filtered_w0, expected_word0);
        assert_eq!(filtered_w1, 0x0010_0054);

        // 4. Check standalone AUIPC + ADDI at offset 16 and 20:
        let expected_auipc =
            (encode_op(op::OP_AUIPC) as u32) | (2 << 8) | (((0x1000 >> 12) & 0xFFFFF) << 12);
        let expected_addi =
            (encode_op(op::OP_ADDI) as u32) | (2 << 8) | (2 << 12) | ((42 & 0xFFF) << 20);
        let check_standalone_auipc = u32::from_le_bytes(data[16..20].try_into().unwrap());
        let check_standalone_addi = u32::from_le_bytes(data[20..24].try_into().unwrap());
        assert_eq!(check_standalone_auipc, expected_auipc);
        assert_eq!(check_standalone_addi, expected_addi);

        // 5. Check rodata at offset 0x100 (beyond vptext_end): untouched!
        let check_rodata = u32::from_le_bytes(data[0x100..0x104].try_into().unwrap());
        assert_eq!(check_rodata, orig_jal);

        let _ = fs::remove_dir_all(temp_dir);
    }

    #[test]
    fn test_split_enforces_outlined_and_tail_call_invariants() {
        use object::build::elf::SectionData;

        let temp_dir =
            std::env::temp_dir().join(format!("test_split_invariants_{}", std::process::id()));
        let _ = fs::create_dir_all(&temp_dir);

        let guest_o_path = temp_dir.join("guest.o");
        let split_json_path = temp_dir.join("split.json");
        let out_guest_path = temp_dir.join("guest-split.o");
        let out_native_path = temp_dir.join("guest-native-split.o");

        let mut builder = object::build::elf::Builder::new(object::Endianness::Little, false);
        builder.header.e_type = elf::ET_REL;
        builder.header.e_machine = elf::EM_RISCV;

        let shstrtab = builder.sections.add();
        shstrtab.name = (&b".shstrtab"[..]).into();
        shstrtab.sh_type = elf::SHT_STRTAB;
        shstrtab.data = SectionData::SectionString;

        let strtab = builder.sections.add();
        strtab.name = (&b".strtab"[..]).into();
        strtab.sh_type = elf::SHT_STRTAB;
        strtab.data = SectionData::String;
        let strtab_id = strtab.id();

        let symtab = builder.sections.add();
        symtab.name = (&b".symtab"[..]).into();
        symtab.sh_type = elf::SHT_SYMTAB;
        symtab.sh_link_section = Some(strtab_id);
        symtab.data = SectionData::Symbol;
        let symtab_id = symtab.id();

        let add_text_fn = |builder: &mut object::build::elf::Builder<'static>,
                           sec_name: &'static [u8],
                           sym_name: &'static [u8],
                           bytes: &'static [u8]| {
            let sec = builder.sections.add();
            sec.name = sec_name.into();
            sec.sh_type = elf::SHT_PROGBITS;
            sec.sh_flags = elf::SHF_ALLOC | elf::SHF_EXECINSTR;
            sec.sh_addralign = 4;
            sec.data = SectionData::Data(bytes.into());
            let sec_id = sec.id();

            let sym = builder.symbols.add();
            sym.name = sym_name.into();
            sym.set_st_info(elf::STB_GLOBAL, elf::STT_FUNC);
            sym.section = Some(sec_id);
            let sym_id = sym.id();
            (sec_id, sym_id)
        };

        // auipc t1, 0; jalr x0, 0(t1) -> tail-call (rd = 0)
        const TAIL_CALL_BYTES: &[u8] = &[0x17, 0x03, 0x00, 0x00, 0x67, 0x00, 0x03, 0x00];
        // auipc ra, 0; jalr ra, 0(ra) -> normal call (rd = 1)
        const NORMAL_CALL_BYTES: &[u8] = &[0x97, 0x00, 0x00, 0x00, 0xe7, 0x80, 0x00, 0x00];
        const NOP_BYTES: &[u8] = &[0x13, 0x00, 0x00, 0x00];

        let (_sec_start, _sym_start) =
            add_text_fn(&mut builder, b".text._start", b"_start", NOP_BYTES);
        let (_sec_guest, sym_guest) =
            add_text_fn(&mut builder, b".text.guest_fn", b"guest_fn", NOP_BYTES);
        let (_sec_outlined, sym_outlined) = add_text_fn(
            &mut builder,
            b".text.OUTLINED_FUNCTION_0",
            b"OUTLINED_FUNCTION_0",
            NOP_BYTES,
        );
        let (sec_native_tail, _sym_native_tail) = add_text_fn(
            &mut builder,
            b".text.native_tail",
            b"native_tail",
            TAIL_CALL_BYTES,
        );
        let (sec_native_calls_outlined, _sym_native_calls_outlined) = add_text_fn(
            &mut builder,
            b".text.native_calls_outlined",
            b"native_calls_outlined",
            NORMAL_CALL_BYTES,
        );
        let (sec_native_ok, _sym_native_ok) = add_text_fn(
            &mut builder,
            b".text.native_ok",
            b"native_ok",
            NORMAL_CALL_BYTES,
        );

        let add_call_reloc =
            |builder: &mut object::build::elf::Builder<'static>,
             rela_name: &'static [u8],
             target_sec: object::build::elf::SectionId,
             target_sym: object::build::elf::SymbolId| {
                let rel_sec = builder.sections.add();
                rel_sec.name = rela_name.into();
                rel_sec.sh_type = elf::SHT_RELA;
                rel_sec.sh_flags = elf::SHF_INFO_LINK;
                rel_sec.sh_info_section = Some(target_sec);
                rel_sec.sh_link_section = Some(symtab_id);
                rel_sec.sh_addralign = 4;
                rel_sec.data = SectionData::Relocation(vec![object::build::elf::Relocation {
                    r_offset: 0,
                    symbol: Some(target_sym),
                    r_type: elf::R_RISCV_CALL_PLT,
                    r_addend: 0,
                }]);
            };

        add_call_reloc(
            &mut builder,
            b".rela.text.native_tail",
            sec_native_tail,
            sym_guest,
        );
        add_call_reloc(
            &mut builder,
            b".rela.text.native_calls_outlined",
            sec_native_calls_outlined,
            sym_outlined,
        );
        add_call_reloc(
            &mut builder,
            b".rela.text.native_ok",
            sec_native_ok,
            sym_guest,
        );

        let mut guest_bytes = Vec::new();
        builder.write(&mut guest_bytes).unwrap();
        fs::write(&guest_o_path, guest_bytes).unwrap();

        let split_json = r#"{
            ".text._start": "guest",
            ".text.guest_fn": "guest",
            ".text.OUTLINED_FUNCTION_0": "guest",
            ".text.native_tail": "native",
            ".text.native_calls_outlined": "native",
            ".text.native_ok": "native"
        }"#;
        fs::write(&split_json_path, split_json).unwrap();

        let args = vec![
            guest_o_path.to_str().unwrap().to_string(),
            "--split".to_string(),
            split_json_path.to_str().unwrap().to_string(),
            "--out-guest".to_string(),
            out_guest_path.to_str().unwrap().to_string(),
            "--out-native".to_string(),
            out_native_path.to_str().unwrap().to_string(),
            "--entry".to_string(),
            "_start".to_string(),
        ];
        run_split(&args).unwrap();

        let out_guest_bytes = fs::read(&out_guest_path).unwrap();
        let elf_guest = object::File::parse(out_guest_bytes.as_slice()).unwrap();
        let guest_sec_names: Vec<String> = elf_guest
            .sections()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .collect();

        // Tail-call to guest and call to OUTLINED_FUNCTION_0 must be demoted to guest.
        assert!(guest_sec_names.contains(&".text.native_tail".to_string()));
        assert!(guest_sec_names.contains(&".text.native_calls_outlined".to_string()));
        assert!(!guest_sec_names.contains(&".text.native_ok".to_string()));

        let out_native_bytes = fs::read(&out_native_path).unwrap();
        let elf_native = object::File::parse(out_native_bytes.as_slice()).unwrap();
        let native_sec_names: Vec<String> = elf_native
            .sections()
            .filter_map(|s| s.name().ok().map(|n| n.to_string()))
            .collect();

        // Normal call (rd = 1) to a normal guest function remains native.
        assert!(native_sec_names.contains(&".text.native_ok".to_string()));
        assert!(!native_sec_names.contains(&".text.native_tail".to_string()));
        assert!(!native_sec_names.contains(&".text.native_calls_outlined".to_string()));

        let _ = fs::remove_dir_all(temp_dir);
    }
}

/// Differential verification of `tool transcode` against the decoder in `crates/int`.
///
/// For every legal RV32EC instruction, the original instruction (as parsed by `rv32_isa`)
/// is compared with what `crates/int` would decode from the transcoded bytes.
/// `int_decode16` / `int_decode32` mirror the decode stage of `crates/int/src/lib.rs`
/// and must be kept in sync with it.
#[cfg(test)]
mod transcode_verify {
    use super::*;
    use rv32_isa::Instruction as I;
    use rvc_transcode::{decode_op, is_compressed};

    const VPBASE: u32 = 0x4200_0000;

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Sem {
        R {
            op: u8,
            rd: usize,
            rs1: usize,
            rs2: usize,
        },
        I {
            op: u8,
            rd: usize,
            rs1: usize,
            imm: i32,
        },
        S {
            op: u8,
            rs1: usize,
            rs2: usize,
            imm: i32,
        },
        B {
            op: u8,
            rs1: usize,
            rs2: usize,
            off: i32,
        },
        U {
            op: u8,
            rd: usize,
            val: u32,
        },
        RelJump {
            link: usize,
            off: i32,
        },
        AbsJal {
            rd: usize,
            vp_off: u32,
        },
        Nop,
        Fence,
        Ebreak,
        Ecall,
        Unimp,
    }

    fn norm(s: Sem) -> Sem {
        match s {
            Sem::R { op, rd, rs1, rs2 }
                if matches!(op, op::OP_ADD | op::OP_XOR | op::OP_OR | op::OP_AND) && rs1 > rs2 =>
            {
                Sem::R {
                    op,
                    rd,
                    rs1: rs2,
                    rs2: rs1,
                }
            }
            Sem::B {
                op: op::OP_BEQ,
                rs1: 0,
                rs2: 0,
                off,
            } => Sem::RelJump { link: 0, off },
            Sem::B { op, rs1, rs2, off } if matches!(op, op::OP_BEQ | op::OP_BNE) && rs1 > rs2 => {
                Sem::B {
                    op,
                    rs1: rs2,
                    rs2: rs1,
                    off,
                }
            }
            Sem::I {
                op: op::OP_ADDI,
                rd: 0,
                rs1: 0,
                imm: 0,
            } => Sem::Nop,
            Sem::I { op, rd, rs1, imm }
                if matches!(op, op::OP_SLLI | op::OP_SRLI | op::OP_SRAI) =>
            {
                Sem::I {
                    op,
                    rd,
                    rs1,
                    imm: imm & 0x1F,
                }
            }
            s => s,
        }
    }

    /// Semantics of the original instruction.
    fn expected(i: I, compressed: bool, cur_pc: u32) -> Sem {
        let s = match i {
            I::lui { rd, imm } => Sem::U {
                op: op::OP_LUI,
                rd,
                val: imm as u32,
            },
            I::auipc { rd, imm } => Sem::U {
                op: op::OP_AUIPC,
                rd,
                val: imm as u32,
            },
            I::jal { rd, imm } if compressed => Sem::RelJump { link: rd, off: imm },
            I::jal { rd, imm } => Sem::AbsJal {
                rd,
                vp_off: cur_pc.wrapping_add_signed(imm).wrapping_sub(VPBASE),
            },
            I::jalr { rd, rs1, imm } => Sem::I {
                op: op::OP_JALR,
                rd,
                rs1,
                imm,
            },
            I::beq { rs1, rs2, imm } => Sem::B {
                op: op::OP_BEQ,
                rs1,
                rs2,
                off: imm,
            },
            I::bne { rs1, rs2, imm } => Sem::B {
                op: op::OP_BNE,
                rs1,
                rs2,
                off: imm,
            },
            I::blt { rs1, rs2, imm } => Sem::B {
                op: op::OP_BLT,
                rs1,
                rs2,
                off: imm,
            },
            I::bge { rs1, rs2, imm } => Sem::B {
                op: op::OP_BGE,
                rs1,
                rs2,
                off: imm,
            },
            I::bltu { rs1, rs2, imm } => Sem::B {
                op: op::OP_BLTU,
                rs1,
                rs2,
                off: imm,
            },
            I::bgeu { rs1, rs2, imm } => Sem::B {
                op: op::OP_BGEU,
                rs1,
                rs2,
                off: imm,
            },
            I::lb { rd, rs1, imm } => Sem::I {
                op: op::OP_LB,
                rd,
                rs1,
                imm,
            },
            I::lh { rd, rs1, imm } => Sem::I {
                op: op::OP_LH,
                rd,
                rs1,
                imm,
            },
            I::lw { rd, rs1, imm } => Sem::I {
                op: op::OP_LW,
                rd,
                rs1,
                imm,
            },
            I::lbu { rd, rs1, imm } => Sem::I {
                op: op::OP_LBU,
                rd,
                rs1,
                imm,
            },
            I::lhu { rd, rs1, imm } => Sem::I {
                op: op::OP_LHU,
                rd,
                rs1,
                imm,
            },
            I::sb { rs1, rs2, imm } => Sem::S {
                op: op::OP_SB,
                rs1,
                rs2,
                imm,
            },
            I::sh { rs1, rs2, imm } => Sem::S {
                op: op::OP_SH,
                rs1,
                rs2,
                imm,
            },
            I::sw { rs1, rs2, imm } => Sem::S {
                op: op::OP_SW,
                rs1,
                rs2,
                imm,
            },
            I::addi { rd, rs1, imm } => Sem::I {
                op: op::OP_ADDI,
                rd,
                rs1,
                imm,
            },
            I::slti { rd, rs1, imm } => Sem::I {
                op: op::OP_SLTI,
                rd,
                rs1,
                imm,
            },
            I::sltiu { rd, rs1, imm } => Sem::I {
                op: op::OP_SLTIU,
                rd,
                rs1,
                imm,
            },
            I::xori { rd, rs1, imm } => Sem::I {
                op: op::OP_XORI,
                rd,
                rs1,
                imm,
            },
            I::ori { rd, rs1, imm } => Sem::I {
                op: op::OP_ORI,
                rd,
                rs1,
                imm,
            },
            I::andi { rd, rs1, imm } => Sem::I {
                op: op::OP_ANDI,
                rd,
                rs1,
                imm,
            },
            I::slli { rd, rs1, shamt } => Sem::I {
                op: op::OP_SLLI,
                rd,
                rs1,
                imm: shamt as i32,
            },
            I::srli { rd, rs1, shamt } => Sem::I {
                op: op::OP_SRLI,
                rd,
                rs1,
                imm: shamt as i32,
            },
            I::srai { rd, rs1, shamt } => Sem::I {
                op: op::OP_SRAI,
                rd,
                rs1,
                imm: shamt as i32,
            },
            I::add { rd, rs1, rs2 } => Sem::R {
                op: op::OP_ADD,
                rd,
                rs1,
                rs2,
            },
            I::sub { rd, rs1, rs2 } => Sem::R {
                op: op::OP_SUB,
                rd,
                rs1,
                rs2,
            },
            I::sll { rd, rs1, rs2 } => Sem::R {
                op: op::OP_SLL,
                rd,
                rs1,
                rs2,
            },
            I::slt { rd, rs1, rs2 } => Sem::R {
                op: op::OP_SLT,
                rd,
                rs1,
                rs2,
            },
            I::sltu { rd, rs1, rs2 } => Sem::R {
                op: op::OP_SLTU,
                rd,
                rs1,
                rs2,
            },
            I::xor { rd, rs1, rs2 } => Sem::R {
                op: op::OP_XOR,
                rd,
                rs1,
                rs2,
            },
            I::srl { rd, rs1, rs2 } => Sem::R {
                op: op::OP_SRL,
                rd,
                rs1,
                rs2,
            },
            I::sra { rd, rs1, rs2 } => Sem::R {
                op: op::OP_SRA,
                rd,
                rs1,
                rs2,
            },
            I::or { rd, rs1, rs2 } => Sem::R {
                op: op::OP_OR,
                rd,
                rs1,
                rs2,
            },
            I::and { rd, rs1, rs2 } => Sem::R {
                op: op::OP_AND,
                rd,
                rs1,
                rs2,
            },
            I::fence => Sem::Fence,
            I::ecall => Sem::Ecall,
            I::ebreak => Sem::Ebreak,
            I::unimp => Sem::Unimp,
        };
        norm(s)
    }

    /// Semantics of the decoded tuple, exactly as the `match op` in `crates/int` interprets it.
    fn from_int(
        op: u8,
        r1: usize,
        r2: usize,
        r3: usize,
        imm12: i32,
        imm20: i32,
        link: Option<usize>,
    ) -> Sem {
        let s = match op {
            op::OP_LUI | op::OP_AUIPC => Sem::U {
                op,
                rd: r1,
                val: (imm20 << 12) as u32,
            },
            op::OP_JAL => Sem::AbsJal {
                rd: r1,
                vp_off: ((imm20 as u32) & 0xFFFFF) << 1,
            },
            op::OP_JALR => Sem::I {
                op,
                rd: r1,
                rs1: r2,
                imm: imm12,
            },
            op::OP_BEQ | op::OP_BNE | op::OP_BLT | op::OP_BGE | op::OP_BLTU | op::OP_BGEU => {
                if let Some(l) = link {
                    return Sem::RelJump {
                        link: l,
                        off: imm12 << 1,
                    };
                }
                Sem::B {
                    op,
                    rs1: r1,
                    rs2: r2,
                    off: imm12 << 1,
                }
            }
            op::OP_LB | op::OP_LH | op::OP_LW | op::OP_LBU | op::OP_LHU => Sem::I {
                op,
                rd: r1,
                rs1: r2,
                imm: imm12,
            },
            op::OP_SB | op::OP_SH | op::OP_SW => Sem::S {
                op,
                rs1: r1,
                rs2: r2,
                imm: imm12,
            },
            op::OP_ADDI
            | op::OP_SLTI
            | op::OP_SLTIU
            | op::OP_XORI
            | op::OP_ORI
            | op::OP_ANDI
            | op::OP_SLLI
            | op::OP_SRLI
            | op::OP_SRAI => Sem::I {
                op,
                rd: r1,
                rs1: r2,
                imm: imm12,
            },
            op::OP_ADD
            | op::OP_SUB
            | op::OP_SLL
            | op::OP_SLT
            | op::OP_SLTU
            | op::OP_XOR
            | op::OP_SRL
            | op::OP_SRA
            | op::OP_OR
            | op::OP_AND => Sem::R {
                op,
                rd: r1,
                rs1: r2,
                rs2: r3,
            },
            op::OP_NOP => Sem::Nop,
            op::OP_FENCE => Sem::Fence,
            op::OP_EBREAK => Sem::Ebreak,
            op::OP_ECALL => Sem::Ecall,
            op::OP_UNIMP => Sem::Unimp,
            _ => panic!("int has no handler for op {op}"),
        };
        norm(s)
    }

    /// Mirror of the compressed decode stage in `crates/int/src/lib.rs`.
    /// Returns `link = Some(rd)` for C.J / C.JAL (BEQ x0,x0 with optional link write).
    fn int_decode16(raw16: u16) -> Option<(u8, usize, usize, usize, i32, i32, Option<usize>)> {
        let c_op = (raw16 & 0x1F) as u8;
        let r4_1 = ((raw16 >> 5) & 0xF) as usize;
        let r4_2 = ((raw16 >> 9) & 0xF) as usize;
        let r3_1 = (((raw16 >> 5) & 0x7) + 8) as usize;
        let r3_2 = (((raw16 >> 8) & 0x7) + 8) as usize;
        let imm6 = (raw16 as i16 as i32) >> 10;
        let uimm6 = ((raw16 >> 10) & 0x3F) as i32;
        let imm8 = (raw16 as i16 as i32) >> 8;
        let uimm8 = ((raw16 >> 8) & 0xFF) as i32;
        let uimm5 = ((raw16 >> 11) & 0x1F) as i32;
        let imm11 = (raw16 as i16 as i32) >> 5;
        Some(match c_op {
            c_op::C_ADDI => (op::OP_ADDI, r4_1, r4_1, 0, imm6, 0, None),
            c_op::C_LI => (op::OP_ADDI, r4_1, 0, 0, imm6, 0, None),
            c_op::C_LUI => (op::OP_LUI, r4_1, 0, 0, 0, imm6, None),
            c_op::C_ADDI16SP => (op::OP_ADDI, 2, 2, 0, imm6 << 4, 0, None),
            c_op::C_ANDI => (op::OP_ANDI, r4_1, r4_1, 0, imm6, 0, None),
            c_op::C_SLLI => (op::OP_SLLI, r4_1, r4_1, 0, uimm6 & 0x1F, 0, None),
            c_op::C_SRLI => (op::OP_SRLI, r4_1, r4_1, 0, uimm6 & 0x1F, 0, None),
            c_op::C_SRAI => (op::OP_SRAI, r4_1, r4_1, 0, uimm6 & 0x1F, 0, None),
            c_op::C_LWSP => (op::OP_LW, r4_1, 2, 0, uimm6 << 2, 0, None),
            c_op::C_SWSP => (op::OP_SW, 2, r4_1, 0, uimm6 << 2, 0, None),
            c_op::C_MV => (op::OP_ADD, r4_1, 0, r4_2, 0, 0, None),
            c_op::C_ADD => (op::OP_ADD, r4_1, r4_1, r4_2, 0, 0, None),
            c_op::C_SUB => (op::OP_SUB, r4_1, r4_1, r4_2, 0, 0, None),
            c_op::C_XOR => (op::OP_XOR, r4_1, r4_1, r4_2, 0, 0, None),
            c_op::C_OR => (op::OP_OR, r4_1, r4_1, r4_2, 0, 0, None),
            c_op::C_AND => (op::OP_AND, r4_1, r4_1, r4_2, 0, 0, None),
            c_op::C_JR => (op::OP_JALR, 0, r4_1, 0, 0, 0, None),
            c_op::C_JALR => (op::OP_JALR, 1, r4_1, 0, 0, 0, None),
            c_op::C_EBREAK => (op::OP_EBREAK, 0, 0, 0, 0, 0, None),
            c_op::C_ADDI4SPN => (op::OP_ADDI, r3_1, 2, 0, uimm8 << 2, 0, None),
            c_op::C_BEQZ => (op::OP_BEQ, r3_1, 0, 0, imm8, 0, None),
            c_op::C_BNEZ => (op::OP_BNE, r3_1, 0, 0, imm8, 0, None),
            c_op::C_LW => (op::OP_LW, r3_1, r3_2, 0, uimm5 << 2, 0, None),
            c_op::C_SW => (op::OP_SW, r3_2, r3_1, 0, uimm5 << 2, 0, None),
            c_op::C_J => (op::OP_BEQ, 0, 0, 0, imm11, 0, Some(0)),
            c_op::C_JAL => (op::OP_BEQ, 0, 0, 0, imm11, 0, Some(1)),
            _ => return None,
        })
    }

    /// Mirror of the 4-byte decode stage in `crates/int/src/lib.rs`.
    fn int_decode32(raw32: u32) -> (u8, usize, usize, usize, i32, i32) {
        let op = decode_op((raw32 & 0xFF) as u8);
        let r1 = ((raw32 >> 8) & 0xF) as usize;
        let r2 = ((raw32 >> 12) & 0xF) as usize;
        let r3 = ((raw32 >> 16) & 0xF) as usize;
        let imm12 = (raw32 as i32) >> 20;
        let imm20 = (raw32 as i32) >> 12;
        (op, r1, r2, r3, imm12, imm20)
    }

    fn regs_ok(i: &I) -> bool {
        let r = |x: usize| x < 16;
        match *i {
            I::lui { rd, .. } | I::auipc { rd, .. } | I::jal { rd, .. } => r(rd),
            I::jalr { rd, rs1, .. }
            | I::lb { rd, rs1, .. }
            | I::lh { rd, rs1, .. }
            | I::lw { rd, rs1, .. }
            | I::lbu { rd, rs1, .. }
            | I::lhu { rd, rs1, .. }
            | I::addi { rd, rs1, .. }
            | I::slti { rd, rs1, .. }
            | I::sltiu { rd, rs1, .. }
            | I::xori { rd, rs1, .. }
            | I::ori { rd, rs1, .. }
            | I::andi { rd, rs1, .. }
            | I::slli { rd, rs1, .. }
            | I::srli { rd, rs1, .. }
            | I::srai { rd, rs1, .. } => r(rd) && r(rs1),
            I::beq { rs1, rs2, .. }
            | I::bne { rs1, rs2, .. }
            | I::blt { rs1, rs2, .. }
            | I::bge { rs1, rs2, .. }
            | I::bltu { rs1, rs2, .. }
            | I::bgeu { rs1, rs2, .. }
            | I::sb { rs1, rs2, .. }
            | I::sh { rs1, rs2, .. }
            | I::sw { rs1, rs2, .. } => r(rs1) && r(rs2),
            I::add { rd, rs1, rs2 }
            | I::sub { rd, rs1, rs2 }
            | I::sll { rd, rs1, rs2 }
            | I::slt { rd, rs1, rs2 }
            | I::sltu { rd, rs1, rs2 }
            | I::xor { rd, rs1, rs2 }
            | I::srl { rd, rs1, rs2 }
            | I::sra { rd, rs1, rs2 }
            | I::or { rd, rs1, rs2 }
            | I::and { rd, rs1, rs2 } => r(rd) && r(rs1) && r(rs2),
            I::fence | I::ecall | I::ebreak | I::unimp => true,
        }
    }

    /// Exhaustive check of all 65536 halfwords.
    #[test]
    fn verify_all_rvc_halfwords() {
        let mut checked = 0;
        let mut seen_cops = [false; 26];
        let mut accepted_illegal = Vec::new();
        for raw in 0..=u16::MAX {
            if (raw & 0b11) == 0b11 {
                continue;
            }
            let orig = rv32_isa::expand_compressed_to_instruction(raw);
            let res = transcode_rvc(raw);
            match orig {
                Some(i) if regs_ok(&i) => {
                    let t = res.unwrap_or_else(|e| panic!("0x{raw:04x} ({i}) rejected: {e}"));
                    assert!(
                        is_compressed(t as u8),
                        "0x{raw:04x} -> 0x{t:04x} not compressed"
                    );
                    seen_cops[(t & 0x1F) as usize] = true;
                    let (op, r1, r2, r3, i12, i20, link) = int_decode16(t)
                        .unwrap_or_else(|| panic!("0x{raw:04x} -> 0x{t:04x}: int crashes"));
                    let got = from_int(op, r1, r2, r3, i12, i20, link);
                    let want = expected(i, true, VPBASE);
                    assert_eq!(got, want, "RVC 0x{raw:04x} ({i}) -> 0x{t:04x}");
                    checked += 1;
                }
                Some(_) => {
                    // Legal RV32C but uses x16..x31: must be rejected.
                    assert!(
                        res.is_err(),
                        "0x{raw:04x} uses x16+ but transcoded to {:?}",
                        res
                    );
                }
                None => {
                    // Illegal / reserved / HINT per rv32_isa.
                    if let Ok(t) = res {
                        accepted_illegal.push((raw, t));
                    }
                }
            }
        }
        assert!(
            seen_cops.iter().all(|&s| s),
            "not all c_ops exercised: {seen_cops:?}"
        );
        // Summarize encodings rv32_isa rejects but transcode accepts, grouped by resulting c_op.
        let mut by_cop = std::collections::BTreeMap::<u16, (usize, u16, u16)>::new();
        for &(raw, t) in &accepted_illegal {
            let e = by_cop.entry(t & 0x1F).or_insert((0, raw, t));
            e.0 += 1;
        }
        for (cop, (n, raw, t)) in &by_cop {
            println!(
                "accepted-but-illegal: c_op {cop}: {n} encodings (e.g. 0x{raw:04x} -> 0x{t:04x})"
            );
        }
        println!("verified {checked} RVC encodings");
    }

    /// Randomized + boundary check of 32-bit instructions.
    #[test]
    fn verify_rv32_instructions() {
        let opcodes = [
            0x37u32, 0x17, 0x6F, 0x67, 0x63, 0x03, 0x23, 0x13, 0x33, 0x0F, 0x73,
        ];
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u32
        };
        let mut seen_ops = [false; 43];
        let mut checked = 0;
        // addi x0, x0, 0 (canonical nop) is too rare to hit randomly.
        let nop = transcode_rv32(
            I::addi {
                rd: 0,
                rs1: 0,
                imm: 0,
            },
            VPBASE,
            VPBASE,
        )
        .unwrap();
        assert_eq!(int_decode32(nop).0, op::OP_NOP);
        seen_ops[op::OP_NOP as usize] = true;
        // SYSTEM instructions have fixed encodings; check them explicitly.
        for (raw, want) in [
            (0x0000_0073u32, op::OP_ECALL),
            (0x0010_0073, op::OP_EBREAK),
            (0xC000_1073, op::OP_UNIMP),
        ] {
            let i = rv32_isa::parse(raw).unwrap();
            let t = transcode_rv32(i, VPBASE, VPBASE).unwrap();
            assert_eq!(int_decode32(t).0, want, "0x{raw:08x}");
            seen_ops[want as usize] = true;
        }
        for n in 0..3_000_000u32 {
            let mut raw = next();
            // Force interesting immediates at the top bits occasionally.
            if n % 4 == 0 {
                raw = (raw & 0x000F_FFFF)
                    | [0x0000_0000, 0xFFF0_0000, 0x8000_0000, 0x7FF0_0000][(n as usize / 4) % 4];
            }
            raw = (raw & !0x7F) | opcodes[(raw as usize >> 7) % opcodes.len()];
            let Some(i) = rv32_isa::parse(raw) else {
                continue;
            };
            if !regs_ok(&i) {
                continue;
            }
            let cur_pc = VPBASE + ((next() & 0xFFFFE) as u32);
            let res = transcode_rv32(i, cur_pc, VPBASE);
            if let I::jal { imm, .. } = i {
                let vp_off = cur_pc.wrapping_add_signed(imm).wrapping_sub(VPBASE);
                if vp_off >= (1 << 21) {
                    assert!(res.is_err(), "out-of-range JAL accepted");
                    continue;
                }
            }
            let t = res.unwrap_or_else(|e| panic!("0x{raw:08x} ({i}) rejected: {e}"));
            assert!(
                !is_compressed(t as u8),
                "0x{raw:08x} -> 0x{t:08x} looks compressed"
            );
            let (op, r1, r2, r3, i12, i20) = int_decode32(t);
            assert!(op <= op::OP_UNIMP, "decoded op {op} out of range");
            seen_ops[op as usize] = true;
            let got = from_int(op, r1, r2, r3, i12, i20, None);
            let want = expected(i, false, cur_pc);
            assert_eq!(got, want, "RV32 0x{raw:08x} ({i}) -> 0x{t:08x}");
            checked += 1;
        }
        // OP_AUIPC_JALR is only produced by the pair fusion in run_transcode.
        for (idx, s) in seen_ops.iter().enumerate() {
            if idx as u8 != op::OP_AUIPC_JALR {
                assert!(*s, "op {idx} never produced");
            }
        }
        println!("verified {checked} RV32 encodings");
    }

    #[test]
    fn verify_opcode_roundtrip() {
        for o in 0..=op::OP_UNIMP {
            let b = encode_op(o);
            assert!(
                !is_compressed(b),
                "op {o} encodes to compressed-looking byte"
            );
            assert_eq!(decode_op(b), o);
        }
    }

    /// AUIPC+JALR fusion: int's reconstruction must match real execution.
    #[test]
    fn verify_auipc_jalr_pair_semantics() {
        let mut state: u64 = 12345;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u32
        };
        for _ in 0..200_000 {
            let cur_pc = VPBASE + (next() & 0xFFFFE);
            let imm_u = (next() & !0xFFF) as i32;
            let imm_i = ((next() as i32) << 20) >> 20 & !1; // even (compiler-generated)
            let auipc_rd = 1 + (next() % 15) as usize;
            let jalr_rd = (next() % 16) as usize;

            // Real execution.
            let a_val = cur_pc.wrapping_add_signed(imm_u);
            let target = a_val.wrapping_add_signed(imm_i) & !1;
            let mut real = [0u32; 16];
            real[auipc_rd] = a_val;
            real[jalr_rd] = cur_pc.wrapping_add(8);
            real[0] = 0;

            // tool transcode + int.
            let target_pc = target; // word1 as written by run_transcode
            let mut sim = [0u32; 16];
            if auipc_rd != jalr_rd && auipc_rd != 0 {
                let lo12 = ((target_pc.wrapping_sub(cur_pc) as i32) << 20) >> 20;
                sim[auipc_rd] = target_pc.wrapping_sub_signed(lo12);
            }
            sim[jalr_rd] = cur_pc.wrapping_add(8);
            sim[0] = 0;

            assert_eq!(real, sim, "pc=0x{cur_pc:x} imm_u=0x{imm_u:x} imm_i={imm_i}");
        }
    }
}
