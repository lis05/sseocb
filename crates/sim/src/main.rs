use std::collections::{HashMap, HashSet};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicBool, Ordering};

use object::{Object, ObjectSection, ObjectSymbol, SectionKind, SymbolKind};
use sim::cpu::{CPU, Error};
use sim::instruction::Instruction;
use sim::memory::{Permissions, bus::Bus};

fn main() {
    let mut args: Vec<String> = env::args().collect();
    // Allow `cargo run sim ...` where cargo passes the binary name as an argument
    if args.len() > 1 && args[1] == "sim" {
        args.remove(1);
    }

    if args.len() == 3 && args[1] == "accept" {
        let path = &args[2];
        match run_accept(path) {
            Ok(count) => {
                println!(
                    "Accepted: successfully decoded {} instructions from {}",
                    count, path
                );
            }
            Err(err) => {
                eprintln!("Error: {}", err);
                process::exit(1);
            }
        }
        return;
    }

    if args.len() > 1 && args[1] == "export-script" {
        match parse_run_args(&args[2..]) {
            Ok(cfg) => match execute_export_script(&cfg) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!("Error: {}", err);
                    process::exit(1);
                }
            },
            Err(err) => {
                eprintln!("Error: {}", err);
                process::exit(1);
            }
        }
    }

    if args.len() > 1 && args[1] == "run" {
        match parse_run_args(&args[2..]) {
            Ok(cfg) => match execute_run(&cfg) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!("Error: {}", err);
                    process::exit(1);
                }
            },
            Err(err) => {
                eprintln!("Error: {}", err);
                process::exit(1);
            }
        }
    }

    if args.len() > 1 && args[1] == "debug" {
        match parse_run_args(&args[2..]) {
            Ok(cfg) => match execute_debug(&cfg) {
                Ok(()) => return,
                Err(err) => {
                    eprintln!("Error: {}", err);
                    process::exit(1);
                }
            },
            Err(err) => {
                eprintln!("Error: {}", err);
                process::exit(1);
            }
        }
    }

    if args.len() == 1 {
        println!("RV32I Simulator");
        return;
    }

    if args.len() == 2 && (args[1] == "-h" || args[1] == "--help") {
        print_usage();
        return;
    }

    print_usage();
    process::exit(1);
}

fn print_usage() {
    eprintln!("Usage:");
    eprintln!("  sim accept <file>");
    eprintln!("  sim export-script --memory-ld <file>");
    eprintln!("  sim run --memory-ld <file> [OPTIONS] <file>");
    eprintln!("  sim debug --memory-ld <file> [OPTIONS] <file>");
    eprintln!();
    eprintln!("Options:");
    eprintln!("  --memory-ld <PATH>    Linker script defining MEMORY block (required)");
    eprintln!("  --entry <ADDR>        Entry address (default: FLASH origin from memory.ld)");
    eprintln!("  --elf <PATH>          ELF file containing symbols for debugging");
    eprintln!("  --max-cycles <CYCLES> Maximum cycle limit (default: 0 for unlimited)");
    eprintln!("  --stats               Print execution stats (cycles executed before ebreak)");
    eprintln!(
        "  --profile [PATH]      Profile executable section read counts (outputs to file or stdout)"
    );
    eprintln!("  --profile2 <PATH>     Profile call/jump graph and section cycles (.dot or .json)");
    eprintln!();
    eprintln!(
        "Values support hex ('0x...'), decimal, and suffixes ('K', 'M', 'G', 'KiB', 'MiB', 'GiB')."
    );
}

#[derive(Default, Debug, PartialEq, Eq)]
struct RunConfig {
    memory_ld: Option<String>,
    max_cycles: u64,
    entry: Option<u32>,
    elf_path: Option<String>,
    program_path: Option<String>,
    stats: bool,
    profile: bool,
    profile_path: Option<String>,
    profile2_path: Option<String>,
}

fn parse_u64_with_suffix(s: &str) -> Result<u64, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("empty value".to_string());
    }

    let (num_str, multiplier) = if let Some(stripped) = s
        .strip_suffix("GiB")
        .or_else(|| s.strip_suffix('G'))
        .or_else(|| s.strip_suffix('g'))
    {
        (stripped, 1024 * 1024 * 1024u64)
    } else if let Some(stripped) = s
        .strip_suffix("MiB")
        .or_else(|| s.strip_suffix('M'))
        .or_else(|| s.strip_suffix('m'))
    {
        (stripped, 1024 * 1024u64)
    } else if let Some(stripped) = s
        .strip_suffix("KiB")
        .or_else(|| s.strip_suffix('K'))
        .or_else(|| s.strip_suffix('k'))
    {
        (stripped, 1024u64)
    } else {
        (s, 1u64)
    };

    let base_val = if let Some(hex) = num_str
        .strip_prefix("0x")
        .or_else(|| num_str.strip_prefix("0X"))
    {
        u64::from_str_radix(hex, 16).map_err(|e| format!("invalid hex '{}': {}", num_str, e))?
    } else {
        num_str
            .parse::<u64>()
            .map_err(|e| format!("invalid number '{}': {}", num_str, e))?
    };

    let total = base_val
        .checked_mul(multiplier)
        .ok_or_else(|| format!("value '{}' overflows integer size", s))?;
    Ok(total)
}

fn parse_size_or_addr(s: &str) -> Result<u32, String> {
    let val = parse_u64_with_suffix(s)?;
    u32::try_from(val).map_err(|_| format!("value '{}' exceeds 32-bit address space", s))
}

fn parse_run_args(args: &[String]) -> Result<RunConfig, String> {
    let mut cfg = RunConfig::default();
    let mut i = 0;

    while i < args.len() {
        let arg = &args[i];
        if arg == "--memory-ld" || arg == "--memory" {
            i += 1;
            if i >= args.len() {
                return Err("missing value for --memory-ld".to_string());
            }
            cfg.memory_ld = Some(args[i].clone());
            i += 1;
        } else if let Some(val) = arg
            .strip_prefix("--memory-ld=")
            .or_else(|| arg.strip_prefix("--memory="))
        {
            cfg.memory_ld = Some(val.to_string());
            i += 1;
        } else if arg == "--max-cycles" {
            i += 1;
            if i >= args.len() {
                return Err("missing value for --max-cycles".to_string());
            }
            cfg.max_cycles = parse_u64_with_suffix(&args[i])?;
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--max-cycles=") {
            cfg.max_cycles = parse_u64_with_suffix(val)?;
            i += 1;
        } else if arg == "--entry" || arg == "--pc" {
            i += 1;
            if i >= args.len() {
                return Err("missing value for --entry".to_string());
            }
            cfg.entry = Some(parse_size_or_addr(&args[i])?);
            i += 1;
        } else if let Some(val) = arg
            .strip_prefix("--entry=")
            .or_else(|| arg.strip_prefix("--pc="))
        {
            cfg.entry = Some(parse_size_or_addr(val)?);
            i += 1;
        } else if arg == "--elf" {
            i += 1;
            if i >= args.len() {
                return Err("missing value for --elf".to_string());
            }
            cfg.elf_path = Some(args[i].clone());
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--elf=") {
            cfg.elf_path = Some(val.to_string());
            i += 1;
        } else if arg == "--stats" {
            cfg.stats = true;
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--stats=") {
            cfg.stats = match val.to_lowercase().as_str() {
                "true" | "1" | "yes" => true,
                "false" | "0" | "no" => false,
                _ => return Err(format!("invalid boolean value for --stats: '{}'", val)),
            };
            i += 1;
        } else if arg == "--profile" {
            cfg.profile = true;
            i += 1;
            let has_following_arg = if cfg.program_path.is_some() {
                i < args.len()
            } else {
                i + 1 < args.len()
            };
            if has_following_arg && !args[i].starts_with('-') {
                cfg.profile_path = Some(args[i].clone());
                i += 1;
            }
        } else if let Some(val) = arg.strip_prefix("--profile=") {
            cfg.profile = true;
            if !val.is_empty() {
                cfg.profile_path = Some(val.to_string());
            }
            i += 1;
        } else if arg == "--profile2" {
            i += 1;
            if i >= args.len() || args[i].starts_with('-') {
                return Err(
                    "missing value for --profile2 (expected .dot or .json path)".to_string()
                );
            }
            let val = &args[i];
            if !val.ends_with(".dot") && !val.ends_with(".json") {
                return Err(format!(
                    "--profile2 path '{}' must end with .dot or .json",
                    val
                ));
            }
            cfg.profile2_path = Some(val.clone());
            i += 1;
        } else if let Some(val) = arg.strip_prefix("--profile2=") {
            if val.is_empty() {
                return Err(
                    "missing value for --profile2 (expected .dot or .json path)".to_string()
                );
            }
            if !val.ends_with(".dot") && !val.ends_with(".json") {
                return Err(format!(
                    "--profile2 path '{}' must end with .dot or .json",
                    val
                ));
            }
            cfg.profile2_path = Some(val.to_string());
            i += 1;
        } else if arg == "-h" || arg == "--help" {
            print_usage();
            process::exit(0);
        } else if arg.starts_with('-') {
            return Err(format!("unknown option '{}'", arg));
        } else if cfg.program_path.is_none() {
            cfg.program_path = Some(arg.clone());
            i += 1;
        } else {
            return Err(format!("unexpected extra argument '{}'", arg));
        }
    }

    Ok(cfg)
}

