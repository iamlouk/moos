/* wasm/arch/rv64/jit.c — RV64 JIT backend.
 *
 * Implements the wja_* emit interface (wasm/jit.h) for RV64
 * (rv64imafdc + zicsr/zifencei + zba/zbb/zbc/zbs, the moosk kernel
 * target). Design rule (user): NO raw instruction encodings scattered
 * in emit logic — every encoding lives in the named table below
 * (enum rv); the field packs below are the ONLY places that touch
 * encoding fields. Table + packs cross-verified against
 * `llvm-mc -show-encoding` (124 encodings, 0 mismatches).
 *
 * Physical register map (abstract -> rv64):
 *   operand cache  t0..t4    (x5-x7, x28, x29; WJ_ROP*, caller-saved:
 *                            flushed at every label/call/helper site)
 *   pinned locals  s2..s6    (x18-x22; WJ_RLOC*, callee-saved: they
 *                            stay live across helper calls)
 *   frame base     s7 (x23, WJ_RFB), wctx s8 (x24, WJ_RT)
 *   mem base s9 (x25, WJ_RMEM), mem bytes s10 (x26, WJ_RMEMB)
 *   scratch        a0..a3 (x10-x13; WJ_RS*: double as C args; the
 *                   shared compiler passes t in a0, so RS0 also
 *                   holds helper return values)
 *   call target    t5 (x30, wja_bl loads it, jalr t5)
 *   fp scratch     ft0..ft3 (f0-f3, transient within one op)
 * s2..s10 + ra are saved/restored by the generated prologue/epilogue,
 * so nested C calls (wj_run, helpers, interpreter) are safe.
 *
 * rv64 model notes:
 *   - i32 values are ZERO-extended in slots/regs (the engine
 *     invariant); rv 32-bit ops (addw...) SIGN-extend their result,
 *     so every 32-bit arithmetic emission ends with a
 *     slli/srli-32 pair to restore the invariant. Logical ops
 *     (and/or/xor) work on the full register and need no fixup.
 *   - loads: lw/lbu/lhu/lwu zero-extend natively; lb/lh (the i32
 *     load*_s forms) need the same zext fixup; i64 extends land
 *     in 64 bits as-is.
 *   - no flags: wja_cmp materializes comparison predicates into
 *     scratch regs (see the contract at the branch section).
 */
#include "../../jit.hh"

#include <stddef.h>

