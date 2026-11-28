#![no_std]

pub mod asm;
pub mod bridge;
pub mod decompress;
pub mod int;

use asm::crash;
use decompress::{ChosenDecompressor, Decompressor};
use rvc_transcode::{c_op, decode_op, is_compressed, op};

#[panic_handler]
fn panic(_info: &core::panic::PanicInfo) -> ! {
    bridge::write_guest_reg(10, !0);
    crash();
}

#[inline(always)]
fn is_instr_in_vp(addr: u32) -> bool {
    let g_vpbase = int::g_vpbase();
    let g_vpsize = int::g_vpsize();
    return (addr & 1) == 0 && g_vpbase <= addr && addr - g_vpbase < g_vpsize;
}

#[inline(always)]
fn is_addr_in_vp(addr: u32) -> bool {
    let g_vpbase = int::g_vpbase();
    let g_vpsize = int::g_vpsize();
    return g_vpbase <= addr && addr - g_vpbase < g_vpsize;
}

const fn parse_usize(s: &str) -> usize {
    let bytes = s.as_bytes();
    let mut val = 0;
    let mut i = 0;
    while i < bytes.len() {
        assert!(bytes[i] >= b'0' && bytes[i] <= b'9');
        val = val * 10 + (bytes[i] - b'0') as usize;
        i += 1;
    }
    val
}

const PREFETCH_SIZE: usize = match option_env!("SSEOCB_PREFETCH_SIZE") {
    Some(s) => parse_usize(s),
    None => 8,
};

const _: () = assert!(PREFETCH_SIZE >= 4, "PREFETCH_SIZE must be at least 4");