fn create_bus(cfg: &RunConfig, program_bytes: Option<&[u8]>) -> Result<(Bus, u32), String> {
    let memory_ld_path = cfg
        .memory_ld
        .as_deref()
        .ok_or_else(|| "missing required option --memory-ld <path>".to_string())?;

    let content = fs::read_to_string(memory_ld_path)
        .map_err(|e| format!("failed to read memory script '{}': {}", memory_ld_path, e))?;

    let defs = sim::memory::bus::parse_memory_section(&content)?;

    let flash_origin = defs
        .iter()
        .find(|d| d.name.eq_ignore_ascii_case("FLASH") || d.name.eq_ignore_ascii_case("IFLASH"))
        .map(|d| d.origin)
        .ok_or_else(|| {
            "missing required memory region 'FLASH' (or 'IFLASH') in memory.ld".to_string()
        })?;

    if !defs
        .iter()
        .any(|d| d.name.eq_ignore_ascii_case("RAM") || d.name.eq_ignore_ascii_case("SRAM"))
    {
        return Err("missing required memory region 'RAM' (or 'SRAM') in memory.ld".to_string());
    }

    if !defs.iter().any(|d| d.name.eq_ignore_ascii_case("STACK")) {
        return Err("missing required memory region 'STACK' in memory.ld".to_string());
    }

    if !defs.iter().any(|d| d.name.eq_ignore_ascii_case("UART")) {
        return Err("missing required memory region 'UART' in memory.ld".to_string());
    }

    let bus = Bus::from_memory_defs(&defs, program_bytes)?;
    Ok((bus, flash_origin))
}

fn execute_export_script(cfg: &RunConfig) -> Result<(), String> {
    let (bus, _) = create_bus(cfg, None)?;
    print!("{}", bus.to_linker_script());
    Ok(())
}

fn execute_run(cfg: &RunConfig) -> Result<(), String> {
    let path = cfg
        .program_path
        .as_deref()
        .ok_or_else(|| "missing binary program to execute".to_string())?;

    let bytes = fs::read(path).map_err(|e| format!("failed to read file '{}': {}", path, e))?;

    if bytes.is_empty() {
        return Err("program file is empty".to_string());
    }

    let is_elf = bytes.starts_with(b"\x7fELF");
    let elf_file_path = cfg
        .elf_path
        .as_deref()
        .or_else(|| if is_elf { Some(path) } else { None });

    let (mut bus, flash_origin) = create_bus(cfg, Some(&bytes))?;
    if cfg.profile {
        if elf_file_path.is_none() {
            return Err("--profile requires --elf <PATH>".to_string());
        }
        bus.enable_profiling();
    }
    if cfg.profile2_path.is_some() && elf_file_path.is_none() {
        return Err("--profile2 requires --elf <PATH>".to_string());
    }
    let mut profile2_tracker = if cfg.profile2_path.is_some() {
        let elf_path = elf_file_path.unwrap();
        Some(Profile2Tracker::new_from_elf(elf_path)?)
    } else {
        None
    };

    let elf_entry = if is_elf {
        object::read::elf::ElfFile32::<object::Endianness>::parse(&bytes[..])
            .ok()
            .map(|elf| {
                use object::read::elf::FileHeader;
                elf.elf_header().e_entry(elf.endian()) as u32
            })
    } else {
        None
    };

    let mut cpu = CPU::new();
    let entry_pc = cfg.entry.or(elf_entry).unwrap_or(flash_origin);
    cpu.set_pc(entry_pc);

    let mut cycles_executed = 0u64;

    loop {
        if cfg.max_cycles > 0 && cycles_executed >= cfg.max_cycles {
            let _ = std::io::stdout().flush();
            return Err(format!(
                "execution limit of {} cycles reached (possible infinite loop)",
                cfg.max_cycles
            ));
        }

        let old_pc = cpu.get_pc();
        match cpu.step_with_len(&mut bus) {
            Ok((instr, step)) => {
                cycles_executed += 1;
                if let Some(ref mut tracker) = profile2_tracker {
                    let new_pc = cpu.get_pc();
                    tracker.on_step(old_pc, new_pc, step, &instr);
                }
            }
            Err(Error::Ebreak) => {
                let _ = std::io::stdout().flush();
                if cfg.stats {
                    println!("Cycles executed before ebreak: {}", cycles_executed);
                }
                if cfg.profile {
                    let elf_path = cfg.elf_path.as_deref().unwrap();
                    generate_profile(&bus, elf_path, cfg.profile_path.as_deref())?;
                }
                if let Some(ref mut tracker) = profile2_tracker {
                    tracker.flush_remaining_stack();
                    tracker.write_output(cfg.profile2_path.as_deref().unwrap(), cycles_executed)?;
                }
                let exit_code = cpu.read_reg(10);
                if exit_code != 0 {
                    return Err(format!(
                        "guest program exited with non-zero code: {}",
                        exit_code
                    ));
                }
                return Ok(());
            }
            Err(Error::Ecall) => {
                let _ = std::io::stdout().flush();
                if cfg.profile {
                    let elf_path = cfg.elf_path.as_deref().unwrap();
                    generate_profile(&bus, elf_path, cfg.profile_path.as_deref())?;
                }
                if let Some(ref mut tracker) = profile2_tracker {
                    tracker.flush_remaining_stack();
                    tracker.write_output(cfg.profile2_path.as_deref().unwrap(), cycles_executed)?;
                }
                let exit_code = cpu.read_reg(10);
                if exit_code != 0 {
                    return Err(format!(
                        "guest program exited with non-zero code: {}",
                        exit_code
                    ));
                }
                return Ok(());
            }
            Err(e) => {
                let _ = std::io::stdout().flush();
                return Err(format!(
                    "CPU execution error: {:?} at pc {:#010x}",
                    e,
                    cpu.get_pc()
                ));
            }
        }
    }
}

fn generate_profile(bus: &Bus, elf_path: &str, output_path: Option<&str>) -> Result<(), String> {
    let bytes =
        fs::read(elf_path).map_err(|e| format!("failed to read ELF '{}': {}", elf_path, e))?;
    let file = object::File::parse(&*bytes)
        .map_err(|e| format!("failed to parse ELF '{}': {}", elf_path, e))?;

    let mut section_reads: Vec<(String, u64)> = Vec::new();

    for sec in file.sections() {
        if sec.kind() != SectionKind::Text || sec.size() == 0 {
            continue;
        }
        if let Ok(name) = sec.name() {
            let addr = sec.address() as u32;
            let size = sec.size() as u32;
            let reads = bus.section_read_count(addr, size);
            section_reads.push((name.to_string(), reads));
        }
    }

    // Sort descending by total_reads; stable sort preserves original section order for ties
    section_reads.sort_by_key(|b| std::cmp::Reverse(b.1));

    let mut out = String::new();
    for (name, reads) in section_reads {
        out.push_str(&format!("{} {}\n", name, reads));
    }

    if let Some(path) = output_path {
        let p = Path::new(path);
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(p, out).map_err(|e| format!("failed to write profile to '{}': {}", path, e))?;
    } else {
        print!("{}", out);
    }

    Ok(())
}

#[derive(Debug, Clone)]
struct ExecSection {
    name: String,
    addr: u32,
    size: u32,
}

#[derive(Debug, Clone)]
struct CallStackFrame {
    from_sec: usize,
    to_sec: usize,
    expected_return_pc: u32,
    is_call_insn: bool,
}

struct Profile2Tracker {
    sections: Vec<ExecSection>,
    self_counts: Vec<u64>,
    call_edges: HashMap<(usize, usize), u64>,
    jump_edges: HashMap<(usize, usize), u64>,
    stack: Vec<CallStackFrame>,
}

fn pct_scale_color(pct: f64) -> String {
    if pct <= 0.0 || pct.is_nan() {
        return "#ffffff".to_string();
    }
    let t = (pct / 100.0).clamp(0.0, 1.0);
    let gb = (255.0 * (1.0 - t)).round() as u8;
    format!("#ff{:02x}{:02x}", gb, gb)
}

impl Profile2Tracker {
    pub fn new_from_elf(elf_path: &str) -> Result<Self, String> {
        let bytes =
            fs::read(elf_path).map_err(|e| format!("failed to read ELF '{}': {}", elf_path, e))?;
        let file = object::File::parse(&*bytes)
            .map_err(|e| format!("failed to parse ELF '{}': {}", elf_path, e))?;

        let mut sections: Vec<ExecSection> = Vec::new();
        for sec in file.sections() {
            if sec.kind() != SectionKind::Text || sec.size() == 0 {
                continue;
            }
            if let Ok(name) = sec.name() {
                let addr = sec.address() as u32;
                let size = sec.size() as u32;
                sections.push(ExecSection {
                    name: name.to_string(),
                    addr,
                    size,
                });
            }
        }

        // Sort sections by start address ascending
        sections.sort_by_key(|s| s.addr);

        let count = sections.len();
        Ok(Self {
            sections,
            self_counts: vec![0; count],
            call_edges: HashMap::new(),
            jump_edges: HashMap::new(),
            stack: Vec::new(),
        })
    }

    pub fn find_section(&self, pc: u32) -> Option<usize> {
        let idx = self.sections.partition_point(|s| s.addr <= pc);
        if idx > 0 {
            let sec_idx = idx - 1;
            let s = &self.sections[sec_idx];
            if pc < s.addr.saturating_add(s.size) {
                return Some(sec_idx);
            }
        }
        None
    }