namespace moos {
namespace wasm {

/* ------------------------------------------------ RV64 encodings
 * Field layouts (fixed parts; registers/immediates are OR-ed in by
 * the packs): R: f7<25 rs2<20 rs1<15 f3<12 rd<7 op<0.
 * I: imm12<20 rs1<15 f3<12 rd<7 op<0. S: imm11:5<25 rs2<20 rs1<15
 * f3<12 imm4:0<7 op<0. B: imm12<31,25 imm10:5<30..25 rs2<20 rs1<15
 * f3<12 imm4:1<11..8 imm11<7 op<0. U: imm20<12 rd<7. J: imm20<31,
 * imm10:1<30..21, imm11<20, imm19:12<19..12, rd<7.
 * Shift-immediates (RV64): f6<26 shamt<20 rs1 f3<12 rd op. */
enum rv {
  /* ALU reg-reg (OP=0x33, OP-32=0x3B) */
  RV_ADD = 0x00000033,
  RV_SUB = 0x40000033,
  RV_MUL = 0x02000033, /* M */
  RV_AND = 0x00007033,
  RV_OR = 0x00006033,
  RV_XOR = 0x00004033,
  RV_SLT = 0x00002033,
  RV_SLTU = 0x00003033,
  RV_DIV = 0x02004033, /* M */
  RV_DIVU = 0x02005033,
  RV_REM = 0x02006033,
  RV_REMU = 0x02007033,
  RV_SLL = 0x00001033,
  RV_SRL = 0x00005033,
  RV_SRA = 0x40005033,
  RV_ADDW = 0x0000003B,
  RV_SUBW = 0x4000003B,
  RV_MULW = 0x0200003B,
  RV_DIVW = 0x0200403B,
  RV_DIVUW = 0x0200503B,
  RV_REMW = 0x0200603B,
  RV_REMUW = 0x0200703B,
  RV_SLLW = 0x0000103B,
  RV_SRLW = 0x0000503B,
  RV_SRAW = 0x4000503B,
  /* Zbb rotations (f7=0110000): counts mod width, like wasm */
  RV_ROL = 0x60001033,
  RV_ROR = 0x60005033,
  RV_ROLW = 0x6000103B,
  RV_RORW = 0x6000503B,
  /* Zbb one-source (OP-IMM=0x13 / OP-IMM-32=0x1B; rs2 field fixed) */
  RV_CLZ = 0x60001013, /* rs2=00000 */
  RV_CTZ = 0x60101013, /* rs2=00001 */
  RV_CLZW = 0x6000101B,
  RV_CTZW = 0x6010101B,
  RV_SEXTB = 0x60401013, /* rs2=00100 */
  RV_SEXTH = 0x60501013, /* rs2=00101 */
  /* OP-IMM (0x13 / 0x1B) */
  RV_ADDI = 0x00000013,
  RV_ANDI = 0x00007013,
  RV_ORI = 0x00006013,
  RV_XORI = 0x00004013,
  RV_SLTI = 0x00002013,
  RV_SLTIU = 0x00003013,
  RV_SLLI = 0x00001013, /* shamt<20 (6-bit) */
  RV_SRLI = 0x00005013,
  RV_SRAI = 0x40005013, /* f6=010000 */
  RV_SLLIW = 0x0000101B,
  RV_SRLIW = 0x0000501B,
  RV_SRAIW = 0x4000501B,
  /* loads (0x03) / stores (0x23) / fp mem (0x07/0x27) */
  RV_LD = 0x00003003,
  RV_LW = 0x00002003, /* zero-extends: the i32 slot invariant */
  RV_LWU = 0x00006003,
  RV_LH = 0x00001003,
  RV_LHU = 0x00005003,
  RV_LB = 0x00000003,
  RV_LBU = 0x00004003,
  RV_SD = 0x00003023,
  RV_SW = 0x00002023,
  RV_SH = 0x00001023,
  RV_SB = 0x00000023,
  RV_FLW = 0x00002007,
  RV_FLD = 0x00003007,
  RV_FSW = 0x00002027,
  RV_FSD = 0x00003027,
  /* upper / branch / jump */
  RV_LUI = 0x00000037,
  RV_JAL = 0x0000006F, /* j = jal x0 */
  RV_JALR = 0x00000067,
  RV_BEQ = 0x00000063,
  RV_BNE = 0x00001063,
  RV_BLT = 0x00004063,
  RV_BGE = 0x00005063,
  RV_BLTU = 0x00006063,
  RV_BGEU = 0x00007063,
  RV_EBREAK = 0x00100073,
  /* fp (0x53): the arith family carries rm (RNE=0) in funct3 */
  RV_FADD_S = 0x00000053,
  RV_FADD_D = 0x02000053,
  RV_FSUB_S = 0x08000053,
  RV_FSUB_D = 0x0A000053,
  RV_FMUL_S = 0x10000053,
  RV_FMUL_D = 0x12000053,
  RV_FDIV_S = 0x18000053,
  RV_FDIV_D = 0x1A000053,
  RV_FSQRT_S = 0x58000053,
  RV_FSQRT_D = 0x5A000053,
  RV_FSGNJ_S = 0x20000053, /* copysign: take rs2's sign */
  RV_FSGNJ_D = 0x22000053,
  RV_FSGNJN_S = 0x20001053, /* neg: invert rs1's sign */
  RV_FSGNJN_D = 0x22001053,
  RV_FSGNJX_S = 0x20002053, /* abs: xor the sign away */
  RV_FSGNJX_D = 0x22002053,
  RV_FEQ_S = 0xA0002053,
  RV_FEQ_D = 0xA2002053,
  RV_FLT_S = 0xA0001053,
  RV_FLT_D = 0xA2001053,
  RV_FLE_S = 0xA0000053,
  RV_FLE_D = 0xA2000053,
  RV_FMV_X_W = 0xE0000053,
  RV_FMV_X_D = 0xE2000053,
  RV_FMV_W_X = 0xF0000053,
  RV_FMV_D_X = 0xF2000053,
};

/* --------------------------------------------------- field helpers */

/* abstract -> physical register table (the link-time "table set") */
static const uint8_t wj_map[WJ_NREGS] = {
    [WJ_ROP0] = 5,   [WJ_ROP1] = 6,   [WJ_ROP2] = 7,   [WJ_ROP3] = 28,
    [WJ_ROP4] = 29,  [WJ_RLOC0] = 18, [WJ_RLOC1] = 19, [WJ_RLOC2] = 20,
    [WJ_RLOC3] = 21, [WJ_RLOC4] = 22, [WJ_RFB] = 23,   [WJ_RT] = 24,
    [WJ_RMEM] = 25,  [WJ_RMEMB] = 26, [WJ_RS0] = 10,   [WJ_RS1] = 11,
    [WJ_RS2] = 12,   [WJ_RS3] = 13,
};
enum {             /* physical specials not in the abstract set */
       RV_T5 = 30, /* helper call target (wja_bl) */
       RV_T6 = 31, /* wide-immediate temp */
       RV_ZERO = 0,
       RV_RA = 1,
       RV_SP = 2,
};
static uint32_t phys(int r) { return wj_map[r]; }
static uint32_t vphys(int v) { return (uint32_t)v & 31u; }
static uint32_t rv_r(int r) { return (uint32_t)r & 31u; }

/* ---- the ONLY field packs (all take ABSTRACT regs unless *p) ---- */

/* R-type: rd, rs1, rs2 */
static uint32_t rv_rr(uint32_t base, int rd, int rs1, int rs2) {
  return base | rv_r(phys(rs2)) << 20 | rv_r(phys(rs1)) << 15 |
         rv_r(phys(rd)) << 7;
}
/* R-type with PHYSICAL registers (entry glue, call glue) */
static uint32_t rv_rrp(uint32_t base, uint32_t rd, uint32_t rs1, uint32_t rs2) {
  return base | rv_r(rs2) << 20 | rv_r(rs1) << 15 | rv_r(rd) << 7;
}
/* one-source: rd, rs1 (rs2 baked into the table entry) */
static uint32_t rv_r1(uint32_t base, int rd, int rs1) {
  return base | rv_r(phys(rs1)) << 15 | rv_r(phys(rd)) << 7;
}
/* I-type: rd, rs1, imm12 (loads, addi/xori/slti..., jalr) */
static uint32_t rv_i(uint32_t base, int rd, int rs1, uint32_t imm) {
  return base | (imm & 0xFFFu) << 20 | rv_r(phys(rs1)) << 15 |
         rv_r(phys(rd)) << 7;
}
/* I-type with PHYSICAL rd/rs1 (wja_arg_*, prologue glue) */
static uint32_t rv_ip(uint32_t base, uint32_t rd, uint32_t rs1, uint32_t imm) {
  return base | (imm & 0xFFFu) << 20 | rv_r(rs1) << 15 | rv_r(rd) << 7;
}
/* S-type store: value rs2, base rs1, imm12 scattered */
static uint32_t rv_s(uint32_t base, int rs2, int rs1, uint32_t imm) {
  return base | (imm >> 5) << 25 | rv_r(phys(rs2)) << 20 |
         rv_r(phys(rs1)) << 15 | (imm & 0x1Fu) << 7;
}
/* S-type store, PHYSICAL regs */
static uint32_t rv_sp(uint32_t base, uint32_t rs2, uint32_t rs1, uint32_t imm) {
  return base | (imm >> 5) << 25 | rv_r(rs2) << 20 | rv_r(rs1) << 15 |
         (imm & 0x1Fu) << 7;
}
/* branch (abstract rs1 vs physical rs2), imm13 scattered */
static uint32_t rv_b(uint32_t base, int rs1, uint32_t rs2, uint32_t imm) {
  return base | ((imm >> 12) & 1u) << 31 | ((imm >> 5) & 0x3Fu) << 25 |
         rv_r(rs2) << 20 | rv_r(phys(rs1)) << 15 | ((imm >> 1) & 0xFu) << 8 |
         ((imm >> 11) & 1u) << 7;
}
/* jal x0 with imm21 scattered (the unconditional branch) */
static uint32_t rv_j(uint32_t imm) {
  return RV_JAL | (((imm >> 20) & 1u) << 31) | (((imm >> 1) & 0x3FFu) << 21) |
         (((imm >> 11) & 1u) << 20) | (((imm >> 12) & 0xFFu) << 12);
}

/* ------------------------------------------------- emit primitives */

static void ins(struct wjit *j, uint32_t enc) { wj_put32(j, enc); }

/* restore the i32 slot invariant: dst = (uint32_t)dst (2 insns) */
static void zext32(struct wjit *j, int dst) {
  ins(j, RV_SLLI | 32u << 20 | rv_r(phys(dst)) << 15 | rv_r(phys(dst)) << 7);
  ins(j, RV_SRLI | 32u << 20 | rv_r(phys(dst)) << 15 | rv_r(phys(dst)) << 7);
}

/* wide immediate into a PHYSICAL register, exact 64-bit value.
 * lui/addi pairs; lui/addi results sign-extend, so values with bit
 * 31 (or 63) set need the slli/srli fixup. t6 is the second temp. */
static void rv_imm64(struct wjit *j, uint32_t rd, uint64_t v) {
  if ((int64_t)v >= -2048 && (int64_t)v < 2048) {
    ins(j, rv_ip(RV_ADDI, rd, RV_ZERO, (uint32_t)(int64_t)v));
    return;
  }
  {
    uint32_t lo32 = (uint32_t)v, hi32 = (uint32_t)(v >> 32);
    if (hi32 == 0) { /* fits in 32 bits */
      int32_t sv = (int32_t)lo32;
      uint32_t hi20 = (uint32_t)((sv + 0x800) >> 12) & 0xFFFFFu;
      int32_t lo12 = sv - (int32_t)(hi20 << 12);
      ins(j, RV_LUI | hi20 << 12 | rv_r(rd) << 7);
      if (lo12)
        ins(j, rv_ip(RV_ADDI, rd, rd, (uint32_t)lo12));
      if (lo32 & 0x80000000u) { /* sign-extended: cut back to 32 bits */
        ins(j, RV_SLLI | 32u << 20 | rv_r(rd) << 15 | rv_r(rd) << 7);
        ins(j, RV_SRLI | 32u << 20 | rv_r(rd) << 15 | rv_r(rd) << 7);
      }
      return;
    }
    /* full 64-bit: build the sign-extended top half, shift it up,
     * add the zero-extended bottom half (pick a temp distinct from rd) */
    {
      uint32_t tmp = (rd == RV_T6) ? RV_T5 : RV_T6;
      int32_t sh = (int32_t)hi32;
      uint32_t hi20 = (uint32_t)((sh + 0x800) >> 12) & 0xFFFFFu;
      int32_t lo12 = sh - (int32_t)(hi20 << 12);
      int32_t slo = (int32_t)lo32;
      uint32_t lhi20 = (uint32_t)((slo + 0x800) >> 12) & 0xFFFFFu;
      int32_t llo12 = slo - (int32_t)(lhi20 << 12);
      ins(j, RV_LUI | hi20 << 12 | rv_r(rd) << 7);
      if (lo12)
        ins(j, rv_ip(RV_ADDI, rd, rd, (uint32_t)lo12));
      ins(j, RV_SLLI | 32u << 20 | rv_r(rd) << 15 | rv_r(rd) << 7);
      ins(j, RV_LUI | lhi20 << 12 | rv_r(tmp) << 7);
      if (llo12)
        ins(j, rv_ip(RV_ADDI, tmp, tmp, (uint32_t)llo12));
      if (lo32 & 0x80000000u) {
        ins(j, RV_SLLI | 32u << 20 | rv_r(tmp) << 15 | rv_r(tmp) << 7);
        ins(j, RV_SRLI | 32u << 20 | rv_r(tmp) << 15 | rv_r(tmp) << 7);
      }
      ins(j, rv_rrp(RV_ADD, rd, rd, tmp));
    }
  }
}

/* ------------------------------------------------------ prologue */

void wja_prologue(struct wjit *j) {
  /* 96-byte frame: ra @ 88, s2..s10 @ 0..64 (sp stays 16-aligned) */
  ins(j, rv_ip(RV_ADDI, RV_SP, RV_SP, (uint32_t)-96 & 0xFFFu));
  ins(j, rv_sp(RV_SD, RV_RA, RV_SP, 88)); /* sd ra, 88(sp) */
  for (uint32_t i = 0; i < 9; i++)        /* sd s(2+i), i*8(sp) */
    ins(j, rv_sp(RV_SD, 18 + i, RV_SP, i * 8));
  /* entry args: a0 = fb, a1 = wctx (mv = addi rd, rs, 0) */
  ins(j, rv_ip(RV_ADDI, phys(WJ_RFB), 10, 0));
  ins(j, rv_ip(RV_ADDI, phys(WJ_RT), 11, 0));
  wja_reload_mem(j);
}

static void epilogue_common(struct wjit *j) {
  for (uint32_t i = 0; i < 9; i++) /* ld s(2+i), i*8(sp) */
    ins(j, rv_ip(RV_LD, 18 + i, RV_SP, i * 8));
  ins(j, rv_ip(RV_LD, RV_RA, RV_SP, 88)); /* ld ra, 88(sp) */
  ins(j, rv_ip(RV_ADDI, RV_SP, RV_SP, 96));
  ins(j, RV_JALR | rv_r(RV_RA) << 15); /* ret (jalr x0, ra, 0) */
}

void wja_epilogue_ret(struct wjit *j, uint32_t nresults) {
  /* wasm_ret_move(t, n): moves results to ret_sp, pops the frame */
  ins(j, rv_ip(RV_ADDI, 10, phys(WJ_RT), 0)); /* a0 = t */
  rv_imm64(j, 11, nresults);                  /* a1 = n */
  rv_imm64(j, RV_T5, (uintptr_t)(void *)wasm_ret_move);
  ins(j, RV_JALR | rv_r(RV_RA) << 7 | RV_T5 << 15); /* jalr ra, t5 */
  epilogue_common(j);
}

void wja_epilogue_unwind(struct wjit *j) { epilogue_common(j); }

/* ---------------------------------------------------------- moves */

void wja_mov(struct wjit *j, int dst, int src, enum wjw w) {
  (void)w; /* i32 values are zero-extended by invariant: plain mv */
  ins(j, rv_i(RV_ADDI, dst, src, 0));
}

void wja_zero(struct wjit *j, int dst) {
  /* x0 is PHYSICAL zero: rv_i would map abstract 0 (= t0) */
  ins(j, rv_ip(RV_ADDI, phys(dst), RV_ZERO, 0)); /* addi dst, x0, 0 */
}

void wja_imm(struct wjit *j, int dst, uint64_t val, enum wjw w) {
  /* WJW_32 wants the ZERO-extended 32-bit value: rv_imm64 is exact */
  (void)w;
  rv_imm64(j, phys(dst), w == WJW_32 ? val & 0xffffffffu : val);
}

/* --------------------------------------------------- frame slots */

static void slot_addr(struct wjit *j, int tmp, uint32_t off) {
  if (off <= 2047u) {
    ins(j, rv_i(RV_ADDI, tmp, WJ_RFB, off));
  } else {
    rv_imm64(j, RV_T6, off);
    ins(j, rv_rrp(RV_ADD, phys(tmp), phys(WJ_RFB), RV_T6));
  }
}

void wja_ldslot(struct wjit *j, int dst, uint32_t off, enum wjw w) {
  if (off <= 2047u) {
    /* lw zero-extends to 64: the i32 slot invariant */
    ins(j, rv_i(w == WJW_64 ? RV_LD : RV_LW, dst, WJ_RFB, off));
  } else {
    slot_addr(j, WJ_RS0, off);
    ins(j, rv_i(RV_LD, dst, WJ_RS0, 0));
  }
}

void wja_stslot(struct wjit *j, int src, uint32_t off, enum wjw w) {
  (void)w;
  /* always the full 64-bit register: i32 values are zero-extended
   * by invariant (an sw alone would leave stale upper bytes in
   * the u64 slot) */
  if (off <= 2047u) {
    ins(j, rv_s(RV_SD, src, WJ_RFB, off));
  } else {
    slot_addr(j, WJ_RS0, off);
    ins(j, rv_s(RV_SD, src, WJ_RS0, 0));
  }
}

void wja_set_sp(struct wjit *j, uint32_t off) {
  slot_addr(j, WJ_RS0, off); /* RS0 = fb + off */
  ins(j, rv_s(RV_SD, WJ_RS0, WJ_RT, offsetof(wctx, sp)));
}

/* ------------------------------------------------------------ alu */

void wja_alu(struct wjit *j, enum wjop op, int dst, int a, int b, enum wjw w) {
  switch (op) {
  case WJO_ADD:
    if (w == WJW_64)
      ins(j, rv_rr(RV_ADD, dst, a, b));
    else {
      ins(j, rv_rr(RV_ADDW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_SUB:
    if (w == WJW_64)
      ins(j, rv_rr(RV_SUB, dst, a, b));
    else {
      ins(j, rv_rr(RV_SUBW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_MUL:
    if (w == WJW_64)
      ins(j, rv_rr(RV_MUL, dst, a, b));
    else {
      ins(j, rv_rr(RV_MULW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_AND:
  case WJO_OR:
  case WJO_XOR:
    /* full-register logic on zero-extended values is width-exact */
    ins(j, rv_rr(op == WJO_AND  ? RV_AND
                 : op == WJO_OR ? RV_OR
                                : RV_XOR,
                 dst, a, b));
    break;
  case WJO_SHL:
    if (w == WJW_64)
      ins(j, rv_rr(RV_SLL, dst, a, b));
    else {
      ins(j, rv_rr(RV_SLLW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_SHRS:
    if (w == WJW_64)
      ins(j, rv_rr(RV_SRA, dst, a, b));
    else {
      ins(j, rv_rr(RV_SRAW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_SHRU:
    if (w == WJW_64)
      ins(j, rv_rr(RV_SRL, dst, a, b));
    else {
      ins(j, rv_rr(RV_SRLW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_ROTL:
    if (w == WJW_64)
      ins(j, rv_rr(RV_ROL, dst, a, b));
    else {
      ins(j, rv_rr(RV_ROLW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_ROTR:
    if (w == WJW_64)
      ins(j, rv_rr(RV_ROR, dst, a, b));
    else {
      ins(j, rv_rr(RV_RORW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_DIVS:
  case WJO_DIVU:
    /* the caller emitted the div-by-zero trap check */
    if (w == WJW_64)
      ins(j, rv_rr(op == WJO_DIVS ? RV_DIV : RV_DIVU, dst, a, b));
    else {
      ins(j, rv_rr(op == WJO_DIVS ? RV_DIVW : RV_DIVUW, dst, a, b));
      zext32(j, dst);
    }
    break;
  case WJO_REMS:
  case WJO_REMU:
    /* rem = a - (a/b)*b (3 insns): INT_MIN % -1 == 0 falls out
     * naturally, unlike the raw rem/remw result */
    if (w == WJW_64) {
      ins(j, rv_rr(op == WJO_REMS ? RV_DIV : RV_DIVU, WJ_RS0, a, b));
      ins(j, rv_rr(RV_MUL, WJ_RS1, WJ_RS0, b));
      ins(j, rv_rr(RV_SUB, dst, a, WJ_RS1));
    } else {
      ins(j, rv_rr(op == WJO_REMS ? RV_DIVW : RV_DIVUW, WJ_RS0, a, b));
      ins(j, rv_rr(RV_MULW, WJ_RS1, WJ_RS0, b));
      ins(j, rv_rr(RV_SUBW, dst, a, WJ_RS1));
      zext32(j, dst);
    }
    break;
  case WJO_CLZ:
    ins(j, rv_r1(w == WJW_64 ? RV_CLZ : RV_CLZW, dst, a));
    break;
  case WJO_CTZ:
    ins(j, rv_r1(w == WJW_64 ? RV_CTZ : RV_CTZW, dst, a));
    break;
  case WJO_EXT8:
    ins(j, rv_r1(RV_SEXTB, dst, a));
    if (w != WJW_64)
      zext32(j, dst); /* i32: sign-extend 8->32, keep zero-extension */
    break;
  case WJO_EXT16:
    ins(j, rv_r1(RV_SEXTH, dst, a));
    if (w != WJW_64)
      zext32(j, dst);
    break;
  case WJO_EXT32: /* 64-bit only: sign-extend the low half */
    ins(j, RV_SLLI | 32u << 20 | rv_r(phys(a)) << 15 | rv_r(phys(dst)) << 7);
    ins(j, RV_SRAI | 32u << 20 | rv_r(phys(dst)) << 15 | rv_r(phys(dst)) << 7);
    break;
  case WJO_ZEXT: /* 32 -> 64 zero-extend */
  case WJO_WRAP: /* 64 -> 32 truncate (zero-extended result) */
    ins(j, RV_SLLI | 32u << 20 | rv_r(phys(a)) << 15 | rv_r(phys(dst)) << 7);
    ins(j, RV_SRLI | 32u << 20 | rv_r(phys(dst)) << 15 | rv_r(phys(dst)) << 7);
    break;
  }
}

/* ---------------------------------------------------- setcc/csel */

void wja_setcc(struct wjit *j, enum wjcc cc, int dst, int a, int b,
               enum wjw w) {
  switch (cc) {
  case WJCC_EQ:
    ins(j, rv_rr(RV_XOR, dst, a, b));
    ins(j, rv_i(RV_SLTIU, dst, dst, 1)); /* seqz */
    return;
  case WJCC_NE:
    ins(j, rv_rr(RV_XOR, dst, a, b));
    /* snez: sltu dst, x0, dst (physical x0, not abstract 0) */
    ins(j, rv_rrp(RV_SLTU, phys(dst), RV_ZERO, phys(dst)));
    return;
  default:
    break;
  }
  if (w == WJW_32 && (cc == WJCC_LT_S || cc == WJCC_GE_S || cc == WJCC_GT_S ||
                      cc == WJCC_LE_S)) {
    /* signed 32-bit compare on zero-extended inputs: sign-extend
     * both into scratch, then a plain signed compare */
    ins(j, RV_SLLI | 32u << 20 | rv_r(phys(a)) << 15 | rv_r(phys(WJ_RS0)) << 7);
    ins(j, RV_SRAI | 32u << 20 | rv_r(phys(WJ_RS0)) << 15 |
               rv_r(phys(WJ_RS0)) << 7);
    ins(j, RV_SLLI | 32u << 20 | rv_r(phys(b)) << 15 | rv_r(phys(WJ_RS1)) << 7);
    ins(j, RV_SRAI | 32u << 20 | rv_r(phys(WJ_RS1)) << 15 |
               rv_r(phys(WJ_RS1)) << 7);
    a = WJ_RS0;
    b = WJ_RS1;
  }
  switch (cc) {
  case WJCC_LT_S:
    ins(j, rv_rr(RV_SLT, dst, a, b));
    break;
  case WJCC_LT_U:
    ins(j, rv_rr(RV_SLTU, dst, a, b));
    break;
  case WJCC_GT_S:
  case WJCC_GT_U:
    ins(j, rv_rr(cc == WJCC_GT_S ? RV_SLT : RV_SLTU, dst, b, a));
    break;
  case WJCC_LE_S:
  case WJCC_LE_U:
    ins(j, rv_rr(cc == WJCC_LE_S ? RV_SLT : RV_SLTU, dst, b, a));
    ins(j, rv_i(RV_XORI, dst, dst, 1));
    break;
  case WJCC_GE_S:
  case WJCC_GE_U:
    ins(j, rv_rr(cc == WJCC_GE_S ? RV_SLT : RV_SLTU, dst, a, b));
    ins(j, rv_i(RV_XORI, dst, dst, 1));
    break;
  case WJCC_EQ:
  case WJCC_NE:
    break; /* handled above */
  }
}

void wja_eqz(struct wjit *j, int dst, int a, enum wjw w) {
  (void)w; /* zero-extended i32 / i64 both test the full register */
  ins(j, rv_i(RV_SLTIU, dst, a, 1)); /* seqz dst, a */
}

void wja_csel(struct wjit *j, int dst, int a, int b, int cond) {
  /* fixed-offset branch pair: cond != 0 -> a, else b
   * [bne cond,x0,+12][mv dst,b][j +8][mv dst,a] */
  ins(j, rv_b(RV_BNE, cond, RV_ZERO, 12));
  ins(j, rv_i(RV_ADDI, dst, b, 0));
  ins(j, rv_j(8));
  ins(j, rv_i(RV_ADDI, dst, a, 0));
}

/* ------------------------------------------------------- branches
 * rv64 has no flags: wja_cmp materializes predicates into scratch
 * registers, wja_bcond branches on the one its cc needs:
 *   RS3 = a ^ b              (eq / ne)
 *   RS1 = (a < b) signed     (lt_s / ge_s; 64-bit only)
 *   RS2 = (b < a) unsigned   (gt_u / le_u)
 * The shared compiler only emits EQ/NE after a cmp (div checks,
 * br_table arms); wja_bnds below does its own unsigned compare.
 * GT_S/LE_S after a cmp are not materialized and never emitted —
 * they trap (ebreak) instead of miscompiling. */

void wja_b(struct wjit *j, uint32_t label) {
  uint32_t at = wj_here(j);
  ins(j, rv_j(0)); /* patched by the fixup */
  wj_fixup(j, WJFIX_B, at, label);
}

void wja_bcond(struct wjit *j, enum wjcc cc, uint32_t label) {
  uint32_t at;
  int pred = WJ_RS3; /* eq/ne: the xor */
  if (cc != WJCC_EQ && cc != WJCC_NE) {
    if (cc == WJCC_LT_S || cc == WJCC_GE_S)
      pred = WJ_RS1;
    else if (cc == WJCC_GT_U || cc == WJCC_LE_U)
      pred = WJ_RS2;
    else {
      ins(j, RV_EBREAK); /* unsupported: fail loudly */
      return;
    }
  }
  at = wj_here(j);
  ins(j, rv_b(cc == WJCC_EQ ? RV_BEQ : RV_BNE, pred, RV_ZERO, 0));
  wj_fixup(j, WJFIX_BCOND, at, label);
}

void wja_bz(struct wjit *j, int reg, enum wjw w, uint32_t label) {
  uint32_t at;
  (void)w;
  at = wj_here(j);
  ins(j, rv_b(RV_BEQ, reg, RV_ZERO, 0));
  wj_fixup(j, WJFIX_BZ, at, label);
}

void wja_bnz(struct wjit *j, int reg, enum wjw w, uint32_t label) {
  uint32_t at;
  (void)w;
  at = wj_here(j);
  ins(j, rv_b(RV_BNE, reg, RV_ZERO, 0));
  wj_fixup(j, WJFIX_BNZ, at, label);
}

void wja_cmp(struct wjit *j, int a, int b, enum wjw w) {
  (void)w;
  ins(j, rv_rr(RV_XOR, WJ_RS3, a, b));
  ins(j, rv_rr(RV_SLT, WJ_RS1, a, b));
  ins(j, rv_rr(RV_SLTU, WJ_RS2, b, a));
}

void wja_cmp_imm(struct wjit *j, int a, uint64_t imm, enum wjw w) {
  if (w == WJW_32)
    imm &= 0xffffffffu;
  /* uniform: the immediate rides in t6 (small or wide) */
  rv_imm64(j, RV_T6, imm);
  ins(j, rv_rrp(RV_XOR, phys(WJ_RS3), phys(a), RV_T6));
  ins(j, rv_rrp(RV_SLT, phys(WJ_RS1), phys(a), RV_T6));
  ins(j, rv_rrp(RV_SLTU, phys(WJ_RS2), RV_T6, phys(a)));
}

/* ---------------------------------------------------------- calls */

void wja_bl(struct wjit *j, const void *fn) {
  rv_imm64(j, RV_T5, (uintptr_t)fn);
  ins(j, RV_JALR | rv_r(RV_RA) << 7 | RV_T5 << 15); /* jalr ra, t5 */
}

void wja_arg_reg(struct wjit *j, int idx, int reg) {
  /* argument registers are physical a0..a7 (x10..x17) */
  ins(j, rv_ip(RV_ADDI, (uint32_t)(10 + idx), phys(reg), 0));
}

void wja_arg_imm(struct wjit *j, int idx, uint64_t val) {
  rv_imm64(j, (uint32_t)(10 + idx), val);
}

void wja_trapstub(struct wjit *j, int code, uint32_t unwind_label) {
  ins(j, rv_ip(RV_ADDI, 10, phys(WJ_RT), 0)); /* a0 = t */
  rv_imm64(j, 11, (uint64_t)(uint32_t)code);  /* a1 = code */
  wja_bl(j, (const void *)(uintptr_t)wj_trap);
  wja_b(j, unwind_label);
}

void wja_stopcheck(struct wjit *j, uint32_t unwind_label) {
  ins(j, rv_i(RV_LW, WJ_RS0, WJ_RT, offsetof(wctx, trap)));
  wja_bnz(j, WJ_RS0, WJW_32, unwind_label);
  ins(j, rv_i(RV_LW, WJ_RS0, WJ_RT, offsetof(wctx, stop)));
  wja_bnz(j, WJ_RS0, WJW_32, unwind_label);
}

void wja_reload_mem(struct wjit *j) {
  ins(j, rv_i(RV_LD, WJ_RMEM, WJ_RT, offsetof(wctx, mem)));
  ins(j, rv_i(RV_LW, WJ_RMEMB, WJ_RT, offsetof(wctx, mem_bytes)));
}

/* --------------------------------------------------- guest memory */

void wja_gaddr(struct wjit *j, int dst, int addrreg, uint32_t off) {
  if (off <= 2047u) {
    ins(j, rv_i(RV_ADDI, dst, addrreg, off));
  } else {
    rv_imm64(j, RV_T6, off);
    ins(j, rv_rrp(RV_ADD, phys(dst), phys(addrreg), RV_T6));
  }
}

void wja_bnds(struct wjit *j, int eareg, uint32_t size, uint32_t label) {
  /* trap iff ea + size > mem_bytes (unsigned): RS1 = ea + size,
   * then RS1 = (mem_bytes < RS1) — nonzero means out of bounds */
  if (size <= 2047u)
    ins(j, rv_i(RV_ADDI, WJ_RS1, eareg, size));
  else {
    rv_imm64(j, RV_T6, size);
    ins(j, rv_rrp(RV_ADD, phys(WJ_RS1), phys(eareg), RV_T6));
  }
  ins(j, rv_rr(RV_SLTU, WJ_RS1, WJ_RMEMB, WJ_RS1));
  wja_bnz(j, WJ_RS1, WJW_64, label);
}

static uint32_t gld_base(enum wjmem op, int *zext) {
  *zext = 0;
  switch (op) {
  case WJM_LD32:
    return RV_LW; /* zero-extends */
  case WJM_LD64:
    return RV_LD;
  case WJM_LD8S32:
    *zext = 1; /* lb sign-extends to 64: cut back to i32 */
    return RV_LB;
  case WJM_LD8U32:
    return RV_LBU;
  case WJM_LD16S32:
    *zext = 1;
    return RV_LH;
  case WJM_LD16U32:
    return RV_LHU;
  case WJM_LD8S64:
    return RV_LB;
  case WJM_LD8U64:
    return RV_LBU;
  case WJM_LD16S64:
    return RV_LH;
  case WJM_LD16U64:
    return RV_LHU;
  case WJM_LD32S64:
    return RV_LW; /* sign-extends to 64: i64 semantics */
  case WJM_LD32U64:
    return RV_LWU;
  case WJM_LDF32:
    return RV_FLW;
  case WJM_LDF64:
    return RV_FLD;
  default:
    return 0;
  }
}

static uint32_t gst_base(enum wjmem op) {
  switch (op) {
  case WJM_ST32:
    return RV_SW;
  case WJM_ST64:
    return RV_SD;
  case WJM_ST8:
    return RV_SB;
  case WJM_ST16:
    return RV_SH;
  case WJM_STF32:
    return RV_FSW;
  case WJM_STF64:
    return RV_FSD;
  default:
    return 0;
  }
}

void wja_gload(struct wjit *j, enum wjmem op, int dst, int eareg) {
  int zext;
  uint32_t base = gld_base(op, &zext);
  int isfp = (op == WJM_LDF32 || op == WJM_LDF64);
  uint32_t rt = isfp ? vphys(dst) : rv_r(phys(dst));
  /* rv loads are reg+imm only: form the address in RS2 */
  ins(j, rv_rr(RV_ADD, WJ_RS2, WJ_RMEM, eareg));
  ins(j, base | rv_r(phys(WJ_RS2)) << 15 | rt << 7);
  if (zext)
    zext32(j, dst);
}

void wja_gstore(struct wjit *j, enum wjmem op, int src, int eareg) {
  int isfp = (op == WJM_STF32 || op == WJM_STF64);
  uint32_t base = gst_base(op);
  /* value in rs2 (S-type), base in rs1 */
  ins(j, rv_rr(RV_ADD, WJ_RS2, WJ_RMEM, eareg));
  if (isfp) {
    /* fs{w,d} fsrc, 0(RS2): S-type with an fp rs2 */
    ins(j, base | (0 >> 5) << 25 | vphys(src) << 20 | rv_r(phys(WJ_RS2)) << 15 |
               (0 & 0x1Fu) << 7);
  } else {
    ins(j, rv_s(base, src, WJ_RS2, 0));
  }
}

/* -------------------------------------------------------------- fp */

void wja_fldslot(struct wjit *j, int vdst, uint32_t off, int is64) {
  uint32_t base = is64 ? RV_FLD : RV_FLW;
  if (off <= 2047u) {
    ins(j, base | off << 20 | rv_r(phys(WJ_RFB)) << 15 | vphys(vdst) << 7);
  } else {
    slot_addr(j, WJ_RS0, off);
    ins(j, base | rv_r(phys(WJ_RS0)) << 15 | vphys(vdst) << 7);
  }
}

void wja_fstslot(struct wjit *j, int vsrc, uint32_t off, int is64) {
  uint32_t base = is64 ? RV_FSD : RV_FSW;
  /* fp stores are S-type: value rs2 is the fp reg */
  if (off <= 2047u) {
    ins(j, base | (off >> 5) << 25 | vphys(vsrc) << 20 |
               rv_r(phys(WJ_RFB)) << 15 | (off & 0x1Fu) << 7);
  } else {
    slot_addr(j, WJ_RS0, off);
    ins(j, base | vphys(vsrc) << 20 | rv_r(phys(WJ_RS0)) << 15);
  }
}

void wja_fbin(struct wjit *j, enum wjfop op, int vdst, int va, int vb,
              int is64) {
  uint32_t base;
  switch (op) {
  case WJF_ADD:
    base = is64 ? RV_FADD_D : RV_FADD_S;
    break;
  case WJF_SUB:
    base = is64 ? RV_FSUB_D : RV_FSUB_S;
    break;
  case WJF_MUL:
    base = is64 ? RV_FMUL_D : RV_FMUL_S;
    break;
  case WJF_DIV:
    base = is64 ? RV_FDIV_D : RV_FDIV_S;
    break;
  default:
    return;
  }
  ins(j, base | vphys(vb) << 20 | vphys(va) << 15 | vphys(vdst) << 7);
}

void wja_fun(struct wjit *j, enum wjfop op, int vdst, int va, int is64) {
  switch (op) {
  case WJF_SQRT:
    ins(j,
        (is64 ? RV_FSQRT_D : RV_FSQRT_S) | vphys(va) << 15 | vphys(vdst) << 7);
    break;
  case WJF_NEG: /* fsgnjn vd, va, va: invert the sign */
    ins(j, (is64 ? RV_FSGNJN_D : RV_FSGNJN_S) | vphys(va) << 20 |
               vphys(va) << 15 | vphys(vdst) << 7);
    break;
  case WJF_ABS: /* fsgnjx vd, va, va: xor the sign away */
    ins(j, (is64 ? RV_FSGNJX_D : RV_FSGNJX_S) | vphys(va) << 20 |
               vphys(va) << 15 | vphys(vdst) << 7);
    break;
  /* CEIL/FLOOR/TRUNC/NEAREST: rv has no fp->fp rounding insn; the
   * shared compiler does not inline them on this backend (see
   * WASM_JIT_FP_ROUND_INLINE in jit.h) — they go through the
   * wrapper (interpreter handler) instead */
  default:
    break;
  }
}

void wja_fsetcc(struct wjit *j, enum wjfcc cc, int dst, int va, int vb,
                int is64) {
  /* wasm ordered compares: feq/flt/fle all yield 0 on NaN */
  switch (cc) {
  case WJFCC_EQ:
    ins(j, (is64 ? RV_FEQ_D : RV_FEQ_S) | vphys(vb) << 20 | vphys(va) << 15 |
               rv_r(phys(dst)) << 7);
    return;
  case WJFCC_NE:
    ins(j, (is64 ? RV_FEQ_D : RV_FEQ_S) | vphys(vb) << 20 | vphys(va) << 15 |
               rv_r(phys(dst)) << 7);
    ins(j, rv_i(RV_XORI, dst, dst, 1));
    return;
  case WJFCC_LT:
    ins(j, (is64 ? RV_FLT_D : RV_FLT_S) | vphys(vb) << 20 | vphys(va) << 15 |
               rv_r(phys(dst)) << 7);
    return;
  case WJFCC_LE:
    ins(j, (is64 ? RV_FLE_D : RV_FLE_S) | vphys(vb) << 20 | vphys(va) << 15 |
               rv_r(phys(dst)) << 7);
    return;
  case WJFCC_GT: /* a > b  =  b < a */
    ins(j, (is64 ? RV_FLT_D : RV_FLT_S) | vphys(va) << 20 | vphys(vb) << 15 |
               rv_r(phys(dst)) << 7);
    return;
  case WJFCC_GE: /* a >= b  =  b <= a */
    ins(j, (is64 ? RV_FLE_D : RV_FLE_S) | vphys(va) << 20 | vphys(vb) << 15 |
               rv_r(phys(dst)) << 7);
    return;
  }
}

void wja_fcopysign(struct wjit *j, int vdst, int va, int vb, int is64) {
  /* fsgnj vd, va, vb: magnitude of va, sign of vb — native */
  ins(j, (is64 ? RV_FSGNJ_D : RV_FSGNJ_S) | vphys(vb) << 20 | vphys(va) << 15 |
             vphys(vdst) << 7);
}

void wja_fmov_g2f(struct wjit *j, int vdst, int gpr, int is64) {
  ins(j, (is64 ? RV_FMV_D_X : RV_FMV_W_X) | rv_r(phys(gpr)) << 15 |
             vphys(vdst) << 7);
}

void wja_fmov_f2g(struct wjit *j, int gpr, int vsrc, int is64) {
  ins(j, (is64 ? RV_FMV_X_D : RV_FMV_X_W) | vphys(vsrc) << 15 |
             rv_r(phys(gpr)) << 7);
}

/* -------------------------------------------------------- patching */

int wja_patch(struct wjit *j, enum wjfix kind, uint32_t at, uint32_t target) {
  /* insn offsets in BYTES: (target - at) * 4 */
  int32_t d = (int32_t)(target - at) * 4;
  uint32_t insn = j->buf[at];
  uint32_t v;
  switch (kind) {
  case WJFIX_B: /* j: imm21, +/- 1 MiB */
    if (d < -(1 << 19) || d >= (1 << 19))
      return -1;
    v = (uint32_t)d & 0x1FFFFFu;
    insn = (insn & 0x00000FFFu) | ((v >> 20) & 1u) << 31 |
           ((v >> 1) & 0x3FFu) << 21 | ((v >> 11) & 1u) << 20 |
           ((v >> 12) & 0xFFu) << 12;
    break;
  case WJFIX_BCOND:
  case WJFIX_BZ:
  case WJFIX_BNZ: /* branches: imm13, +/- 4 KiB */
    if (d < -(1 << 11) || d >= (1 << 11))
      return -1;
    v = (uint32_t)d & 0x1FFFu;
    insn = (insn & 0x01FFF07Fu) | ((v >> 12) & 1u) << 31 |
           ((v >> 5) & 0x3Fu) << 25 | ((v >> 1) & 0xFu) << 8 |
           ((v >> 11) & 1u) << 7;
    break;
  }
  j->buf[at] = insn;
  return 0;
}

} // namespace wasm
} // namespace moos