#[allow(non_snake_case)]
#[unsafe(no_mangle)]
pub extern "C" fn __sseocb_i_main(mut vPC: u32) {
    let mut decompressor = ChosenDecompressor::new();
    let mut cache = [0u8; PREFETCH_SIZE];
    let mut cache_base: u32 = 0;
    let mut cache_len: u32 = 0;
    let mut seq_count: u8 = 0;

    loop {
        let vpsize = int::g_vpsize();
        let offset = vPC.wrapping_sub(cache_base);
        let in_cache = vPC >= cache_base
            && offset + 2 <= cache_len
            && (is_compressed(unsafe { *cache.as_ptr().add(offset as usize) })
                || offset + 4 <= cache_len);

        if !in_cache {
            let available = (vpsize.saturating_sub(vPC)) as usize;
            let target_fetch = if seq_count >= 2 && PREFETCH_SIZE >= 4 {
                PREFETCH_SIZE
            } else {
                4
            };
            let fetch_size = available.min(target_fetch);
            if cfg!(not(feature = "disable-safety")) && fetch_size < 2 {
                crash();
            }
            decompressor.decompress(vPC, &mut cache[..fetch_size]);
            cache_base = vPC;
            cache_len = fetch_size as u32;
        }

        let off = (vPC - cache_base) as usize;
        let ptr = unsafe { cache.as_ptr().add(off) };
        let b0 = unsafe { *ptr };

        let (op, r1, r2, r3, imm12, imm20, mut step) = if is_compressed(b0) {
            let raw16 = unsafe { core::ptr::read_unaligned(ptr as *const u16).to_le() };
            /*
            Bits:   15   13 12 11 10  9   8  7        5  4        0
                   +-------+-----+---+---+---+----------+----------+
            CR/CA: |  000  |     rs2     |    rd/rs1    |  opcode  |
                   +-------+---------+---+---+----------+----------+
            CI/CSS:|    imm[5:0]     | 0 |  rd/rs1/rs2  |  opcode  |
                   +-----------------+---+---+----------+----------+
            CIW/CB:|        imm[7:0]         | RD'/RS1' |  opcode  |
                   +-------------+-----------+----------+----------+
            CL/CS: |  uimm[4:0]  |   RS1'    | RD'/RS2' |  opcode  |
                   +-------------+-----------+----------+----------+
            CJ:    |            offset[10:0]            |  opcode  |
                   +------------------------------------+----------+
            */
            let c_op = (raw16 & 0x1F) as u8;
            let step = 2u32;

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

            match c_op {
                c_op::C_ADDI => (op::OP_ADDI, r4_1, r4_1, 0, imm6, 0, step),
                c_op::C_LI => (op::OP_ADDI, r4_1, 0, 0, imm6, 0, step),
                c_op::C_LUI => (op::OP_LUI, r4_1, 0, 0, 0, imm6, step),
                c_op::C_ADDI16SP => (op::OP_ADDI, 2, 2, 0, imm6 << 4, 0, step),
                c_op::C_ANDI => (op::OP_ANDI, r4_1, r4_1, 0, imm6, 0, step),
                c_op::C_SLLI => (op::OP_SLLI, r4_1, r4_1, 0, uimm6 & 0x1F, 0, step),
                c_op::C_SRLI => (op::OP_SRLI, r4_1, r4_1, 0, uimm6 & 0x1F, 0, step),
                c_op::C_SRAI => (op::OP_SRAI, r4_1, r4_1, 0, uimm6 & 0x1F, 0, step),
                c_op::C_LWSP => (op::OP_LW, r4_1, 2, 0, uimm6 << 2, 0, step),
                c_op::C_SWSP => (op::OP_SW, 2, r4_1, 0, uimm6 << 2, 0, step),
                c_op::C_MV => (op::OP_ADD, r4_1, 0, r4_2, 0, 0, step),
                c_op::C_ADD => (op::OP_ADD, r4_1, r4_1, r4_2, 0, 0, step),
                c_op::C_SUB => (op::OP_SUB, r4_1, r4_1, r4_2, 0, 0, step),
                c_op::C_XOR => (op::OP_XOR, r4_1, r4_1, r4_2, 0, 0, step),
                c_op::C_OR => (op::OP_OR, r4_1, r4_1, r4_2, 0, 0, step),
                c_op::C_AND => (op::OP_AND, r4_1, r4_1, r4_2, 0, 0, step),
                c_op::C_JR => (op::OP_JALR, 0, r4_1, 0, 0, 0, step),
                c_op::C_JALR => (op::OP_JALR, 1, r4_1, 0, 0, 0, step),
                c_op::C_EBREAK => (op::OP_EBREAK, 0, 0, 0, 0, 0, step),
                c_op::C_ADDI4SPN => (op::OP_ADDI, r3_1, 2, 0, uimm8 << 2, 0, step),
                c_op::C_BEQZ => (op::OP_BEQ, r3_1, 0, 0, imm8, 0, step),
                c_op::C_BNEZ => (op::OP_BNE, r3_1, 0, 0, imm8, 0, step),
                c_op::C_LW => (op::OP_LW, r3_1, r3_2, 0, uimm5 << 2, 0, step),
                c_op::C_SW => (op::OP_SW, r3_2, r3_1, 0, uimm5 << 2, 0, step),
                c_op::C_J => (op::OP_BEQ, 0, 0, 0, imm11, 0, step),
                c_op::C_JAL => {
                    let link_addr = int::g_vpbase().wrapping_add(vPC).wrapping_add(step);
                    bridge::write_guest_reg(1, link_addr);
                    (op::OP_BEQ, 0, 0, 0, imm11, 0, step)
                }
                _ => crash(),
            }
        } else {
            if cfg!(not(feature = "disable-safety")) && off + 4 > cache_len as usize {
                crash();
            }
            let raw32 = unsafe { core::ptr::read_unaligned(ptr as *const u32).to_le() };
            /*
            Bits:  31              20 19    16 15    12 11     8 7              0
                  +------------------+--------+--------+--------+----------------+
            R:    |   000000000000   |  rs2   |  rs1   |   rd   |    op_byte     |
                  +------------------+--------+--------+--------+----------------+
            I:    |     imm[11:0]    |  0000  |  rs1   |   rd   |    op_byte     |
                  +------------------+--------+--------+--------+----------------+
            S:    |     imm[11:0]    |  0000  |  rs2   |  rs1   |    op_byte     |
                  +------------------+--------+--------+--------+----------------+
            B:    |     imm[12:1]    |  0000  |  rs2   |  rs1   |    op_byte     |
                  +------------------+--------+--------+--------+----------------+
            U:    |         imm[31:12]                 |   rd   |    op_byte     |
                  +------------------------------------+--------+----------------+
            J:    |      vp_offset[20:1]               |   rd   |    op_byte     |
                  +------------------------------------+--------+----------------+
            SYS:  |              000000000000000000000000       |    op_byte     |
                  +---------------------------+--------+--------+----------------+
            PAIR: |       0000000000000000    |jalr_rd |auipc_rd|    op_byte     |  (Word 0)
                  +---------------------------+--------+--------+----------------+
                  |                         target_pc[31:0]                      |  (Word 1)
                  +--------------------------------------------------------------+
            */
            let op = decode_op((raw32 & 0xFF) as u8);
            let r1 = ((raw32 >> 8) & 0xF) as usize;
            let r2 = ((raw32 >> 12) & 0xF) as usize;
            let r3 = ((raw32 >> 16) & 0xF) as usize;
            let imm12 = (raw32 as i32) >> 20;
            let imm20 = (raw32 as i32) >> 12;
            (op, r1, r2, r3, imm12, imm20, 4u32)
        };

        let prev_vPC = vPC;

        match op {
            op::OP_LUI => {
                bridge::write_guest_reg(r1, (imm20 << 12) as u32);
                vPC = vPC.wrapping_add(step);
            }
            op::OP_AUIPC => {
                let imm = imm20 << 12;
                let guest_pc = int::g_vpbase().wrapping_add(vPC);
                bridge::write_guest_reg(r1, guest_pc.wrapping_add_signed(imm));
                vPC = vPC.wrapping_add(step);
            }
            op::OP_AUIPC_JALR => {
                let target_pc = if off + 8 <= cache_len as usize {
                    unsafe {
                        core::ptr::read_unaligned(cache.as_ptr().add(off + 4) as *const u32).to_le()
                    }
                } else {
                    let available = (vpsize.saturating_sub(vPC.wrapping_add(4))) as usize;
                    let target_fetch = PREFETCH_SIZE;
                    let fetch_size = available.min(target_fetch);
                    if cfg!(not(feature = "disable-safety")) && fetch_size < 4 {
                        crash();
                    }
                    decompressor.decompress(vPC.wrapping_add(4), &mut cache[..fetch_size]);
                    cache_base = vPC.wrapping_add(4);
                    cache_len = fetch_size as u32;
                    unsafe { core::ptr::read_unaligned(cache.as_ptr() as *const u32).to_le() }
                };

                let guest_pc = int::g_vpbase().wrapping_add(vPC);
                let auipc_rd = r1;
                let jalr_rd = r2;

                if auipc_rd != jalr_rd && auipc_rd != 0 {
                    let lo12 = ((target_pc.wrapping_sub(guest_pc) as i32) << 20) >> 20;
                    let auipc_val = target_pc.wrapping_sub_signed(lo12);
                    bridge::write_guest_reg(auipc_rd, auipc_val);
                }

                if target_pc == bridge::plt_return_addr() {
                    return;
                }

                let link_addr = guest_pc.wrapping_add(8);
                bridge::write_guest_reg(jalr_rd, link_addr);

                step = 8;
                if is_instr_in_vp(target_pc) {
                    vPC = target_pc.wrapping_sub(int::g_vpbase());
                } else if bridge::is_trampoline(target_pc) {
                    vPC = bridge::get_trampoline_vp_offset(target_pc);
                } else {
                    bridge::native_call!(target_pc);
                    vPC = vPC.wrapping_add(step);
                    bridge::write_guest_reg(jalr_rd, link_addr);
                }
            }
            op::OP_JAL => {
                let link_addr = int::g_vpbase().wrapping_add(vPC).wrapping_add(step);
                bridge::write_guest_reg(r1, link_addr);

                let vp_offset = ((imm20 as u32) & 0xFFFFF) << 1;
                if cfg!(feature = "disable-safety") || vp_offset < int::g_vpsize() {
                    vPC = vp_offset;
                } else {
                    crash();
                }
            }
            op::OP_JALR => {
                let rs1_addr = bridge::read_guest_reg(r2);
                let target_pc = rs1_addr.wrapping_add_signed(imm12) & (!1);

                if target_pc == bridge::plt_return_addr() {
                    return;
                }

                let link_addr = int::g_vpbase().wrapping_add(vPC).wrapping_add(step);
                bridge::write_guest_reg(r1, link_addr);

                if is_instr_in_vp(target_pc) {
                    vPC = target_pc.wrapping_sub(int::g_vpbase());
                } else if bridge::is_trampoline(target_pc) {
                    vPC = bridge::get_trampoline_vp_offset(target_pc);
                } else {
                    bridge::native_call!(target_pc);
                    vPC = vPC.wrapping_add(step);
                    bridge::write_guest_reg(r1, link_addr);
                }
            }
            // Branches
            op::OP_BEQ | op::OP_BNE | op::OP_BLT | op::OP_BGE | op::OP_BLTU | op::OP_BGEU => {
                let val1 = bridge::read_guest_reg(r1);
                let val2 = bridge::read_guest_reg(r2);
                let cond = match op {
                    op::OP_BEQ => val1 == val2,
                    op::OP_BNE => val1 != val2,
                    op::OP_BLT => (val1 as i32) < (val2 as i32),
                    op::OP_BGE => (val1 as i32) >= (val2 as i32),
                    op::OP_BLTU => val1 < val2,
                    op::OP_BGEU => val1 >= val2,
                    _ => unreachable!(),
                };
                if cond {
                    let target_offset = imm12 << 1;
                    let addr = int::g_vpbase()
                        .wrapping_add(vPC)
                        .wrapping_add_signed(target_offset);
                    if is_instr_in_vp(addr) {
                        vPC = addr.wrapping_sub(int::g_vpbase());
                    } else if cfg!(not(feature = "disable-safety")) {
                        crash();
                    }
                } else {
                    vPC = vPC.wrapping_add(step);
                }
            }
            // Loads
            op::OP_LB | op::OP_LH | op::OP_LW | op::OP_LBU | op::OP_LHU => {
                let addr = bridge::read_guest_reg(r2).wrapping_add_signed(imm12);
                let value = if is_addr_in_vp(addr) {
                    let vp_offset = addr.wrapping_sub(int::g_vpbase());
                    match op {
                        op::OP_LB => {
                            let mut buf = [0u8; 1];
                            decompressor.decompress(vp_offset, &mut buf);
                            (buf[0] as i8 as i32) as u32
                        }
                        op::OP_LH => {
                            let mut buf = [0u8; 2];
                            decompressor.decompress(vp_offset, &mut buf);
                            (i16::from_le_bytes(buf) as i32) as u32
                        }
                        op::OP_LW => {
                            let mut buf = [0u8; 4];
                            decompressor.decompress(vp_offset, &mut buf);
                            u32::from_le_bytes(buf)
                        }
                        op::OP_LBU => {
                            let mut buf = [0u8; 1];
                            decompressor.decompress(vp_offset, &mut buf);
                            buf[0] as u32
                        }
                        op::OP_LHU => {
                            let mut buf = [0u8; 2];
                            decompressor.decompress(vp_offset, &mut buf);
                            u16::from_le_bytes(buf) as u32
                        }
                        _ => crash(),
                    }
                } else {
                    let ptr = addr as usize;
                    unsafe {
                        match op {
                            op::OP_LB => *(ptr as *const i8) as u32,
                            op::OP_LH => *(ptr as *const i16) as u32,
                            op::OP_LW => *(ptr as *const u32),
                            op::OP_LBU => *(ptr as *const u8) as u32,
                            op::OP_LHU => *(ptr as *const u16) as u32,
                            _ => crash(),
                        }
                    }
                };

                bridge::write_guest_reg(r1, value);
                vPC = vPC.wrapping_add(step);
            }
            // Stores
            op::OP_SB | op::OP_SH | op::OP_SW => {
                let addr = bridge::read_guest_reg(r1).wrapping_add_signed(imm12) as usize;
                if cfg!(not(feature = "disable-safety")) && is_addr_in_vp(addr as u32) {
                    crash();
                }

                let value = bridge::read_guest_reg(r2);
                unsafe {
                    match op {
                        op::OP_SB => *(addr as *mut u8) = value as u8,
                        op::OP_SH => *(addr as *mut u16) = value as u16,
                        op::OP_SW => *(addr as *mut u32) = value,
                        _ => crash(),
                    }
                }

                vPC = vPC.wrapping_add(step);
            }
            // Immediate Arithmetic
            op::OP_ADDI
            | op::OP_SLTI
            | op::OP_SLTIU
            | op::OP_XORI
            | op::OP_ORI
            | op::OP_ANDI
            | op::OP_SLLI
            | op::OP_SRLI
            | op::OP_SRAI => {
                let src = bridge::read_guest_reg(r2);
                let shamt = (imm12 as u32) & 0x1F;
                let val = match op {
                    op::OP_ADDI => src.wrapping_add_signed(imm12),
                    op::OP_SLTI => ((src as i32) < imm12) as u32,
                    op::OP_SLTIU => (src < (imm12 as u32)) as u32,
                    op::OP_XORI => src ^ (imm12 as u32),
                    op::OP_ORI => src | (imm12 as u32),
                    op::OP_ANDI => src & (imm12 as u32),
                    op::OP_SLLI => src << shamt,
                    op::OP_SRLI => src >> shamt,
                    op::OP_SRAI => ((src as i32) >> shamt) as u32,
                    _ => unreachable!(),
                };
                bridge::write_guest_reg(r1, val);
                vPC = vPC.wrapping_add(step);
            }
            // Register Arithmetic
            op::OP_ADD
            | op::OP_SUB
            | op::OP_SLL
            | op::OP_SLT
            | op::OP_SLTU
            | op::OP_XOR
            | op::OP_SRL
            | op::OP_SRA
            | op::OP_OR
            | op::OP_AND => {
                let v1 = bridge::read_guest_reg(r2);
                let v2 = bridge::read_guest_reg(r3);
                let shamt = v2 & 0x1F;
                let val = match op {
                    op::OP_ADD => v1.wrapping_add(v2),
                    op::OP_SUB => v1.wrapping_sub(v2),
                    op::OP_SLL => v1 << shamt,
                    op::OP_SLT => ((v1 as i32) < (v2 as i32)) as u32,
                    op::OP_SLTU => (v1 < v2) as u32,
                    op::OP_XOR => v1 ^ v2,
                    op::OP_SRL => v1 >> shamt,
                    op::OP_SRA => ((v1 as i32) >> shamt) as u32,
                    op::OP_OR => v1 | v2,
                    op::OP_AND => v1 & v2,
                    _ => unreachable!(),
                };
                bridge::write_guest_reg(r1, val);
                vPC = vPC.wrapping_add(step);
            }
            op::OP_NOP | op::OP_FENCE => {
                vPC = vPC.wrapping_add(step);
            }
            op::OP_EBREAK => {
                asm::emit_ebreak();
                vPC = vPC.wrapping_add(step);
            }
            _ => {
                crash();
            }
        }

        if vPC == prev_vPC.wrapping_add(step) {
            seq_count = seq_count.saturating_add(1);
        } else {
            seq_count = 0;
        }
    }
}