    pub fn on_step(&mut self, old_pc: u32, new_pc: u32, step: u32, instr: &Instruction) {
        let old_sec = self.find_section(old_pc);
        let new_sec = self.find_section(new_pc);

        if let (Some(x), Some(y)) = (old_sec, new_sec) {
            if x == y {
                self.self_counts[x] += 1;
            } else {
                // Inter-section transition: x -> y
                // Check if this is a return to an expected return address on stack
                if let Some(match_idx) = self
                    .stack
                    .iter()
                    .rposition(|f| f.from_sec == y && f.expected_return_pc == new_pc)
                {
                    // Bypassed frames did not return to their expected address
                    let num_bypassed = self.stack.len() - (match_idx + 1);
                    for _ in 0..num_bypassed {
                        let bypassed = self.stack.pop().unwrap();
                        *self
                            .jump_edges
                            .entry((bypassed.from_sec, bypassed.to_sec))
                            .or_insert(0) += 1;
                    }
                    // The matched frame returned to its caller at the expected return address
                    let matched = self.stack.pop().unwrap();
                    *self
                        .call_edges
                        .entry((matched.from_sec, matched.to_sec))
                        .or_insert(0) += 1;
                    // Return transition itself is not recorded
                } else {
                    // Not a return; push onto stack
                    let is_call_insn = matches!(
                        instr,
                        Instruction::jal { rd, .. } | Instruction::jalr { rd, .. } if *rd != 0
                    );
                    self.stack.push(CallStackFrame {
                        from_sec: x,
                        to_sec: y,
                        expected_return_pc: old_pc.wrapping_add(step),
                        is_call_insn,
                    });
                }
            }
        }
    }

    pub fn flush_remaining_stack(&mut self) {
        while let Some(frame) = self.stack.pop() {
            if frame.is_call_insn {
                *self
                    .call_edges
                    .entry((frame.from_sec, frame.to_sec))
                    .or_insert(0) += 1;
            } else {
                *self
                    .jump_edges
                    .entry((frame.from_sec, frame.to_sec))
                    .or_insert(0) += 1;
            }
        }
    }

