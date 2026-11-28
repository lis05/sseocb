#![no_std]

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

Bits:   15   13 12 11 10  9   8  7        5 4        0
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

/// 5-bit compressed opcodes (0..=25).
pub mod c_op {
    pub const C_ADDI: u8 = 0;
    pub const C_LI: u8 = 1;
    pub const C_LUI: u8 = 2;
    pub const C_ADDI16SP: u8 = 3;
    pub const C_ANDI: u8 = 4;
    pub const C_SLLI: u8 = 5;
    pub const C_SRLI: u8 = 6;
    pub const C_SRAI: u8 = 7;
    pub const C_LWSP: u8 = 8;
    pub const C_SWSP: u8 = 9;
    pub const C_MV: u8 = 10;
    pub const C_ADD: u8 = 11;
    pub const C_SUB: u8 = 12;
    pub const C_XOR: u8 = 13;
    pub const C_OR: u8 = 14;
    pub const C_AND: u8 = 15;
    pub const C_JR: u8 = 16;
    pub const C_JALR: u8 = 17;
    pub const C_EBREAK: u8 = 18;
    pub const C_ADDI4SPN: u8 = 19;
    pub const C_BEQZ: u8 = 20;
    pub const C_BNEZ: u8 = 21;
    pub const C_LW: u8 = 22;
    pub const C_SW: u8 = 23;
    pub const C_J: u8 = 24;
    pub const C_JAL: u8 = 25;
}

/// Contiguous uncompressed opcodes (0..=42) used after decoding.
pub mod op {
    pub const OP_NOP: u8 = 0;
    pub const OP_LUI: u8 = 1;
    pub const OP_AUIPC: u8 = 2;
    pub const OP_AUIPC_JALR: u8 = 3;
    pub const OP_JAL: u8 = 4;
    pub const OP_JALR: u8 = 5;
    pub const OP_BEQ: u8 = 6;
    pub const OP_BNE: u8 = 7;
    pub const OP_BLT: u8 = 8;
    pub const OP_BGE: u8 = 9;
    pub const OP_BLTU: u8 = 10;
    pub const OP_BGEU: u8 = 11;
    pub const OP_LB: u8 = 12;
    pub const OP_LH: u8 = 13;
    pub const OP_LW: u8 = 14;
    pub const OP_LBU: u8 = 15;
    pub const OP_LHU: u8 = 16;
    pub const OP_SB: u8 = 17;
    pub const OP_SH: u8 = 18;
    pub const OP_SW: u8 = 19;
    pub const OP_ADDI: u8 = 20;
    pub const OP_SLTI: u8 = 21;
    pub const OP_SLTIU: u8 = 22;
    pub const OP_XORI: u8 = 23;
    pub const OP_ORI: u8 = 24;
    pub const OP_ANDI: u8 = 25;
    pub const OP_SLLI: u8 = 26;
    pub const OP_SRLI: u8 = 27;
    pub const OP_SRAI: u8 = 28;
    pub const OP_ADD: u8 = 29;
    pub const OP_SUB: u8 = 30;
    pub const OP_SLL: u8 = 31;
    pub const OP_SLT: u8 = 32;
    pub const OP_SLTU: u8 = 33;
    pub const OP_XOR: u8 = 34;
    pub const OP_SRL: u8 = 35;
    pub const OP_SRA: u8 = 36;
    pub const OP_OR: u8 = 37;
    pub const OP_AND: u8 = 38;
    pub const OP_FENCE: u8 = 39;
    pub const OP_EBREAK: u8 = 40;
    pub const OP_ECALL: u8 = 41;
    pub const OP_UNIMP: u8 = 42;
}

/// Encodes a contiguous opcode index (0..48) into an 8-bit wire byte where (b0 & 0x1F) in 26..=31.
#[inline(always)]
pub const fn encode_op(op_idx: u8) -> u8 {
    ((op_idx & 0x7) << 5) | (26 + (op_idx >> 3))
}

/// Decodes an 8-bit wire byte (where (b0 & 0x1F) in 26..=31) back into a contiguous opcode index (0..48).
#[inline(always)]
pub const fn decode_op(b0: u8) -> u8 {
    (((b0 & 0x1F) - 26) << 3) | (b0 >> 5)
}

/// Returns true if the first byte represents a 2-byte compressed instruction.
#[inline(always)]
pub const fn is_compressed(b0: u8) -> bool {
    (b0 & 0x1F) < 26
}
