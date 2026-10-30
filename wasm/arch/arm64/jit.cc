/* wasm/arch/arm64/jit.c — AArch64 (arm64) JIT backend.
 *
 * Implements the arch* emit interface (wasm/jit.hh) for AArch64.
 * Design rule (user): NO raw instruction encodings scattered in emit
 * logic — every encoding lives in the named table below (enum a64),
 * verified against llvm-mc (llvm-project/llvm/lib/Target/AArch64 as
 * reference; encodings re-generated with `llvm-mc -show-encoding` and
 * checked on hardware, 2026-10-24).
 *
 * Physical register map (abstract -> arm64):
 *   operand cache  x9..x13   (5, ROP*)
 *   pinned locals  x19..x23  (5, RLOC*, callee-saved)
 *   frame base     x28 (RFB), wctx x27 (RT)
 *   mem base x24 (RMEM), mem bytes x25 (RMEMB)
 *   scratch        x0, x1, x2, x8 (RS*; x16 for call targets)
 *   fp scratch     v0..v3 (transient within one translated op)
 * x19..x28 are saved/restored by the generated prologue/epilogue, so
 * nested C calls (wj_run, helpers, interpreter) are safe.
 */
#include "../../jit.hh"

#include <stddef.h>

namespace moos {
namespace wasm {

/* ------------------------------------------------ AArch64 encodings
 * Field layout (fixed parts of each encoding; registers/imm fields
 * are OR-ed in by the emitters): sf = bit 31 (64-bit), Rd = bits
 * 4..0, Rn = 9..5, Rm = 20..16. */