    pub fn to_dot(&self, total_cycles: u64) -> String {
        let mut out = String::from("digraph Profile2 {\n");
        out.push_str("    node [shape=box, style=\"rounded,filled\", fontname=\"monospace\", fontcolor=\"#000000\"];\n");
        out.push_str("    edge [fontname=\"monospace\", fontcolor=\"#000000\"];\n\n");

        // Identify active sections: self_counts[i] > 0 or incident in call/jump edges
        let mut active_indices = HashSet::new();
        for (i, &cnt) in self.self_counts.iter().enumerate() {
            if cnt > 0 {
                active_indices.insert(i);
            }
        }
        for &(u, v) in self.call_edges.keys() {
            active_indices.insert(u);
            active_indices.insert(v);
        }
        for &(u, v) in self.jump_edges.keys() {
            active_indices.insert(u);
            active_indices.insert(v);
        }

        let mut sorted_active: Vec<usize> = active_indices.into_iter().collect();
        sorted_active.sort_by_key(|&idx| &self.sections[idx].name);

        let total_nodes_size: u64 = sorted_active
            .iter()
            .map(|&idx| self.sections[idx].size as u64)
            .sum();

        for idx in sorted_active {
            let name = &self.sections[idx].name;
            let count = self.self_counts[idx];
            let size = self.sections[idx].size;
            let pct = if total_cycles > 0 {
                (count as f64 / total_cycles as f64) * 100.0
            } else {
                0.0
            };
            let size_pct = if total_nodes_size > 0 {
                (size as f64 / total_nodes_size as f64) * 100.0
            } else {
                0.0
            };
            let color = pct_scale_color(pct);
            out.push_str(&format!(
                "    \"{}\" [label=\"{}\\n{} | {:.2}%\\n{} B | {:.2}%\", style=\"rounded,filled\", fillcolor=\"{}\", fontcolor=\"#000000\"];\n",
                name, name, count, pct, size, size_pct, color
            ));
        }

        out.push('\n');

        // Sort call edges deterministically
        let mut call_list: Vec<((usize, usize), u64)> =
            self.call_edges.iter().map(|(&k, &v)| (k, v)).collect();
        call_list.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| self.sections[a.0.0].name.cmp(&self.sections[b.0.0].name))
                .then_with(|| self.sections[a.0.1].name.cmp(&self.sections[b.0.1].name))
        });

        for ((from_idx, to_idx), count) in call_list {
            if count > 0 {
                out.push_str(&format!(
                    "    \"{}\" -> \"{}\" [style=solid, label=\"{}\", fontcolor=\"#000000\"];\n",
                    self.sections[from_idx].name, self.sections[to_idx].name, count
                ));
            }
        }

        // Sort jump edges deterministically
        let mut jump_list: Vec<((usize, usize), u64)> =
            self.jump_edges.iter().map(|(&k, &v)| (k, v)).collect();
        jump_list.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| self.sections[a.0.0].name.cmp(&self.sections[b.0.0].name))
                .then_with(|| self.sections[a.0.1].name.cmp(&self.sections[b.0.1].name))
        });

        for ((from_idx, to_idx), count) in jump_list {
            if count > 0 {
                out.push_str(&format!(
                    "    \"{}\" -> \"{}\" [style=dashed, label=\"{}\", fontcolor=\"#000000\"];\n",
                    self.sections[from_idx].name, self.sections[to_idx].name, count
                ));
            }
        }

        out.push_str("}\n");
        out
    }

    pub fn to_json(&self, total_cycles: u64) -> String {
        let mut out = String::from("{\n");
        out.push_str(&format!("  \"total_cycles\": {},\n", total_cycles));
        let total_size: u64 = self.sections.iter().map(|s| s.size as u64).sum();
        out.push_str(&format!("  \"total_size\": {},\n", total_size));
        out.push_str("  \"sections\": {\n");

        for (i, sec) in self.sections.iter().enumerate() {
            let count = self.self_counts[i];
            let pct = if total_cycles > 0 {
                count as f64 / total_cycles as f64
            } else {
                0.0
            };
            let size_pct = if total_size > 0 {
                sec.size as f64 / total_size as f64
            } else {
                0.0
            };
            let comma = if i + 1 < self.sections.len() { "," } else { "" };
            out.push_str(&format!(
                "    \"{}\": {{\n      \"address\": {},\n      \"size\": {},\n      \"size_percentage\": {:.6},\n      \"executions\": {},\n      \"percentage\": {:.6}\n    }}{}\n",
                sec.name, sec.addr, sec.size, size_pct, count, pct, comma
            ));
        }
        out.push_str("  },\n");

        // calls
        out.push_str("  \"calls\": [\n");
        let mut call_list: Vec<((usize, usize), u64)> = self
            .call_edges
            .iter()
            .map(|(&k, &v)| (k, v))
            .filter(|(_, c)| *c > 0)
            .collect();
        call_list.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| self.sections[a.0.0].name.cmp(&self.sections[b.0.0].name))
                .then_with(|| self.sections[a.0.1].name.cmp(&self.sections[b.0.1].name))
        });
        for (i, ((from_idx, to_idx), count)) in call_list.iter().enumerate() {
            let comma = if i + 1 < call_list.len() { "," } else { "" };
            out.push_str(&format!(
                "    {{\n      \"from\": \"{}\",\n      \"to\": \"{}\",\n      \"count\": {}\n    }}{}\n",
                self.sections[*from_idx].name, self.sections[*to_idx].name, count, comma
            ));
        }
        out.push_str("  ],\n");

        // jumps
        out.push_str("  \"jumps\": [\n");
        let mut jump_list: Vec<((usize, usize), u64)> = self
            .jump_edges
            .iter()
            .map(|(&k, &v)| (k, v))
            .filter(|(_, c)| *c > 0)
            .collect();
        jump_list.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| self.sections[a.0.0].name.cmp(&self.sections[b.0.0].name))
                .then_with(|| self.sections[a.0.1].name.cmp(&self.sections[b.0.1].name))
        });
        for (i, ((from_idx, to_idx), count)) in jump_list.iter().enumerate() {
            let comma = if i + 1 < jump_list.len() { "," } else { "" };
            out.push_str(&format!(
                "    {{\n      \"from\": \"{}\",\n      \"to\": \"{}\",\n      \"count\": {}\n    }}{}\n",
                self.sections[*from_idx].name, self.sections[*to_idx].name, count, comma
            ));
        }
        out.push_str("  ]\n");
        out.push_str("}\n");
        out
    }

    pub fn write_output(&self, path: &str, total_cycles: u64) -> Result<(), String> {
        let content = if path.ends_with(".dot") {
            self.to_dot(total_cycles)
        } else if path.ends_with(".json") {
            self.to_json(total_cycles)
        } else {
            return Err(format!(
                "unsupported output format for '{}' (expected .dot or .json)",
                path
            ));
        };

        let p = Path::new(path);
        if let Some(parent) = p.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(p, content)
            .map_err(|e| format!("failed to write profile2 to '{}': {}", path, e))?;
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MemSize {
    Byte,
    Half,
    Word,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MemType {
    size: MemSize,
    signed: bool,
    count: usize,
}

fn parse_number(s: &str) -> Option<u32> {
    let s = s.trim();
    if s.is_empty() {
        return None;
    }
    let (is_neg, s) = if let Some(rest) = s.strip_prefix('-') {
        (true, rest.trim())
    } else if let Some(rest) = s.strip_prefix('+') {
        (false, rest.trim())
    } else {
        (false, s)
    };

    let mag = if let Some(hex) = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        u32::from_str_radix(hex, 16).ok()?
    } else if let Some(bin) = s.strip_prefix("0b").or_else(|| s.strip_prefix("0B")) {
        u32::from_str_radix(bin, 2).ok()?
    } else if let Ok(val) = s.parse::<u32>() {
        val
    } else {
        return None;
    };

    if is_neg {
        Some(0u32.wrapping_sub(mag))
    } else {
        Some(mag)
    }
}

fn evaluate_term(term: &str, symbols: &HashMap<String, u32>, pc: u32) -> Result<u32, String> {
    let term = term.trim();
    if term.is_empty() {
        return Err("empty operand in expression".to_string());
    }

    // 1. Explicit symbol reference starting with '$'
    if let Some(sym_name) = term.strip_prefix('$') {
        let sym_name = sym_name.trim();
        if sym_name.eq_ignore_ascii_case("pc") {
            return Ok(pc);
        }
        if let Some(&addr) = symbols.get(sym_name) {
            return Ok(addr);
        }
        return Err(format!("unknown symbol '${}'", sym_name));
    }

    // 2. Direct number parsing
    if let Some(val) = parse_number(term) {
        return Ok(val);
    }

    // 3. pc or PC
    if term.eq_ignore_ascii_case("pc") {
        return Ok(pc);
    }

    // 4. Symbol without '$'
    if let Some(&addr) = symbols.get(term) {
        return Ok(addr);
    }

    Err(format!("unknown symbol or invalid number '{}'", term))
}

fn parse_expr(s: &str, symbols: &HashMap<String, u32>, pc: u32) -> Result<u32, String> {
    let s = s.trim();
    if s.is_empty() {
        return Err("empty expression".to_string());
    }

    let mut total = 0u32;
    let mut current_op = '+';
    let mut current_term = String::new();
    let mut is_start_of_term = true;

    for ch in s.chars() {
        if (ch == '+' || ch == '-') && !is_start_of_term {
            let val = evaluate_term(&current_term, symbols, pc)?;
            if current_op == '+' {
                total = total.wrapping_add(val);
            } else {
                total = total.wrapping_sub(val);
            }
            current_op = ch;
            current_term.clear();
            is_start_of_term = true;
        } else {
            if !ch.is_whitespace() {
                is_start_of_term = false;
            }
            current_term.push(ch);
        }
    }

    if current_term.trim().is_empty() {
        return Err("trailing operator in expression".to_string());
    }

    let val = evaluate_term(&current_term, symbols, pc)?;
    if current_op == '+' {
        total = total.wrapping_add(val);
    } else {
        total = total.wrapping_sub(val);
    }

    Ok(total)
}

fn combine_expr_tokens(tokens: &[&str]) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();

    for token in tokens {
        let t = token.trim();
        if t.is_empty() {
            continue;
        }
        if current.is_empty()
            || current.ends_with('+')
            || current.ends_with('-')
            || t == "+"
            || t == "-"
            || t.starts_with('+')
            || t.starts_with('-')
        {
            current.push_str(t);
        } else {
            result.push(current);
            current = t.to_string();
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

fn load_symbols_from_elf(path: &str) -> Result<HashMap<String, u32>, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read file '{}': {}", path, e))?;
    let file = object::File::parse(&*bytes)
        .map_err(|e| format!("failed to parse ELF '{}': {}", path, e))?;
    let mut symbols = HashMap::new();

    for sym in file.symbols() {
        if sym.is_undefined() {
            continue;
        }
        if sym.kind() == SymbolKind::File {
            continue;
        }
        if let Ok(name) = sym.name() {
            if name.is_empty()
                || name == "$x"
                || name == "$d"
                || name == "$c"
                || name.starts_with("$x.")
                || name.starts_with("$d.")
                || name.starts_with("$c.")
            {
                continue;
            }
            symbols.insert(name.to_string(), sym.address() as u32);
        }
    }

    Ok(symbols)
}

fn find_closest_symbol<'a>(addr: u32, symbol_list: &'a [(u32, String)]) -> Option<(&'a str, u32)> {
    let mut best: Option<(&'a str, u32)> = None;
    for (sym_addr, name) in symbol_list {
        if *sym_addr <= addr {
            if let Some((best_name, best_addr)) = best
                && best_addr == *sym_addr
            {
                if best_name.starts_with("__wrap_") && !name.starts_with("__wrap_") {
                    best = Some((name, *sym_addr));
                }
                continue;
            }
            best = Some((name, *sym_addr));
        } else {
            break;
        }
    }
    best.map(|(name, sym_addr)| (name, addr - sym_addr))
}

fn combine_composite_addr(
    imm_u_raw: u32,
    imm_i_raw: u32,
    pc: u32,
    symbol_list: &[(u32, String)],
) -> u32 {
    let imm_u = if imm_u_raw > 0 && imm_u_raw < 0x1000 {
        imm_u_raw << 12
    } else {
        imm_u_raw
    };

    let addr_pc = pc.wrapping_add(imm_u).wrapping_add(imm_i_raw);
    let addr_abs = imm_u.wrapping_add(imm_i_raw);

    let offset_pc = find_closest_symbol(addr_pc, symbol_list).map_or(u32::MAX, |(_, off)| off);
    let offset_abs = find_closest_symbol(addr_abs, symbol_list).map_or(u32::MAX, |(_, off)| off);

    if offset_abs == 0 && offset_pc != 0 {
        addr_abs
    } else if offset_pc < offset_abs {
        addr_pc
    } else if offset_abs < offset_pc {
        addr_abs
    } else {
        addr_pc
    }
}

fn resolve_loc_addr(
    raw_args: &[&str],
    symbols: &HashMap<String, u32>,
    pc: u32,
    symbol_list: &[(u32, String)],
) -> Result<u32, String> {
    let clean_args: Vec<&str> = raw_args
        .iter()
        .map(|s| s.trim().trim_end_matches(','))
        .filter(|s| !s.is_empty())
        .collect();

    if clean_args.is_empty() {
        return Ok(pc);
    }

    if clean_args.len() == 1 {
        return parse_expr(clean_args[0], symbols, pc);
    }

    if clean_args.len() == 2 {
        let imm_u_val = parse_expr(clean_args[0], symbols, pc)?;
        let imm_i_val = parse_expr(clean_args[1], symbols, pc)?;
        return Ok(combine_composite_addr(
            imm_u_val,
            imm_i_val,
            pc,
            symbol_list,
        ));
    }

    if clean_args.len() == 3 && (clean_args[1] == "+" || clean_args[1] == "-") {
        let op_str = format!("{}{}", clean_args[1], clean_args[2]);
        let imm_u_val = parse_expr(clean_args[0], symbols, pc)?;
        let imm_i_val = parse_expr(&op_str, symbols, pc)?;
        return Ok(combine_composite_addr(
            imm_u_val,
            imm_i_val,
            pc,
            symbol_list,
        ));
    }

    let combined = combine_expr_tokens(&clean_args);
    if combined.len() == 1 {
        parse_expr(&combined[0], symbols, pc)
    } else if combined.len() == 2 {
        let imm_u_val = parse_expr(&combined[0], symbols, pc)?;
        let imm_i_val = parse_expr(&combined[1], symbols, pc)?;
        Ok(combine_composite_addr(
            imm_u_val,
            imm_i_val,
            pc,
            symbol_list,
        ))
    } else {
        Err("expected 1 argument (address) or 2 arguments (upper imm, lower imm)".to_string())
    }
}

fn annotate_auipc_addi(
    prev_addr: u32,
    prev_instr: Instruction,
    addi_rs1: usize,
    addi_imm: i32,
    symbol_list: &[(u32, String)],
) -> Option<String> {
    if let Instruction::auipc {
        rd: auipc_rd,
        imm: auipc_imm,
    } = prev_instr
        && auipc_rd == addi_rs1
        && addi_rs1 != 0
    {
        let target_addr = prev_addr
            .wrapping_add(auipc_imm as u32)
            .wrapping_add_signed(addi_imm);
        let annotation =
            if let Some((sym_name, offset)) = find_closest_symbol(target_addr, symbol_list) {
                if offset == 0 {
                    format!(" -> {:#010x} <{}>", target_addr, sym_name)
                } else {
                    format!(" -> {:#010x} <{}+{}>", target_addr, sym_name, offset)
                }
            } else {
                format!(" -> {:#010x}", target_addr)
            };
        return Some(annotation);
    }
    None
}

fn resolve_auipc_addi_annotation(
    addr: u32,
    instr: &Instruction,
    bus: &Bus,
    symbol_list: &[(u32, String)],
) -> Option<String> {
    if let Instruction::addi { rs1, imm, .. } = instr
        && *rs1 != 0
    {
        let prev_addr = addr.wrapping_sub(4);
        if let Ok(prev_raw) = bus.read_u32(prev_addr, Permissions::RO)
            && let Some(prev_instr) = sim::instruction::parse(prev_raw)
        {
            return annotate_auipc_addi(prev_addr, prev_instr, *rs1, *imm, symbol_list);
        }
    }
    None
}

fn parse_mem_type(s: &str) -> Option<MemType> {
    let s = s.trim().to_lowercase();
    let mut size = None;
    let mut signed = false;
    let mut unsigned = false;
    let mut num_str = String::new();

    for ch in s.chars() {
        if ch.is_ascii_digit() {
            num_str.push(ch);
        } else {
            match ch {
                'b' => {
                    if size.is_some() {
                        return None;
                    }
                    size = Some(MemSize::Byte);
                }
                'h' => {
                    if size.is_some() {
                        return None;
                    }
                    size = Some(MemSize::Half);
                }
                'w' => {
                    if size.is_some() {
                        return None;
                    }
                    size = Some(MemSize::Word);
                }
                'u' => {
                    if signed || unsigned {
                        return None;
                    }
                    unsigned = true;
                }
                's' => {
                    if signed || unsigned {
                        return None;
                    }
                    signed = true;
                }
                _ => return None,
            }
        }
    }

    let size = size?;
    let count = if num_str.is_empty() {
        1
    } else {
        num_str.parse::<usize>().ok()?
    };

    if count == 0 {
        return None;
    }

    Some(MemType {
        size,
        signed,
        count,
    })
}

fn print_memory_val(addr: u32, mtype: &MemType, bus: &Bus) {
    let perms = Permissions::RO;
    match mtype.size {
        MemSize::Word => match bus.read_u32(addr, perms) {
            Ok(val) => {
                let dec_str = if mtype.signed {
                    (val as i32).to_string()
                } else {
                    val.to_string()
                };
                let hex_str = format!("{:#010x}", val);
                let bin_str = format!("{:032b}", val);
                println!(
                    "*{:#010x}: {:<10}    {:>11}    {}",
                    addr, hex_str, dec_str, bin_str
                );
            }
            Err(e) => println!("*{:#010x}: <read error: {:?}>", addr, e),
        },
        MemSize::Half => match bus.read_u16(addr, perms) {
            Ok(val) => {
                let dec_str = if mtype.signed {
                    (val as i16 as i32).to_string()
                } else {
                    val.to_string()
                };
                let hex_str = format!("{:#06x}", val);
                let bin_str = format!("{:016b}", val);
                println!(
                    "*{:#010x}: {:<10}    {:>11}    {}",
                    addr, hex_str, dec_str, bin_str
                );
            }
            Err(e) => println!("*{:#010x}: <read error: {:?}>", addr, e),
        },
        MemSize::Byte => match bus.read_u8(addr, perms) {
            Ok(val) => {
                let dec_str = if mtype.signed {
                    (val as i8 as i32).to_string()
                } else {
                    val.to_string()
                };
                let hex_str = format!("{:#04x}", val);
                let bin_str = format!("{:08b}", val);
                println!(
                    "*{:#010x}: {:<10}    {:>11}    {}",
                    addr, hex_str, dec_str, bin_str
                );
            }
            Err(e) => println!("*{:#010x}: <read error: {:?}>", addr, e),
        },
    }
}

static DEBUG_RUNNING: AtomicBool = AtomicBool::new(false);
static DEBUG_INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn sigint_handler(_sig: i32) {
    if DEBUG_RUNNING.load(Ordering::Relaxed) {
        if DEBUG_INTERRUPTED.swap(true, Ordering::Relaxed) {
            process::exit(130);
        }
    } else {
        process::exit(130);
    }
}

unsafe extern "C" {
    fn signal(sig: i32, handler: extern "C" fn(i32)) -> usize;
}

const SIGINT: i32 = 2;

fn execute_debug(cfg: &RunConfig) -> Result<(), String> {
    unsafe {
        signal(SIGINT, sigint_handler);
    }

    let path = cfg
        .program_path
        .as_deref()
        .ok_or_else(|| "missing binary program to debug".to_string())?;

    let bytes = fs::read(path).map_err(|e| format!("failed to read file '{}': {}", path, e))?;

    if bytes.is_empty() {
        return Err("program file is empty".to_string());
    }

    let (mut bus, flash_origin) = create_bus(cfg, Some(&bytes))?;
    let mut cpu = CPU::new();
    let mut breakpoints = HashSet::new();
    let mut last_cmd = String::new();
    let mut cycles_executed = 0u64;

    let print_pc = |cpu: &CPU| {
        println!("PC: {:#010x}", cpu.get_pc());
    };

    let print_regions = |bus: &Bus| {
        print!("{}", bus.to_linker_script());
    };

    let print_regs = |cpu: &CPU| {
        let regs = cpu.get_registers();
        for (i, &val) in regs.iter().enumerate() {
            print!("{:>2}: {:#010x}    ", i, val);
            if i % 4 == 3 {
                println!();
            }
        }
    };

    let print_reg = |cpu: &CPU, reg: usize| {
        if reg >= 32 {
            println!("Invalid reg {} (must be 0-31)", reg);
            return;
        }
        let value = cpu.read_reg(reg);
        println!(
            "{:<2}: {:#010x}    {:>11}    {:032b}",
            reg, value, value, value
        );
    };

    let is_elf = bytes.starts_with(b"\x7fELF");
    let elf_file_path = cfg
        .elf_path
        .as_deref()
        .or_else(|| if is_elf { Some(path) } else { None });

    let symbols = if let Some(elf_file) = elf_file_path {
        match load_symbols_from_elf(elf_file) {
            Ok(syms) => {
                println!("Loaded {} symbols from '{}'", syms.len(), elf_file);
                syms
            }
            Err(e) => {
                eprintln!("Warning: failed to load symbols from '{}': {}", elf_file, e);
                HashMap::new()
            }
        }
    } else {
        HashMap::new()
    };

    let elf_entry = if is_elf {
        object::read::elf::ElfFile32::<object::Endianness>::parse(&bytes[..])
            .ok()
            .map(|elf| {
                use object::read::elf::FileHeader;
                elf.elf_header().e_entry(elf.endian()) as u32
            })
    } else {
        None
    };

    let mut symbol_list: Vec<(u32, String)> =
        symbols.iter().map(|(k, v)| (*v, k.clone())).collect();
    symbol_list.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let entry_pc = cfg.entry.or(elf_entry).unwrap_or_else(|| {
        symbols
            .get("__sseocb_i_entry")
            .or_else(|| symbols.get("__sseocb_native_entry"))
            .or_else(|| symbols.get("_start"))
            .or_else(|| symbols.get("main"))
            .copied()
            .unwrap_or(flash_origin)
    });
    cpu.set_pc(entry_pc);

    println!("Debugger: loaded '{}' ({} bytes)", path, bytes.len());
    print_pc(&cpu);
    print_regions(&bus);
    loop {
        print!("(dbg) ");
        let _ = io::stdout().flush();

        let mut line = String::new();
        if io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
            break; // EOF
        }

        let trimmed = line.trim();
        let cmd_str = if trimmed.is_empty() {
            last_cmd // Repeat previous command on empty Enter
        } else {
            trimmed.to_string()
        };
        last_cmd = cmd_str.to_string();

        let parts: Vec<&str> = cmd_str.split_whitespace().collect();
        if parts.is_empty() {
            continue;
        }

        match parts[0] {
            "help" | "h" | "?" => {
                println!("Debugger commands:");
                println!("  h, help, ?                 Show this help message");
                println!("  pc                         Print current PC");
                println!("  regions                    Print memory bus regions and layout");
                println!(
                    "  r [reg...]                 Print all registers, or specific registers (e.g. 'r x1 2')"
                );
                println!("  rw <reg> <val>             Write register (e.g. 'rw x2 0x301f80')");
                println!("  m <type> <addr...>         Read memory at address/symbol expression");
                println!(
                    "                             Type format: [w|h|b][u|s][count], e.g. 'wu4', 'ws', 'b16'"
                );
                println!(
                    "                             Expressions: '$<sym>', '$<sym>+offset', '0x1000', '$pc+4'"
                );
                println!(
                    "  mw <len> <addr> <val>      Write memory (len: w/h/b, e.g. 'mw w $_sdata 0x1234')"
                );
                println!(
                    "  i [count] [addr]           Disassemble instructions (e.g. 'i', 'i 10', 'i 5 $entry')"
                );
                println!(
                    "  b [addr]                   Set/toggle breakpoint (e.g. 'b', 'b $main', 'b $entry+8')"
                );
                println!("  s                          Single step one instruction");
                println!(
                    "  c                          Continue execution until breakpoint or halt"
                );
                println!("  cycles                     Print total cycles executed so far");
                println!(
                    "  sym, symbols [name]        List loaded ELF symbols, or look up specific symbol"
                );
                println!(
                    "  loc [addr | imm_u imm_i]   Find symbol: 1 arg = 32-bit addr, 2 args = auipc+addi immediates"
                );
                println!("  end                        Exit debugger");
            }
            "end" => {
                println!("Stopped");
                break;
            }
            "pc" => {
                print_pc(&cpu);
            }
            "regions" => {
                print_regions(&bus);
            }
            "r" => {
                if parts.len() == 1 {
                    print_regs(&cpu);
                } else {
                    for reg in &parts[1..] {
                        let reg_str = reg
                            .strip_prefix('x')
                            .or_else(|| reg.strip_prefix('X'))
                            .unwrap_or(reg);
                        let Ok(index) = reg_str.parse::<usize>() else {
                            println!("Invalid reg: '{}'", reg);
                            continue;
                        };
                        print_reg(&cpu, index);
                    }
                }
            }
            "rw" => {
                if parts.len() < 3 {
                    println!("Usage: rw <reg> <value>");
                } else {
                    let reg_str = parts[1]
                        .strip_prefix('x')
                        .or_else(|| parts[1].strip_prefix('X'))
                        .unwrap_or(parts[1]);
                    let Ok(index) = reg_str.parse::<usize>() else {
                        println!("Invalid reg: '{}'", parts[1]);
                        continue;
                    };
                    if index >= 32 {
                        println!("Invalid reg {} (must be 0-31)", index);
                        continue;
                    }
                    let Some(val) = parse_number(parts[2]) else {
                        println!("Invalid value: '{}'", parts[2]);
                        continue;
                    };
                    cpu.write_reg(index, val);
                    print_reg(&cpu, index);
                }
            }
            "m" => {
                if parts.len() < 3 {
                    println!("Usage: m <type> <address1> [address2 ...]");
                } else {
                    let Some(mtype) = parse_mem_type(parts[1]) else {
                        println!(
                            "Invalid type '{}'. Use combination of length (w/h/b), sign (u/s), and optional count (e.g. wu16, ws4, hu8, b32)",
                            parts[1]
                        );
                        continue;
                    };
                    let step_bytes = match mtype.size {
                        MemSize::Word => 4u32,
                        MemSize::Half => 2u32,
                        MemSize::Byte => 1u32,
                    };
                    let addr_args = combine_expr_tokens(&parts[2..]);
                    for addr_str in &addr_args {
                        match parse_expr(addr_str, &symbols, cpu.get_pc()) {
                            Ok(base_addr) => {
                                for i in 0..mtype.count {
                                    let curr_addr = base_addr.wrapping_add(i as u32 * step_bytes);
                                    print_memory_val(curr_addr, &mtype, &bus);
                                }
                            }
                            Err(e) => {
                                println!("Invalid address '{}': {}", addr_str, e);
                            }
                        }
                    }
                }
            }
            "mw" => {
                let mw_args = combine_expr_tokens(&parts[2..]);
                if parts.len() < 4 || mw_args.len() < 2 {
                    println!("Usage: mw <length> <address> <value>");
                } else {
                    let len_str = parts[1].to_lowercase();
                    let addr_str = &mw_args[0];
                    let val_str = &mw_args[1];

                    let addr = match parse_expr(addr_str, &symbols, cpu.get_pc()) {
                        Ok(a) => a,
                        Err(e) => {
                            println!("Invalid address '{}': {}", addr_str, e);
                            continue;
                        }
                    };
                    let val = match parse_expr(val_str, &symbols, cpu.get_pc()) {
                        Ok(v) => v,
                        Err(e) => {
                            println!("Invalid value '{}': {}", val_str, e);
                            continue;
                        }
                    };

                    match len_str.as_str() {
                        "w" => match bus.write_u32(addr, val) {
                            Ok(()) => print_memory_val(
                                addr,
                                &MemType {
                                    size: MemSize::Word,
                                    signed: false,
                                    count: 1,
                                },
                                &bus,
                            ),
                            Err(e) => println!("Memory write error at {:#010x}: {:?}", addr, e),
                        },
                        "h" => match bus.write_u16(addr, val as u16) {
                            Ok(()) => print_memory_val(
                                addr,
                                &MemType {
                                    size: MemSize::Half,
                                    signed: false,
                                    count: 1,
                                },
                                &bus,
                            ),
                            Err(e) => println!("Memory write error at {:#010x}: {:?}", addr, e),
                        },
                        "b" => match bus.write_u8(addr, val as u8) {
                            Ok(()) => print_memory_val(
                                addr,
                                &MemType {
                                    size: MemSize::Byte,
                                    signed: false,
                                    count: 1,
                                },
                                &bus,
                            ),
                            Err(e) => println!("Memory write error at {:#010x}: {:?}", addr, e),
                        },
                        _ => println!(
                            "Invalid length '{}'. Expected 'w' (word), 'h' (halfword), or 'b' (byte)",
                            parts[1]
                        ),
                    }
                }
            }
            "i" => {
                let (n, center_addr) = if parts.len() == 1 {
                    (0, cpu.get_pc())
                } else if parts.len() == 2 {
                    let arg = parts[1];
                    if arg.starts_with('$')
                        || symbols.contains_key(arg)
                        || arg.starts_with("0x")
                        || arg.starts_with("0X")
                        || arg.contains('+')
                        || arg.contains('-')
                    {
                        match parse_expr(arg, &symbols, cpu.get_pc()) {
                            Ok(addr) => (0, addr),
                            Err(e) => {
                                println!("Invalid address '{}': {}", arg, e);
                                continue;
                            }
                        }
                    } else if let Some(c) = parse_number(arg) {
                        (c as i64, cpu.get_pc())
                    } else {
                        match parse_expr(arg, &symbols, cpu.get_pc()) {
                            Ok(addr) => (0, addr),
                            Err(_) => {
                                println!("Invalid count or address: '{}'", arg);
                                continue;
                            }
                        }
                    }
                } else {
                    let combined = combine_expr_tokens(&parts[1..]);
                    if combined.len() >= 2 {
                        if let Some(c) = parse_number(&combined[0]) {
                            match parse_expr(&combined[1], &symbols, cpu.get_pc()) {
                                Ok(addr) => (c as i64, addr),
                                Err(e) => {
                                    println!("Invalid address '{}': {}", combined[1], e);
                                    continue;
                                }
                            }
                        } else if let Some(c) = parse_number(&combined[1]) {
                            match parse_expr(&combined[0], &symbols, cpu.get_pc()) {
                                Ok(addr) => (c as i64, addr),
                                Err(e) => {
                                    println!("Invalid address '{}': {}", combined[0], e);
                                    continue;
                                }
                            }
                        } else {
                            println!(
                                "Invalid count or address in 'i {} {}'",
                                combined[0], combined[1]
                            );
                            continue;
                        }
                    } else if combined.len() == 1 {
                        match parse_expr(&combined[0], &symbols, cpu.get_pc()) {
                            Ok(addr) => (0, addr),
                            Err(e) => {
                                println!("Invalid address '{}': {}", combined[0], e);
                                continue;
                            }
                        }
                    } else {
                        println!("Invalid instruction arguments: '{}'", parts[1..].join(" "));
                        continue;
                    }
                };

                let count = if n == 0 { 1 } else { n.max(1) as usize };
                let mut addr = center_addr;
                for _ in 0..count {
                    let has_bp = breakpoints.contains(&addr);
                    let is_curr = addr == cpu.get_pc();
                    let prefix = match (has_bp, is_curr) {
                        (true, true) => "b>",
                        (false, true) => "->",
                        (true, false) => "b ",
                        (false, false) => "  ",
                    };
                    let sym_tag = if let Some((sym_name, offset_sym)) =
                        find_closest_symbol(addr, &symbol_list)
                    {
                        format!(" <{}+{}>", sym_name, offset_sym)
                    } else {
                        String::new()
                    };

                    if addr & 1 != 0 {
                        println!(
                            "{}{:#010x}{}: <unaligned instruction address>",
                            prefix, addr, sym_tag
                        );
                        break;
                    }

                    match bus.read_u16(addr, Permissions::RO) {
                        Ok(low16) => {
                            if sim::instruction::is_compressed(low16 as u8) {
                                match sim::instruction::expand_compressed(low16) {
                                    Some(raw32) => match sim::instruction::parse(raw32) {
                                        Some(instr) => {
                                            println!(
                                                "{}{:#010x}{}: {}",
                                                prefix, addr, sym_tag, instr
                                            );
                                        }
                                        None => {
                                            println!(
                                                "{}{:#010x}{}: <unknown compressed: {:#06x}>",
                                                prefix, addr, sym_tag, low16
                                            );
                                        }
                                    },
                                    None => {
                                        println!(
                                            "{}{:#010x}{}: <unknown compressed: {:#06x}>",
                                            prefix, addr, sym_tag, low16
                                        );
                                    }
                                }
                                addr = addr.wrapping_add(2);
                            } else {
                                match bus.read_u16(addr.wrapping_add(2), Permissions::RO) {
                                    Ok(high16) => {
                                        let raw32 = (low16 as u32) | ((high16 as u32) << 16);
                                        match sim::instruction::parse(raw32) {
                                            Some(instr) => {
                                                let annotation = resolve_auipc_addi_annotation(
                                                    addr,
                                                    &instr,
                                                    &bus,
                                                    &symbol_list,
                                                )
                                                .unwrap_or_default();
                                                println!(
                                                    "{}{:#010x}{}: {}{}",
                                                    prefix, addr, sym_tag, instr, annotation
                                                );
                                            }
                                            None => {
                                                println!(
                                                    "{}{:#010x}{}: <unknown instruction: {:#010x}>",
                                                    prefix, addr, sym_tag, raw32
                                                );
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        println!(
                                            "{}{:#010x}{}: <read error: {:?}>",
                                            prefix, addr, sym_tag, e
                                        );
                                    }
                                }
                                addr = addr.wrapping_add(4);
                            }
                        }
                        Err(e) => {
                            println!("{}{:#010x}{}: <read error: {:?}>", prefix, addr, sym_tag, e);
                            break;
                        }
                    }
                }
            }
            "b" => {
                let addr = if parts.len() > 1 {
                    let b_args = combine_expr_tokens(&parts[1..]);
                    let expr_str = if b_args.is_empty() {
                        parts[1].to_string()
                    } else {
                        b_args[0].clone()
                    };
                    match parse_expr(&expr_str, &symbols, cpu.get_pc()) {
                        Ok(a) => a,
                        Err(e) => {
                            println!("Invalid address '{}': {}", expr_str, e);
                            continue;
                        }
                    }
                } else {
                    cpu.get_pc()
                };

                if breakpoints.contains(&addr) {
                    breakpoints.remove(&addr);
                    println!("Breakpoint removed at {:#010x}", addr);
                } else {
                    breakpoints.insert(addr);
                    println!("Breakpoint set at {:#010x}", addr);
                }
            }
            "sym" | "symbols" => {
                if parts.len() == 1 {
                    if symbols.is_empty() {
                        println!("No symbols loaded (use --elf <path>)");
                    } else {
                        let mut list: Vec<(&String, &u32)> = symbols.iter().collect();
                        list.sort_by_key(|(name, addr)| (*addr, *name));
                        for (name, addr) in list {
                            println!("{:#010x} {}", addr, name);
                        }
                    }
                } else {
                    for name in &parts[1..] {
                        let clean = name.strip_prefix('$').unwrap_or(name);
                        if let Some(&addr) = symbols.get(clean) {
                            println!("{:#010x} {}", addr, clean);
                        } else if let Ok(addr) = parse_expr(name, &symbols, cpu.get_pc()) {
                            if let Some((sym_name, offset)) =
                                find_closest_symbol(addr, &symbol_list)
                            {
                                println!("{:#010x}: <{}+{}>", addr, sym_name, offset);
                            } else {
                                println!("{:#010x}: no preceding symbol found", addr);
                            }
                        } else {
                            println!("Symbol '{}' not found", name);
                        }
                    }
                }
            }
            "loc" | "closest" | "lookup" => {
                if symbols.is_empty() {
                    println!("No symbols loaded (use --elf <path>)");
                    continue;
                }
                match resolve_loc_addr(&parts[1..], &symbols, cpu.get_pc(), &symbol_list) {
                    Ok(addr) => {
                        if let Some((sym_name, offset)) = find_closest_symbol(addr, &symbol_list) {
                            println!("{:#010x}: <{}+{}>", addr, sym_name, offset);
                        } else {
                            println!("{:#010x}: no preceding symbol found", addr);
                        }
                    }
                    Err(e) => {
                        println!("Invalid loc arguments: {}", e);
                    }
                }
            }
            "cycles" => {
                println!("Cycles executed: {}", cycles_executed);
            }
            "s" => {
                if let Ok((Instruction::ebreak, step)) = cpu.fetch_with_step(&bus) {
                    cpu.set_pc(cpu.get_pc().wrapping_add(step));
                }
                match cpu.step(&mut bus) {
                    Ok(_) => {
                        cycles_executed += 1;
                        let pc = cpu.get_pc();
                        if breakpoints.contains(&pc) {
                            println!("breakpoint {:#010x}", pc);
                        } else {
                            print_pc(&cpu);
                        }
                    }
                    Err(e) => {
                        if e == Error::Ebreak && cfg.stats {
                            println!("Cycles executed before ebreak: {}", cycles_executed);
                        }
                        println!("Halted: {:?}", e);
                        print_pc(&cpu);
                    }
                }
            }
            "c" => {
                DEBUG_INTERRUPTED.store(false, Ordering::Relaxed);
                DEBUG_RUNNING.store(true, Ordering::Relaxed);
                if let Ok((Instruction::ebreak, step)) = cpu.fetch_with_step(&bus) {
                    cpu.set_pc(cpu.get_pc().wrapping_add(step));
                }
                loop {
                    if DEBUG_INTERRUPTED.load(Ordering::Relaxed) {
                        println!("\nInterrupted at {:#010x}", cpu.get_pc());
                        if let Some((sym_name, offset)) =
                            find_closest_symbol(cpu.get_pc(), &symbol_list)
                        {
                            println!("At: <{}+{}>", sym_name, offset);
                        }
                        break;
                    }
                    match cpu.step(&mut bus) {
                        Ok(_) => {
                            cycles_executed += 1;
                            let pc = cpu.get_pc();
                            if breakpoints.contains(&pc) {
                                println!("breakpoint {:#010x}", pc);
                                break;
                            }
                        }
                        Err(e) => {
                            if e == Error::Ebreak && cfg.stats {
                                println!("Cycles executed before ebreak: {}", cycles_executed);
                            }
                            println!("Halted: {:?}", e);
                            print_pc(&cpu);
                            break;
                        }
                    }
                }
                DEBUG_RUNNING.store(false, Ordering::Relaxed);
                DEBUG_INTERRUPTED.store(false, Ordering::Relaxed);
            }
            _ => {}
        }
    }
    Ok(())
}

fn run_accept(path: &str) -> Result<usize, String> {
    let bytes = fs::read(path).map_err(|e| format!("failed to read file '{}': {}", path, e))?;

    if bytes.is_empty() {
        return Err("file is empty".to_string());
    }

    if bytes.len() % 2 != 0 {
        return Err(format!(
            "file size ({} bytes) is not a multiple of 2 bytes",
            bytes.len()
        ));
    }

    let mut count = 0;
    let mut offset = 0;
    while offset < bytes.len() {
        if offset + 2 > bytes.len() {
            return Err(format!(
                "truncated instruction at byte offset {:#010x}",
                offset
            ));
        }
        let low16 = u16::from_le_bytes([bytes[offset], bytes[offset + 1]]);
        if sim::instruction::is_compressed(low16 as u8) {
            match sim::instruction::expand_compressed(low16) {
                Some(raw32) => match sim::instruction::parse(raw32) {
                    Some(_) => {
                        count += 1;
                        offset += 2;
                    }
                    None => {
                        return Err(format!(
                            "rejected instruction at byte offset {:#010x}: {:#010x}",
                            offset, low16 as u32
                        ));
                    }
                },
                None => {
                    return Err(format!(
                        "rejected instruction at byte offset {:#010x}: {:#010x}",
                        offset, low16 as u32
                    ));
                }
            }
        } else {
            if offset + 4 > bytes.len() {
                return Err(format!(
                    "truncated 32-bit instruction at byte offset {:#010x}",
                    offset
                ));
            }
            let raw32 = u32::from_le_bytes([
                bytes[offset],
                bytes[offset + 1],
                bytes[offset + 2],
                bytes[offset + 3],
            ]);
            match sim::instruction::parse(raw32) {
                Some(_) => {
                    count += 1;
                    offset += 4;
                }
                None => {
                    return Err(format!(
                        "rejected instruction at byte offset {:#010x}: {:#010x}",
                        offset, raw32
                    ));
                }
            }
        }
    }

    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_number() {
        assert_eq!(parse_number("0x1000"), Some(0x1000));
        assert_eq!(parse_number("16"), Some(16));
        assert_eq!(parse_number("-4"), Some(0u32.wrapping_sub(4)));
        assert_eq!(parse_number("-0x10"), Some(0u32.wrapping_sub(0x10)));
        assert_eq!(parse_number("0b1010"), Some(10));
        assert_eq!(parse_number("invalid"), None);
    }

    #[test]
    fn test_parse_expr_symbols_and_arithmetic() {
        let mut symbols = HashMap::new();
        symbols.insert("main".to_string(), 0x100448);
        symbols.insert("_g_stack_top".to_string(), 0x301f80);
        let pc = 0x100000;

        assert_eq!(parse_expr("$main", &symbols, pc), Ok(0x100448));
        assert_eq!(parse_expr("$main+16", &symbols, pc), Ok(0x100458));
        assert_eq!(parse_expr("$main-4", &symbols, pc), Ok(0x100444));
        assert_eq!(parse_expr("$main + 16", &symbols, pc), Ok(0x100458));
        assert_eq!(parse_expr("$main - 0x10", &symbols, pc), Ok(0x100438));
        assert_eq!(
            parse_expr("$_g_stack_top - 128", &symbols, pc),
            Ok(0x301f00)
        );
        assert_eq!(parse_expr("$pc + 4", &symbols, pc), Ok(0x100004));
        assert_eq!(parse_expr("main+16", &symbols, pc), Ok(0x100458));
        assert_eq!(parse_expr("0x1000 + 4", &symbols, pc), Ok(0x1004));
        assert!(parse_expr("$unknown", &symbols, pc).is_err());
        assert!(parse_expr("$main+", &symbols, pc).is_err());
    }

    #[test]
    fn test_combine_expr_tokens() {
        assert_eq!(combine_expr_tokens(&["$main+16"]), vec!["$main+16"]);
        assert_eq!(combine_expr_tokens(&["$main", "+", "16"]), vec!["$main+16"]);
        assert_eq!(
            combine_expr_tokens(&["$main", "+", "4", "0x1234"]),
            vec!["$main+4", "0x1234"]
        );
        assert_eq!(
            combine_expr_tokens(&["0x1000", "0x2000"]),
            vec!["0x1000", "0x2000"]
        );
    }

    #[test]
    fn test_find_closest_symbol() {
        let symbol_list = vec![
            (0x100000, "__wrap_main".to_string()),
            (0x100000, "main".to_string()),
            (0x100448, "__sseocb_i_entry".to_string()),
        ];

        assert_eq!(
            find_closest_symbol(0x100448, &symbol_list),
            Some(("__sseocb_i_entry", 0))
        );
        assert_eq!(
            find_closest_symbol(0x10044c, &symbol_list),
            Some(("__sseocb_i_entry", 4))
        );
        assert_eq!(
            find_closest_symbol(0x100000, &symbol_list),
            Some(("main", 0))
        );
        assert_eq!(
            find_closest_symbol(0x100004, &symbol_list),
            Some(("main", 4))
        );
        assert_eq!(find_closest_symbol(0x000000, &symbol_list), None);
    }

    #[test]
    fn test_resolve_loc_addr() {
        let mut symbols = HashMap::new();
        symbols.insert("__sseocb_i_entry".to_string(), 0x100448);
        symbols.insert("_g_stack_top".to_string(), 0x301f80);
        symbols.insert("_i_stack_top".to_string(), 0x302000);
        let symbol_list = vec![
            (0x100448, "__sseocb_i_entry".to_string()),
            (0x301f80, "_g_stack_top".to_string()),
            (0x302000, "_i_stack_top".to_string()),
        ];
        let pc = 0x100448;

        // 0 arguments -> defaults to PC
        assert_eq!(
            resolve_loc_addr(&[], &symbols, pc, &symbol_list),
            Ok(0x100448)
        );

        // 1 argument -> direct address or expression
        assert_eq!(
            resolve_loc_addr(&["0x301f80"], &symbols, pc, &symbol_list),
            Ok(0x301f80)
        );
        assert_eq!(
            resolve_loc_addr(&["$__sseocb_i_entry+8"], &symbols, pc, &symbol_list),
            Ok(0x100450)
        );

        // 2 arguments -> auipc imm (shifted) + addi imm
        assert_eq!(
            resolve_loc_addr(&["2105344", "-1224"], &symbols, pc, &symbol_list),
            Ok(0x301f80)
        );
        assert_eq!(
            resolve_loc_addr(&["0x202000", "-1224"], &symbols, pc, &symbol_list),
            Ok(0x301f80)
        );

        // 2 arguments -> auipc imm (unshifted 20-bit) + addi imm
        assert_eq!(
            resolve_loc_addr(&["0x202", "-1224"], &symbols, pc, &symbol_list),
            Ok(0x301f80)
        );

        // 2 arguments with spaces around minus
        assert_eq!(
            resolve_loc_addr(&["2105344", "-", "1224"], &symbols, pc, &symbol_list),
            Ok(0x301f80)
        );

        // trailing commas
        assert_eq!(
            resolve_loc_addr(&["2105344,", "-1224"], &symbols, pc, &symbol_list),
            Ok(0x301f80)
        );
    }

    #[test]
    fn test_annotate_auipc_addi() {
        let symbol_list = vec![
            (0x100000, "main".to_string()),
            (0x301f80, "_g_stack_top".to_string()),
        ];

        // Exact match (offset == 0)
        let prev_instr = Instruction::auipc {
            rd: 2,
            imm: 2105344,
        };
        let ann = annotate_auipc_addi(0x100400, prev_instr, 2, -1152, &symbol_list);
        assert_eq!(ann, Some(" -> 0x00301f80 <_g_stack_top>".to_string()));

        // Offset > 0
        let ann_off = annotate_auipc_addi(0x100400, prev_instr, 2, -1148, &symbol_list);
        assert_eq!(ann_off, Some(" -> 0x00301f84 <_g_stack_top+4>".to_string()));

        // No symbols
        let ann_nosym = annotate_auipc_addi(0x100400, prev_instr, 2, -1152, &[]);
        assert_eq!(ann_nosym, Some(" -> 0x00301f80".to_string()));

        // Mismatched register (auipc rd: 2, addi rs1: 3)
        let ann_mismatch = annotate_auipc_addi(0x100400, prev_instr, 3, -1152, &symbol_list);
        assert_eq!(ann_mismatch, None);

        // Register x0 (rs1: 0)
        let ann_x0 = annotate_auipc_addi(
            0x100400,
            Instruction::auipc {
                rd: 0,
                imm: 2105344,
            },
            0,
            -1152,
            &symbol_list,
        );
        assert_eq!(ann_x0, None);

        // Non-auipc previous instruction
        let prev_lui = Instruction::lui {
            rd: 2,
            imm: 0x200000,
        };
        let ann_lui = annotate_auipc_addi(0x100400, prev_lui, 2, -1152, &symbol_list);
        assert_eq!(ann_lui, None);
    }

    #[test]
    fn test_parse_run_args_stats() {
        let args = vec![
            "--memory-ld".to_string(),
            "mem.ld".to_string(),
            "--stats".to_string(),
            "prog.bin".to_string(),
        ];
        let cfg = parse_run_args(&args).unwrap();
        assert!(cfg.stats);
        assert_eq!(cfg.memory_ld, Some("mem.ld".to_string()));
        assert_eq!(cfg.program_path, Some("prog.bin".to_string()));

        let args2 = vec!["prog.bin".to_string(), "--stats=true".to_string()];
        let cfg2 = parse_run_args(&args2).unwrap();
        assert!(cfg2.stats);

        let args3 = vec!["prog.bin".to_string(), "--stats=false".to_string()];
        let cfg3 = parse_run_args(&args3).unwrap();
        assert!(!cfg3.stats);

        let args4 = vec!["prog.bin".to_string()];
        let cfg4 = parse_run_args(&args4).unwrap();
        assert!(!cfg4.stats);
    }

    #[test]
    fn test_parse_run_args_profile2() {
        let args = vec![
            "--memory-ld".to_string(),
            "mem.ld".to_string(),
            "--profile2".to_string(),
            "out.dot".to_string(),
            "prog.bin".to_string(),
        ];
        let cfg = parse_run_args(&args).unwrap();
        assert_eq!(cfg.profile2_path, Some("out.dot".to_string()));

        let args2 = vec![
            "--memory-ld".to_string(),
            "mem.ld".to_string(),
            "--profile2=graph.json".to_string(),
            "prog.bin".to_string(),
        ];
        let cfg2 = parse_run_args(&args2).unwrap();
        assert_eq!(cfg2.profile2_path, Some("graph.json".to_string()));

        // Invalid extension
        let args_bad_ext = vec![
            "--profile2".to_string(),
            "out.txt".to_string(),
            "prog.bin".to_string(),
        ];
        assert!(parse_run_args(&args_bad_ext).is_err());

        // Missing value
        let args_missing = vec!["--profile2".to_string()];
        assert!(parse_run_args(&args_missing).is_err());
    }

    #[test]
    fn test_profile2_tracker_logic() {
        let sections = vec![
            ExecSection {
                name: ".text._start".to_string(),
                addr: 0x1000,
                size: 0x100,
            },
            ExecSection {
                name: ".text.foo".to_string(),
                addr: 0x1100,
                size: 0x100,
            },
            ExecSection {
                name: ".text.bar".to_string(),
                addr: 0x1200,
                size: 0x100,
            },
        ];
        let mut tracker = Profile2Tracker {
            sections,
            self_counts: vec![0; 3],
            call_edges: HashMap::new(),
            jump_edges: HashMap::new(),
            stack: Vec::new(),
        };

        let dummy_instr = Instruction::addi {
            rd: 0,
            rs1: 0,
            imm: 0,
        };
        let call_instr = Instruction::jal { rd: 1, imm: 0x100 };
        let ret_instr = Instruction::jalr {
            rd: 0,
            rs1: 1,
            imm: 0,
        };
        let jump_instr = Instruction::jal { rd: 0, imm: 0x100 };

        // 1. Step within _start (0x1000 -> 0x1004)
        tracker.on_step(0x1000, 0x1004, 4, &dummy_instr);
        assert_eq!(tracker.self_counts[0], 1);

        // 2. _start (0x1004) calls foo (0x1100), expected return 0x1008
        tracker.on_step(0x1004, 0x1100, 4, &call_instr);
        assert_eq!(tracker.stack.len(), 1);
        assert_eq!(tracker.stack[0].from_sec, 0);
        assert_eq!(tracker.stack[0].to_sec, 1);
        assert_eq!(tracker.stack[0].expected_return_pc, 0x1008);

        // 3. Step within foo (0x1100 -> 0x1104)
        tracker.on_step(0x1100, 0x1104, 4, &dummy_instr);
        assert_eq!(tracker.self_counts[1], 1);

        // 4. foo (0x1104) jumps/tail-calls bar (0x1200) without linking (rd=0)
        tracker.on_step(0x1104, 0x1200, 4, &jump_instr);
        assert_eq!(tracker.stack.len(), 2);

        // 5. bar (0x1200) returns directly to _start at 0x1008
        tracker.on_step(0x1200, 0x1008, 4, &ret_instr);
        // Stack should now be empty:
        // - foo->bar was bypassed, counted as jump
        // - _start->foo returned, counted as call
        // - bar->_start is return, not counted
        assert_eq!(tracker.stack.len(), 0);
        assert_eq!(tracker.call_edges.get(&(0, 1)), Some(&1));
        assert_eq!(tracker.jump_edges.get(&(1, 2)), Some(&1));
        assert_eq!(tracker.call_edges.get(&(2, 0)), None);
        assert_eq!(tracker.jump_edges.get(&(2, 0)), None);

        // 6. Test dot generation
        let dot = tracker.to_dot(10);
        assert!(dot.contains("\".text._start\" [label=\".text._start\\n1 | 10.00%\\n256 B | 33.33%\", style=\"rounded,filled\", fillcolor=\"#ffe6e6\", fontcolor=\"#000000\"];"));
        assert!(dot.contains("\".text.foo\" [label=\".text.foo\\n1 | 10.00%\\n256 B | 33.33%\", style=\"rounded,filled\", fillcolor=\"#ffe6e6\", fontcolor=\"#000000\"];"));
        assert!(dot.contains(
            "\".text._start\" -> \".text.foo\" [style=solid, label=\"1\", fontcolor=\"#000000\"];"
        ));
        assert!(dot.contains(
            "\".text.foo\" -> \".text.bar\" [style=dashed, label=\"1\", fontcolor=\"#000000\"];"
        ));

        // 7. Test json generation
        let json = tracker.to_json(10);
        assert!(json.contains("\"total_cycles\": 10"));
        assert!(json.contains("\"total_size\": 768"));
        assert!(json.contains("\".text._start\":"));
        assert!(json.contains("\"size_percentage\": 0.333333"));
        assert!(json.contains("\"from\": \".text._start\""));
        assert!(json.contains("\"from\": \".text.foo\""));
    }

    #[test]
    fn test_pct_scale_color() {
        assert_eq!(pct_scale_color(0.0), "#ffffff");
        assert_eq!(pct_scale_color(-5.0), "#ffffff");
        assert_eq!(pct_scale_color(50.0), "#ff8080");
        assert_eq!(pct_scale_color(100.0), "#ff0000");
        assert_eq!(pct_scale_color(150.0), "#ff0000");
    }
}
