use rv32_isa::{Instruction, expand_compressed, is_compressed, parse};
use serde::Serialize;
use std::env;
use std::error::Error;
use std::fs;

#[derive(Debug, Serialize)]
struct InstructionEntry {
    id: u8,
    name: &'static str,
    rd: Option<usize>,
    rs1: Option<usize>,
    rs2: Option<usize>,
    shamt: Option<u32>,
    imm: Option<i32>,
    is_compressed: bool,
    compressed_raw: Option<u16>,
}

fn instr_to_entry(is_comp: bool, comp_raw: Option<u16>, instr: Instruction) -> InstructionEntry {
    match instr {
        Instruction::lui { rd, imm } => InstructionEntry {
            id: 0,
            name: "lui",
            rd: Some(rd),
            rs1: None,
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::auipc { rd, imm } => InstructionEntry {
            id: 1,
            name: "auipc",
            rd: Some(rd),
            rs1: None,
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::jal { rd, imm } => InstructionEntry {
            id: 2,
            name: "jal",
            rd: Some(rd),
            rs1: None,
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::jalr { rd, rs1, imm } => InstructionEntry {
            id: 3,
            name: "jalr",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::beq { rs1, rs2, imm } => InstructionEntry {
            id: 4,
            name: "beq",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::bne { rs1, rs2, imm } => InstructionEntry {
            id: 5,
            name: "bne",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::blt { rs1, rs2, imm } => InstructionEntry {
            id: 6,
            name: "blt",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::bge { rs1, rs2, imm } => InstructionEntry {
            id: 7,
            name: "bge",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::bltu { rs1, rs2, imm } => InstructionEntry {
            id: 8,
            name: "bltu",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::bgeu { rs1, rs2, imm } => InstructionEntry {
            id: 9,
            name: "bgeu",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::lb { rd, rs1, imm } => InstructionEntry {
            id: 10,
            name: "lb",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::lh { rd, rs1, imm } => InstructionEntry {
            id: 11,
            name: "lh",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::lw { rd, rs1, imm } => InstructionEntry {
            id: 12,
            name: "lw",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::lbu { rd, rs1, imm } => InstructionEntry {
            id: 13,
            name: "lbu",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::lhu { rd, rs1, imm } => InstructionEntry {
            id: 14,
            name: "lhu",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sb { rs1, rs2, imm } => InstructionEntry {
            id: 15,
            name: "sb",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sh { rs1, rs2, imm } => InstructionEntry {
            id: 16,
            name: "sh",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sw { rs1, rs2, imm } => InstructionEntry {
            id: 17,
            name: "sw",
            rd: None,
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::addi { rd, rs1, imm } => InstructionEntry {
            id: 18,
            name: "addi",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::slti { rd, rs1, imm } => InstructionEntry {
            id: 19,
            name: "slti",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sltiu { rd, rs1, imm } => InstructionEntry {
            id: 20,
            name: "sltiu",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::xori { rd, rs1, imm } => InstructionEntry {
            id: 21,
            name: "xori",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::ori { rd, rs1, imm } => InstructionEntry {
            id: 22,
            name: "ori",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::andi { rd, rs1, imm } => InstructionEntry {
            id: 23,
            name: "andi",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: None,
            imm: Some(imm),
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::slli { rd, rs1, shamt } => InstructionEntry {
            id: 24,
            name: "slli",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: Some(shamt),
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::srli { rd, rs1, shamt } => InstructionEntry {
            id: 25,
            name: "srli",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: Some(shamt),
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::srai { rd, rs1, shamt } => InstructionEntry {
            id: 26,
            name: "srai",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: None,
            shamt: Some(shamt),
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::add { rd, rs1, rs2 } => InstructionEntry {
            id: 27,
            name: "add",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sub { rd, rs1, rs2 } => InstructionEntry {
            id: 28,
            name: "sub",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sll { rd, rs1, rs2 } => InstructionEntry {
            id: 29,
            name: "sll",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::slt { rd, rs1, rs2 } => InstructionEntry {
            id: 30,
            name: "slt",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sltu { rd, rs1, rs2 } => InstructionEntry {
            id: 31,
            name: "sltu",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::xor { rd, rs1, rs2 } => InstructionEntry {
            id: 32,
            name: "xor",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::srl { rd, rs1, rs2 } => InstructionEntry {
            id: 33,
            name: "srl",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::sra { rd, rs1, rs2 } => InstructionEntry {
            id: 34,
            name: "sra",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::or { rd, rs1, rs2 } => InstructionEntry {
            id: 35,
            name: "or",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::and { rd, rs1, rs2 } => InstructionEntry {
            id: 36,
            name: "and",
            rd: Some(rd),
            rs1: Some(rs1),
            rs2: Some(rs2),
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::fence => InstructionEntry {
            id: 37,
            name: "fence",
            rd: None,
            rs1: None,
            rs2: None,
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::ecall => InstructionEntry {
            id: 38,
            name: "ecall",
            rd: None,
            rs1: None,
            rs2: None,
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::ebreak => InstructionEntry {
            id: 39,
            name: "ebreak",
            rd: None,
            rs1: None,
            rs2: None,
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
        Instruction::unimp => InstructionEntry {
            id: 40,
            name: "unimp",
            rd: None,
            rs1: None,
            rs2: None,
            shamt: None,
            imm: None,
            is_compressed: is_comp,
            compressed_raw: comp_raw,
        },
    }
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!("Usage: dump_instructions <input_vP_raw.bin> <output.json>");
        std::process::exit(1);
    }

    let input_path = &args[1];
    let output_path = &args[2];

    let bytes = fs::read(input_path)?;
    let mut entries = Vec::new();
    let mut cursor = 0;
    let mut unparsed_count = 0;

    while cursor < bytes.len() {
        let b0 = bytes[cursor];

        if cursor + 2 > bytes.len() {
            eprintln!("Trailing odd byte at 0x{:08x}", cursor);
            break;
        }

        if is_compressed(b0) {
            let raw16 = u16::from_le_bytes([bytes[cursor], bytes[cursor + 1]]);
            if raw16 == 0 {
                cursor += 2;
                continue;
            }

            match expand_compressed(raw16) {
                Some(raw32) => {
                    cursor += 2;
                    match parse(raw32) {
                        Some(instr) => {
                            entries.push(instr_to_entry(true, Some(raw16), instr));
                        }
                        None => {
                            unparsed_count += 1;
                        }
                    }
                }
                None => {
                    unparsed_count += 1;
                    cursor += 2;
                }
            }
        } else {
            if cursor + 4 > bytes.len() {
                eprintln!("Trailing 2 or 3 bytes at 0x{:08x}", cursor);
                break;
            }

            let raw32 = u32::from_le_bytes([
                bytes[cursor],
                bytes[cursor + 1],
                bytes[cursor + 2],
                bytes[cursor + 3],
            ]);
            cursor += 4;

            if raw32 == 0 {
                continue;
            }

            match parse(raw32) {
                Some(instr) => {
                    entries.push(instr_to_entry(false, None, instr));
                }
                None => {
                    unparsed_count += 1;
                }
            }
        }
    }

    println!(
        "Processed {} bytes: decoded {} instructions, {} unparsed/padding words",
        bytes.len(),
        entries.len(),
        unparsed_count
    );

    let json_file = fs::File::create(output_path)?;
    serde_json::to_writer_pretty(json_file, &entries)?;
    println!("Saved JSON to '{}'", output_path);

    Ok(())
}