  /* data processing, shifted register: Rm<16, imm6<10, Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_ADD_REG = 0x0B000000;
 [[maybe_unused]] static constexpr uint32_t A64_ADDS_REG = 0x2B000000;
 [[maybe_unused]] static constexpr uint32_t A64_SUB_REG = 0x4B000000;
 [[maybe_unused]] static constexpr uint32_t A64_SUBS_REG = 0x6B000000; /* cmp a, b = subs xzr, a, b */
 [[maybe_unused]] static constexpr uint32_t A64_AND_REG = 0x0A000000;
 [[maybe_unused]] static constexpr uint32_t A64_ORR_REG = 0x2A000000; /* mov dst, src = orr dst, xzr, src */
 [[maybe_unused]] static constexpr uint32_t A64_EOR_REG = 0x4A000000;
  /* data processing, immediate: imm12<10, Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_ADD_IMM = 0x11000000;
 [[maybe_unused]] static constexpr uint32_t A64_ADDS_IMM = 0x31000000; /* adds (bounds checks) */
 [[maybe_unused]] static constexpr uint32_t A64_SUBS_IMM = 0x71000000; /* cmp reg, #imm12 */
  /* wide moves: hw<21, imm16<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_MOVZ = 0x52800000;
 [[maybe_unused]] static constexpr uint32_t A64_MOVK = 0x72800000;
 [[maybe_unused]] static constexpr uint32_t A64_MOVN = 0x12800000; /* movn w, #imm16 = ~imm16 */
  /* mul/div family */
 [[maybe_unused]] static constexpr uint32_t A64_MADD = 0x1B000000; /* + Ra<10; Ra=31 -> mul */
 [[maybe_unused]] static constexpr uint32_t A64_MSUB = 0x1B008000; /* rem = msub dst, a, a/b, b */
 [[maybe_unused]] static constexpr uint32_t A64_SDIV = 0x1AC00C00;
 [[maybe_unused]] static constexpr uint32_t A64_UDIV = 0x1AC00800;
  /* shifts (wasm counts mod width: native bottom-5/6-bit behavior) */
 [[maybe_unused]] static constexpr uint32_t A64_LSLV = 0x1AC02000;
 [[maybe_unused]] static constexpr uint32_t A64_LSRV = 0x1AC02400;
 [[maybe_unused]] static constexpr uint32_t A64_ASRV = 0x1AC02800;
 [[maybe_unused]] static constexpr uint32_t A64_RORV = 0x1AC02C00; /* rol = ror by negated count */
 [[maybe_unused]] static constexpr uint32_t A64_CLZ = 0x5AC01000;  /* one-source: Rm=31, Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_RBIT = 0x5AC00000; /* ctz = clz(rbit(a)) */
  /* select: Rm<16, cond<12, Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_CSEL = 0x1A800000;
 [[maybe_unused]] static constexpr uint32_t A64_CSET = 0x1A9F07E0; /* csinc dst, xzr, xzr, !cond; cond<12, Rn=xzr */
  /* extends (one-source): Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_SXTB_W = 0x13001C00;
 [[maybe_unused]] static constexpr uint32_t A64_SXTH_W = 0x13003C00;
 [[maybe_unused]] static constexpr uint32_t A64_SXTB_X = 0x93401C00;
 [[maybe_unused]] static constexpr uint32_t A64_SXTH_X = 0x93403C00;
 [[maybe_unused]] static constexpr uint32_t A64_SXTW = 0x93407C00;
  /* loads/stores, register offset [Rn, Rm]: Rm<16, Rn<5, Rt<0 */
 [[maybe_unused]] static constexpr uint32_t A64_LDRB_REG = 0x38606800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRH_REG = 0x78606800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRW_REG = 0xB8606800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRX_REG = 0xF8606800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRSBW_REG = 0x38E06800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRSBX_REG = 0x38A06800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRSHW_REG = 0x78E06800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRSHX_REG = 0x78A06800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRSW_REG = 0xB8A06800;
 [[maybe_unused]] static constexpr uint32_t A64_STRB_REG = 0x38206800;
 [[maybe_unused]] static constexpr uint32_t A64_STRH_REG = 0x78206800;
 [[maybe_unused]] static constexpr uint32_t A64_STRW_REG = 0xB8206800;
 [[maybe_unused]] static constexpr uint32_t A64_STRX_REG = 0xF8206800;
 [[maybe_unused]] static constexpr uint32_t A64_LDRS_REG = 0xBC606800; /* fp, V=1 */
 [[maybe_unused]] static constexpr uint32_t A64_LDRD_REG = 0xFC606800;
 [[maybe_unused]] static constexpr uint32_t A64_STRS_REG = 0xBC206800;
 [[maybe_unused]] static constexpr uint32_t A64_STRD_REG = 0xFC206800;
  /* loads/stores, unsigned immediate [Rn, #imm12*size] */
 [[maybe_unused]] static constexpr uint32_t A64_LDRW_IMM = 0xB9400000; /* ldr w zero-extends to 64 (i32 slots) */
 [[maybe_unused]] static constexpr uint32_t A64_LDRX_IMM = 0xF9400000;
 [[maybe_unused]] static constexpr uint32_t A64_STRW_IMM = 0xB9000000; /* str w zeroes upper half (i32 slots) */
 [[maybe_unused]] static constexpr uint32_t A64_STRX_IMM = 0xF9000000;
 [[maybe_unused]] static constexpr uint32_t A64_LDRS_IMM = 0xBD400000;
 [[maybe_unused]] static constexpr uint32_t A64_LDRD_IMM = 0xFD400000;
 [[maybe_unused]] static constexpr uint32_t A64_STRS_IMM = 0xBD000000;
 [[maybe_unused]] static constexpr uint32_t A64_STRD_IMM = 0xFD000000;
  /* fmov gpr <-> fpr: Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_FMOV_W_S = 0x1E260000; /* fmov w0, s0 */
 [[maybe_unused]] static constexpr uint32_t A64_FMOV_X_D = 0x9E660000; /* fmov x0, d0 */
 [[maybe_unused]] static constexpr uint32_t A64_FMOV_S_W = 0x1E270000; /* fmov s0, w0 */
 [[maybe_unused]] static constexpr uint32_t A64_FMOV_D_X = 0x9E670000; /* fmov d0, x0 */
  /* fp arith: Rm<16, Rn<5, Rd<0; d-variants add 0x400000 */
 [[maybe_unused]] static constexpr uint32_t A64_FADD = 0x1E202800;
 [[maybe_unused]] static constexpr uint32_t A64_FSUB = 0x1E203800;
 [[maybe_unused]] static constexpr uint32_t A64_FMUL = 0x1E200800;
 [[maybe_unused]] static constexpr uint32_t A64_FDIV = 0x1E201800;
  /* fp one-source: Rn<5, Rd<0 */
 [[maybe_unused]] static constexpr uint32_t A64_FSQRT = 0x1E21C000;
 [[maybe_unused]] static constexpr uint32_t A64_FNEG = 0x1E214000;
 [[maybe_unused]] static constexpr uint32_t A64_FABS = 0x1E20C000;
 [[maybe_unused]] static constexpr uint32_t A64_FRINTN = 0x1E244000; /* nearest, ties to even */
 [[maybe_unused]] static constexpr uint32_t A64_FRINTP = 0x1E24C000; /* ceil */
 [[maybe_unused]] static constexpr uint32_t A64_FRINTM = 0x1E254000; /* floor */
 [[maybe_unused]] static constexpr uint32_t A64_FRINTZ = 0x1E25C000; /* trunc */
  /* fp compare/select: FCMP Rm<16, Rn<5; FCSEL +cond<12 */
 [[maybe_unused]] static constexpr uint32_t A64_FCMP = 0x1E202000;
 [[maybe_unused]] static constexpr uint32_t A64_FCSEL = 0x1E200C00;
  /* branches */
 [[maybe_unused]] static constexpr uint32_t A64_B = 0x14000000;     /* imm26<0 */
 [[maybe_unused]] static constexpr uint32_t A64_BCOND = 0x54000000; /* cond<0, imm19<5 (cond is bits 3:0!) */
 [[maybe_unused]] static constexpr uint32_t A64_CBZ = 0x34000000;   /* imm19<5, Rt<0 (64-bit: +sf) */
 [[maybe_unused]] static constexpr uint32_t A64_CBNZ = 0x35000000;
 [[maybe_unused]] static constexpr uint32_t A64_BLR = 0xD63F0000; /* Rn<5 */
 [[maybe_unused]] static constexpr uint32_t A64_RET = 0xD65F03C0;
  /* generated frame (fixed pairs; imm7 fields are baked in) */
 [[maybe_unused]] static constexpr uint32_t A64_STP_PRE96 = 0xA9BA7BFD;  /* stp x29, x30, [sp, #-96]! */
 [[maybe_unused]] static constexpr uint32_t A64_STP16 = 0xA9000000;      /* stp pair, [sp, #16 + i*16], imm7<15 */
 [[maybe_unused]] static constexpr uint32_t A64_LDP16 = 0xA9400000;      /* ldp pair, same layout */
 [[maybe_unused]] static constexpr uint32_t A64_LDP_POST96 = 0xA8C67BFD; /* ldp x29, x30, [sp], #96 */
 [[maybe_unused]] static constexpr uint32_t A64_SF = 0x80000000;         /* sf bit */


/* arm64 condition codes (b.cond/csel/cset field values) */
 [[maybe_unused]] static constexpr uint32_t A64CC_EQ = 0;
 [[maybe_unused]] static constexpr uint32_t A64CC_NE = 1;
 [[maybe_unused]] static constexpr uint32_t A64CC_HS = 2;
 [[maybe_unused]] static constexpr uint32_t A64CC_LO = 3;
 [[maybe_unused]] static constexpr uint32_t A64CC_MI = 4;
 [[maybe_unused]] static constexpr uint32_t A64CC_PL = 5;
 [[maybe_unused]] static constexpr uint32_t A64CC_VS = 6;
 [[maybe_unused]] static constexpr uint32_t A64CC_VC = 7;
 [[maybe_unused]] static constexpr uint32_t A64CC_HI = 8;
 [[maybe_unused]] static constexpr uint32_t A64CC_LS = 9;
 [[maybe_unused]] static constexpr uint32_t A64CC_GE = 10;
 [[maybe_unused]] static constexpr uint32_t A64CC_LT = 11;
 [[maybe_unused]] static constexpr uint32_t A64CC_GT = 12;
 [[maybe_unused]] static constexpr uint32_t A64CC_LE = 13;


/* --------------------------------------------------- field helpers */

static uint32_t a64_sf(enum width w) { return w == W64 ? A64_SF : 0; }

/* abstract -> physical register table (the link-time "table set") */
static constexpr uint8_t wj_map[NREGS] = {
    [ROP0] = 9,   [ROP1] = 10,  [ROP2] = 11,  [ROP3] = 12,
    [ROP4] = 13,  [RLOC0] = 19, [RLOC1] = 20, [RLOC2] = 21,
    [RLOC3] = 22, [RLOC4] = 23, [RFB] = 28,   [RT] = 27,
    [RMEM] = 24,  [RMEMB] = 25, [RS0] = 0,    [RS1] = 1,
    [RS2] = 2,    [RS3] = 8,
};
static uint32_t phys(int r) { return wj_map[r]; }
static uint32_t vphys(int v) { return (uint32_t)v & 31u; }
static uint32_t a64_r(int r) { return (uint32_t)r & 31u; }
/* abstract-register field packs: these map through wj_map */
/* Rm<16, Rn<5, Rd<0 */
static uint32_t a64_rr(int rd, int rn, int rm) {
  return a64_r(phys(rm)) << 16 | a64_r(phys(rn)) << 5 | a64_r(phys(rd));
}

/* ------------------------------------------------- emit primitives */

static void ins(struct jit &j, uint32_t enc) { put32(j, enc); }

/* wide immediate chain into a PHYSICAL arm64 register */
static void a64_imm(struct jit &j, uint32_t rd, uint64_t v, enum width w) {
  int n = w == W64 ? 4 : 2;
  uint32_t sf = a64_sf(w);
  int first = 1;
  for (int hw = 0; hw < n; hw++) {
    uint32_t piece = (uint32_t)(v >> (16 * hw)) & 0xffffu;
    if (first) {
      /* movn shortcut for small negatives (w) */
      if (w == W32 && piece == 0xffffu && (~v & 0xffffffffu) <= 0xffffu)
        break;
      ins(j, A64_MOVZ | sf | (uint32_t)hw << 21 | piece << 5 | rd);
      first = 0;
    } else if (piece) {
      ins(j, A64_MOVK | sf | (uint32_t)hw << 21 | piece << 5 | rd);
    }
  }
  if (w == W32 && first) { /* took the movn shortcut */
    ins(j, A64_MOVN | (~v & 0xffffu) << 5 | rd);
  }
}

/* ------------------------------------------------------ prologue */

/* stp/ldp x(2i+19), x(2i+20), [sp, #(16 + 16i)] — the callee-save frame.
 * imm7 (bits 21:15) is the byte offset / 8 and MUST be encoded: the
 * pairs live at +16..+80, right above the x29/x30 pair at +0/+8. */
static uint32_t a64_pair(uint32_t base, int i) {
  return base | (uint32_t)(16 + 16 * i) / 8 << 15 |
         (uint32_t)(2 * i + 20) << 10 | 31u << 5 | (uint32_t)(2 * i + 19);
}

static void prologue(struct jit &j) {
  ins(j, A64_STP_PRE96);
  for (int i = 0; i < 5; i++)
    ins(j, a64_pair(A64_STP16, i));
  /* entry args: x0 = fb, x1 = wctx: orr dst, src, xzr */
  ins(j, A64_ORR_REG | A64_SF | 0x1Fu << 16 | 0u << 5 |
             a64_r(phys(RFB))); /* mov x28, x0 */
  ins(j, A64_ORR_REG | A64_SF | 0x1Fu << 16 | 1u << 5 |
             a64_r(phys(RT))); /* mov x27, x1 */
  arch.reload_mem(j);
}

static void epilogue_common(struct jit &j) {
  for (int i = 0; i < 5; i++)
    ins(j, a64_pair(A64_LDP16, i));
  ins(j, A64_LDP_POST96);
  ins(j, A64_RET);
}

static void epilogue_ret(struct jit &j, uint32_t nresults) {
  /* wasm_ret_move(t, n): moves results to ret_sp, pops the frame */
  ins(j, A64_ORR_REG | A64_SF | 0x1Fu << 16 |
             a64_r(phys(RT)) << 5); /* mov x0, x27 */
  a64_imm(j, 1, nresults, W32);     /* mov w1, #n */
  a64_imm(j, 16, (uintptr_t)(void *)wasm_ret_move, W64);
  ins(j, A64_BLR | 16u << 5);
  epilogue_common(j);
}

static void epilogue_unwind(struct jit &j) { epilogue_common(j); }

/* ---------------------------------------------------------- moves */

static void mov(struct jit &j, int dst, int src, enum width w) {
  /* orr dst, xzr, src — the canonical register mov (xzr = 31 raw) */
  ins(j, A64_ORR_REG | a64_sf(w) | 0x1Fu << 16 | a64_r(phys(src)) << 5 |
             a64_r(phys(dst)));
}

static void zero(struct jit &j, int dst) {
  ins(j, A64_ORR_REG | A64_SF | 0x1Fu << 16 | 0x1Fu << 5 |
             a64_r(phys(dst))); /* mov dst, xzr */
}

static void imm(struct jit &j, int dst, uint64_t val, enum width w) {
  a64_imm(j, a64_r(phys(dst)), w == W32 ? val & 0xffffffffu : val, w);
}

/* --------------------------------------------------- frame slots */

/* tmp = fb + off (byte offset from the frame base) */
static void slot_addr(struct jit &j, int tmp, uint32_t off) {
  if (off <= 4095u) {
    /* ADD imm12 is UNSCALED (unlike LDR/STR, whose imm12 scales by
     * the access size) — the byte offset goes in verbatim */
    ins(j, A64_ADD_IMM | A64_SF | off << 10 | a64_r(phys(RFB)) << 5 |
               a64_r(phys(tmp)));
  } else {
    a64_imm(j, a64_r(phys(tmp)), off, W64);
    ins(j, A64_ADD_REG | A64_SF | a64_rr(tmp, RFB, tmp));
  }
}

static void ldslot(struct jit &j, int dst, uint32_t off, enum width w) {
  if (w == W64 && off <= 4095u * 8) {
    ins(j, A64_LDRX_IMM | off / 8 << 10 | a64_r(phys(RFB)) << 5 |
               a64_r(phys(dst)));
  } else if (w == W32 && off <= 4095u * 4) {
    /* ldr w zero-extends to 64 — the i32 slot invariant */
    ins(j, A64_LDRW_IMM | off / 4 << 10 | a64_r(phys(RFB)) << 5 |
               a64_r(phys(dst)));
  } else {
    slot_addr(j, RS0, off);
    ins(j, A64_LDRX_IMM | a64_r(phys(RS0)) << 5 | a64_r(phys(dst)));
  }
}

static void stslot(struct jit &j, int src, uint32_t off, enum width w) {
  if (w == W64 && off <= 4095u * 8) {
    ins(j, A64_STRX_IMM | off / 8 << 10 | a64_r(phys(RFB)) << 5 |
               a64_r(phys(src)));
  } else if (w == W32 && off <= 4095u * 4) {
    /* str w zeroes the upper half of the u64 slot — i32 invariant */
    ins(j, A64_STRW_IMM | off / 4 << 10 | a64_r(phys(RFB)) << 5 |
               a64_r(phys(src)));
  } else {
    slot_addr(j, RS0, off);
    ins(j, A64_STRX_IMM | a64_r(phys(RS0)) << 5 | a64_r(phys(src)));
  }
}

static void set_sp(struct jit &j, uint32_t off) {
  slot_addr(j, RS0, off); /* RS0 = fb + off */
  ins(j, A64_STRX_IMM | offsetof(wctx, sp) / 8 << 10 | a64_r(phys(RT)) << 5 |
             a64_r(phys(RS0)));
}

/* ------------------------------------------------------------ alu */

static constexpr uint32_t alu_base_enc[] = {
    [ALU_ADD] = A64_ADD_REG,
    [ALU_SUB] = A64_SUB_REG,
    [ALU_AND] = A64_AND_REG,
    [ALU_OR] = A64_ORR_REG,
    [ALU_XOR] = A64_EOR_REG,
    [ALU_SHL] = A64_LSLV,
    [ALU_SHRS] = A64_ASRV,
    [ALU_SHRU] = A64_LSRV,
    [ALU_ROTR] = A64_RORV,
    [ALU_DIVS] = A64_SDIV,
    [ALU_DIVU] = A64_UDIV,
};
static uint32_t alu_base(enum alu_op op) {
  return op < sizeof(alu_base_enc) / sizeof(alu_base_enc[0]) ? alu_base_enc[op] : 0;
}

static void alu(struct jit &j, enum alu_op op, int dst, int a, int b, enum width w) {
  uint32_t sf = a64_sf(w);
  switch (op) {
  case ALU_ADD:
  case ALU_SUB:
  case ALU_AND:
  case ALU_OR:
  case ALU_XOR:
  case ALU_SHL:
  case ALU_SHRS:
  case ALU_SHRU:
  case ALU_ROTR:
  case ALU_DIVS:
  case ALU_DIVU:
    ins(j, alu_base(op) | sf | a64_rr(dst, a, b));
    break;
  case ALU_MUL:
    /* madd dst, a, b, xzr */
    ins(j, A64_MADD | sf | a64_r(phys(b)) << 16 | 0x1Fu << 10 |
               a64_r(phys(a)) << 5 | a64_r(phys(dst)));
    break;
  case ALU_ROTL:
    /* rol = ror by negated count: neg RS0 = sub RS0, xzr, RS0 */
    arch.mov(j, RS0, b, w);
    ins(j, A64_SUB_REG | sf | a64_r(phys(RS0)) << 16 | 0x1Fu << 5 |
               a64_r(phys(RS0)));
    ins(j, A64_RORV | sf | a64_rr(dst, a, RS0));
    break;
  case ALU_CTZ:
    /* one-source ops have NO Rm field (bits 20:16 are fixed pattern):
     * plain Rn/Rd packs, never a64_rn */
    ins(j, A64_RBIT | sf | a64_r(phys(a)) << 5 | a64_r(phys(RS0)));
    ins(j, A64_CLZ | sf | a64_r(phys(RS0)) << 5 | a64_r(phys(dst)));
    break;
  case ALU_CLZ:
    ins(j, A64_CLZ | sf | a64_r(phys(a)) << 5 | a64_r(phys(dst)));
    break;
  case ALU_REMS: /* INT_MIN % -1 == 0: sdiv gives INT_MIN, msub 0 */
  case ALU_REMU:
    ins(j, (op == ALU_REMS ? A64_SDIV : A64_UDIV) | sf | a64_rr(RS0, a, b));
    /* msub dst, quo(RS0), b, a: dst = a - quo*b = a % b */
    ins(j, A64_MSUB | sf | a64_r(phys(b)) << 16 | a64_r(phys(a)) << 10 |
               a64_r(phys(RS0)) << 5 | a64_r(phys(dst)));
    break;
  case ALU_EXT8:
  case ALU_EXT16:
  case ALU_EXT32: {
    /* SBFM-class: bits 21:16 are the immr FIELD, not Rm — a plain
     * Rn/Rd pack; a64_rn's Rm=31 would corrupt immr into sbfx */
    uint32_t base = op == ALU_EXT8    ? (w == W64 ? A64_SXTB_X : A64_SXTB_W)
                    : op == ALU_EXT16 ? (w == W64 ? A64_SXTH_X : A64_SXTH_W)
                                      : A64_SXTW;
    ins(j, base | a64_r(phys(a)) << 5 | a64_r(phys(dst)));
    break;
  }
  case ALU_ZEXT: /* mov w clears upper */
  case ALU_WRAP: /* mov w truncates + zero-extends */
    arch.mov(j, dst, a, W32);
    break;
  }
}

/* ---------------------------------------------------- setcc/csel */

static constexpr uint32_t cc_map_enc[] = {
    [CC_EQ] = A64CC_EQ,
    [CC_NE] = A64CC_NE,
    [CC_LT_S] = A64CC_LT,
    [CC_LT_U] = A64CC_LO,
    [CC_GT_S] = A64CC_GT,
    [CC_GT_U] = A64CC_HI,
    [CC_LE_S] = A64CC_LE,
    [CC_LE_U] = A64CC_LS,
    [CC_GE_S] = A64CC_GE,
    [CC_GE_U] = A64CC_HS,
};
static uint32_t cc_map(enum cc cc) {
  return cc < sizeof(cc_map_enc) / sizeof(cc_map_enc[0]) ? cc_map_enc[cc] : A64CC_EQ;
}

static void setcc(struct jit &j, enum cc cc, int dst, int a, int b,
               enum width w) {
  ins(j, A64_SUBS_REG | a64_sf(w) | a64_r(phys(b)) << 16 | a64_r(phys(a)) << 5 |
             0x1Fu); /* cmp a, b */
  ins(j, A64_CSET | a64_sf(w) | (cc_map(cc) ^ 1) << 12 | a64_r(phys(dst)));
}

static void eqz(struct jit &j, int dst, int a, enum width w) {
  ins(j, A64_SUBS_IMM | a64_sf(w) | a64_r(phys(a)) << 5 | 0x1Fu);
  ins(j, A64_CSET | a64_sf(w) | (A64CC_EQ ^ 1) << 12 | a64_r(phys(dst)));
}

static void csel(struct jit &j, int dst, int a, int b, int cond) {
  ins(j, A64_SUBS_IMM | a64_r(phys(cond)) << 5 | 0x1Fu); /* cmp w, #0 */
  ins(j, A64_CSEL | A64_SF | a64_r(phys(b)) << 16 | A64CC_NE << 12 |
             a64_r(phys(a)) << 5 | a64_r(phys(dst)));
}

/* ------------------------------------------------------- branches */

static void b(struct jit &j, uint32_t label) {
  uint32_t at = here(j);
  ins(j, A64_B);
  add_fixup(j, FIX_B, at, label);
}

static void bcond(struct jit &j, enum cc cc, uint32_t label) {
  uint32_t at = here(j);
  ins(j, A64_BCOND | cc_map(cc)); /* cond at bits 3:0 */
  add_fixup(j, FIX_BCOND, at, label);
}

static void bz(struct jit &j, int reg, enum width w, uint32_t label) {
  uint32_t at = here(j);
  ins(j, A64_CBZ | a64_sf(w) | a64_r(phys(reg)));
  add_fixup(j, FIX_BZ, at, label);
}

static void bnz(struct jit &j, int reg, enum width w, uint32_t label) {
  uint32_t at = here(j);
  ins(j, A64_CBNZ | a64_sf(w) | a64_r(phys(reg)));
  add_fixup(j, FIX_BNZ, at, label);
}

static void cmp(struct jit &j, int a, int b, enum width w) {
  ins(j, A64_SUBS_REG | a64_sf(w) | a64_r(phys(b)) << 16 | a64_r(phys(a)) << 5 |
             0x1Fu);
}

static void cmp_imm(struct jit &j, int a, uint64_t imm, enum width w) {
  if (imm <= 4095u) {
    ins(j, A64_SUBS_IMM | a64_sf(w) | imm << 10 | a64_r(phys(a)) << 5 | 0x1Fu);
  } else {
    a64_imm(j, a64_r(phys(RS0)), w == W32 ? imm & 0xffffffffu : imm, w);
    arch.cmp(j, a, RS0, w);
  }
}

/* ---------------------------------------------------------- calls */

static void bl(struct jit &j, const void *fn) {
  a64_imm(j, 16, (uintptr_t)fn, W64);
  ins(j, A64_BLR | 16u << 5);
}

static void arg_reg(struct jit &j, int idx, int reg) {
  /* argument registers are physical x0..x7 */
  ins(j,
      A64_ORR_REG | A64_SF | 0x1Fu << 16 | a64_r(phys(reg)) << 5 | a64_r(idx));
}

static void arg_imm(struct jit &j, int idx, uint64_t val) {
  a64_imm(j, a64_r(idx), val, W64);
}

/* trap stub: t->trap = code, then unwind */
static void trapstub(struct jit &j, int code, uint32_t unwind_label) {
  ins(j, A64_ORR_REG | A64_SF | 0x1Fu << 16 |
             a64_r(phys(RT)) << 5); /* mov x0, x27 */
  a64_imm(j, 1, (uint64_t)(uint32_t)code, W32);
  arch.bl(j, (const void *)(uintptr_t)set_trap);
  arch.b(j, unwind_label);
}

static void stopcheck(struct jit &j, uint32_t unwind_label) {
  ins(j, A64_LDRW_IMM | offsetof(wctx, trap) / 4 << 10 |
             a64_r(phys(RT)) << 5 | a64_r(phys(RS0)));
  arch.bnz(j, RS0, W32, unwind_label);
  ins(j, A64_LDRW_IMM | offsetof(wctx, stop) / 4 << 10 |
             a64_r(phys(RT)) << 5 | a64_r(phys(RS0)));
  arch.bnz(j, RS0, W32, unwind_label);
}

static void reload_mem(struct jit &j) {
  ins(j, A64_LDRX_IMM | offsetof(wctx, mem) / 8 << 10 |
             a64_r(phys(RT)) << 5 | a64_r(phys(RMEM)));
  ins(j, A64_LDRW_IMM | offsetof(wctx, mem_bytes) / 4 << 10 |
             a64_r(phys(RT)) << 5 | a64_r(phys(RMEMB)));
}

/* --------------------------------------------------- guest memory */

static void gaddr(struct jit &j, int dst, int addrreg, uint32_t off) {
  if (off <= 4095u) {
    ins(j, A64_ADD_IMM | A64_SF | off << 10 | a64_r(phys(addrreg)) << 5 |
               a64_r(phys(dst)));
  } else {
    a64_imm(j, a64_r(phys(RS0)), off, W64);
    ins(j, A64_ADD_REG | A64_SF | a64_rr(dst, addrreg, RS0));
  }
}

static void bnds(struct jit &j, int eareg, uint32_t size, uint32_t label) {
  /* trap iff ea + size > mem_bytes; adds never carries at these
   * widths (ea <= 2^33), so the sum is compared directly */
  ins(j, A64_ADDS_IMM | A64_SF | size << 10 | a64_r(phys(eareg)) << 5 |
             a64_r(phys(RS1))); /* adds RS1, ea, #size (ea kept) */
  arch.cmp(j, RS1, RMEMB, W64);
  arch.bcond(j, CC_GT_U, label);
}

static constexpr uint32_t gld_base_enc[] = {
    [MEM_LD32] = A64_LDRW_REG,
    [MEM_LD64] = A64_LDRX_REG,
    [MEM_LD8S32] = A64_LDRSBW_REG,
    [MEM_LD8U32] = A64_LDRB_REG,
    [MEM_LD16S32] = A64_LDRSHW_REG,
    [MEM_LD16U32] = A64_LDRH_REG,
    [MEM_LD8S64] = A64_LDRSBX_REG,
    [MEM_LD8U64] = A64_LDRB_REG,
    [MEM_LD16S64] = A64_LDRSHX_REG,
    [MEM_LD16U64] = A64_LDRH_REG,
    [MEM_LD32S64] = A64_LDRSW_REG,
    [MEM_LD32U64] = A64_LDRW_REG,
    [MEM_LDF32] = A64_LDRS_REG,
    [MEM_LDF64] = A64_LDRD_REG,
};
static uint32_t gld_base(enum mem_op op) {
  return op < sizeof(gld_base_enc) / sizeof(gld_base_enc[0]) ? gld_base_enc[op] : 0;
}

static constexpr uint32_t gst_base_enc[] = {
    [MEM_ST32] = A64_STRW_REG,
    [MEM_ST64] = A64_STRX_REG,
    [MEM_ST8] = A64_STRB_REG,
    [MEM_ST16] = A64_STRH_REG,
    [MEM_STF32] = A64_STRS_REG,
    [MEM_STF64] = A64_STRD_REG,
};
static uint32_t gst_base(enum mem_op op) {
  return op < sizeof(gst_base_enc) / sizeof(gst_base_enc[0]) ? gst_base_enc[op] : 0;
}

static void gload(struct jit &j, enum mem_op op, int dst, int eareg) {
  uint32_t rt =
      (op == MEM_LDF32 || op == MEM_LDF64) ? vphys(dst) : a64_r(phys(dst));
  ins(j,
      gld_base(op) | a64_r(phys(RMEM)) << 5 | rt | a64_r(phys(eareg)) << 16);
}

static void gstore(struct jit &j, enum mem_op op, int src, int eareg) {
  uint32_t rt =
      (op == MEM_STF32 || op == MEM_STF64) ? vphys(src) : a64_r(phys(src));
  ins(j,
      gst_base(op) | a64_r(phys(RMEM)) << 5 | rt | a64_r(phys(eareg)) << 16);
}

/* -------------------------------------------------------------- fp */

static constexpr uint32_t fbin_base_enc[] = {
    [FP_ADD] = A64_FADD,
    [FP_SUB] = A64_FSUB,
    [FP_MUL] = A64_FMUL,
    [FP_DIV] = A64_FDIV,
};
static uint32_t fbin_base(enum fp_op op) {
  return op < sizeof(fbin_base_enc) / sizeof(fbin_base_enc[0]) ? fbin_base_enc[op] : 0;
}

static uint32_t fun_base(enum fp_op op) {
  switch (op) {
  case FP_SQRT:
    return A64_FSQRT;
  case FP_NEG:
    return A64_FNEG;
  case FP_ABS:
    return A64_FABS;
  case FP_CEIL:
    return A64_FRINTP;
  case FP_FLOOR:
    return A64_FRINTM;
  case FP_TRUNC:
    return A64_FRINTZ;
  case FP_NEAREST:
    return A64_FRINTN; /* ties to even = wasm nearest */
  default:
    return 0;
  }
}

static uint32_t ftype(int is64) { return is64 ? 0x400000u : 0; }

static void fldslot(struct jit &j, int vdst, uint32_t off, int is64) {
  uint32_t base = is64 ? A64_LDRD_IMM : A64_LDRS_IMM;
  uint32_t scale = is64 ? 8 : 4;
  if (off <= 4095u * scale) {
    ins(j, base | off / scale << 10 | a64_r(phys(RFB)) << 5 | vphys(vdst));
  } else {
    slot_addr(j, RS0, off);
    ins(j, (is64 ? A64_LDRD_REG : A64_LDRS_REG) | a64_r(phys(RS0)) << 5 |
               vphys(vdst));
  }
}

static void fstslot(struct jit &j, int vsrc, uint32_t off, int is64) {
  uint32_t base = is64 ? A64_STRD_IMM : A64_STRS_IMM;
  uint32_t scale = is64 ? 8 : 4;
  if (off <= 4095u * scale) {
    ins(j, base | off / scale << 10 | a64_r(phys(RFB)) << 5 | vphys(vsrc));
  } else {
    slot_addr(j, RS0, off);
    ins(j, (is64 ? A64_STRD_REG : A64_STRS_REG) | a64_r(phys(RS0)) << 5 |
               vphys(vsrc));
  }
}

static void fbin(struct jit &j, enum fp_op op, int vdst, int va, int vb,
              int is64) {
  ins(j, fbin_base(op) | ftype(is64) | vphys(vb) << 16 | vphys(va) << 5 |
             vphys(vdst));
}

static void fun(struct jit &j, enum fp_op op, int vdst, int va, int is64) {
  ins(j, fun_base(op) | ftype(is64) | vphys(va) << 5 | vphys(vdst));
}

/* wasm ordered comparisons on fcmp flags (NaN sets NZCV=0011;
 * verified on hardware: eq->EQ, ne->NE, lt->MI, le->LS, gt->GT,
 * ge->GE produce exactly the wasm results with NaN operands) */
static constexpr uint32_t fcc_map_enc[] = {
    [FPCC_EQ] = A64CC_EQ,
    [FPCC_NE] = A64CC_NE,
    [FPCC_LT] = A64CC_MI,
    [FPCC_GT] = A64CC_GT,
    [FPCC_LE] = A64CC_LS,
    [FPCC_GE] = A64CC_GE,
};
static uint32_t fcc_map(enum fp_cc cc) {
  return cc < sizeof(fcc_map_enc) / sizeof(fcc_map_enc[0]) ? fcc_map_enc[cc] : A64CC_EQ;
}

static void fsetcc(struct jit &j, enum fp_cc cc, int dst, int va, int vb,
                int is64) {
  ins(j, A64_FCMP | ftype(is64) | vphys(vb) << 16 | vphys(va) << 5);
  ins(j, A64_CSET | (fcc_map(cc) ^ 1) << 12 | a64_r(phys(dst)));
}

static void fcopysign(struct jit &j, int vdst, int va, int vb, int is64) {
  /* dst = (va & ~sign) | (vb & sign) via gpr scratch */
  enum width w = is64 ? W64 : W32;
  uint32_t sf = a64_sf(w);
  uint64_t sign = is64 ? 0x8000000000000000ull : 0x80000000u;
  uint64_t mask = is64 ? 0x7fffffffffffffffull : 0x7fffffffull;
  arch.fmov_f2g(j, RS0, va, is64);
  arch.fmov_f2g(j, RS1, vb, is64);
  a64_imm(j, a64_r(phys(RS2)), mask, w);
  ins(j, A64_AND_REG | sf | a64_rr(RS0, RS0, RS2));
  a64_imm(j, a64_r(phys(RS2)), sign, w);
  ins(j, A64_AND_REG | sf | a64_rr(RS1, RS1, RS2));
  ins(j, A64_ORR_REG | sf | a64_rr(RS0, RS0, RS1));
  arch.fmov_g2f(j, vdst, RS0, is64);
}

static void fmov_g2f(struct jit &j, int vdst, int gpr, int is64) {
  ins(j, (is64 ? A64_FMOV_D_X : A64_FMOV_S_W) | a64_r(phys(gpr)) << 5 |
             vphys(vdst));
}

static void fmov_f2g(struct jit &j, int gpr, int vsrc, int is64) {
  ins(j, (is64 ? A64_FMOV_X_D : A64_FMOV_W_S) | vphys(vsrc) << 5 |
             a64_r(phys(gpr)));
}

/* -------------------------------------------------------- patching */

static int patch(struct jit &j, enum fix_kind kind, uint32_t at, uint32_t target) {
  int32_t d = (int32_t)(target - at);
  uint32_t insn = j.buf[at];
  switch (kind) {
  case FIX_B:
    if (d < -(1 << 27) || d >= (1 << 27))
      return -1;
    insn = (insn & 0xFC000000u) | ((uint32_t)d & 0x03FFFFFFu);
    break;
  case FIX_BCOND:
  case FIX_BZ:
  case FIX_BNZ:
    if (d < -(1 << 18) || d >= (1 << 18))
      return -1;
    insn = (insn & 0xFF00001Fu) | ((uint32_t)d & 0x0007FFFFu) << 5;
    break;
  }
  j.buf[at] = insn;
  return 0;
}


/* --------------------------- backend ops table (arch_ops in jit.hh):
 * the single per-target interface; entries reference the static
 * emit functions above (link-time selection via the extern). */
extern const arch_ops arch = {
    .prologue = prologue,
    .epilogue_ret = epilogue_ret,
    .epilogue_unwind = epilogue_unwind,
    .mov = mov,
    .zero = zero,
    .imm = imm,
    .ldslot = ldslot,
    .stslot = stslot,
    .set_sp = set_sp,
    .alu = alu,
    .setcc = setcc,
    .eqz = eqz,
    .csel = csel,
    .b = b,
    .bcond = bcond,
    .bz = bz,
    .bnz = bnz,
    .cmp = cmp,
    .cmp_imm = cmp_imm,
    .bl = bl,
    .arg_reg = arg_reg,
    .arg_imm = arg_imm,
    .trapstub = trapstub,
    .stopcheck = stopcheck,
    .reload_mem = reload_mem,
    .gaddr = gaddr,
    .bnds = bnds,
    .gload = gload,
    .gstore = gstore,
    .fldslot = fldslot,
    .fstslot = fstslot,
    .fbin = fbin,
    .fun = fun,
    .fsetcc = fsetcc,
    .fcopysign = fcopysign,
    .fmov_g2f = fmov_g2f,
    .fmov_f2g = fmov_f2g,
    .patch = patch,
};

} // namespace wasm
} // namespace moos
