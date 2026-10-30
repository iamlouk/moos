/* wasm/jit.hh — interface between the engine (wasm.h), the shared JIT
 * compiler (wasm/jit.cc) and the architecture backends
 * (wasm/arch/<arch>/jit.c).
 *
 * Design: the shared compiler translates the interpreter's
 * pre-resolved slot IR (same control-flow/height bookkeeping — no
 * duplicated semantics) into native code. Exactly ONE backend is
 * linked in: it provides the instruction-encoding tables and the
 * emit helpers below (link-time selection), plus the small runtime
 * entry (wj_run). Everything here is freestanding C11.
 *
 * Calling/frame protocol (shared with the interpreter):
 *   - a jit function is entered via wj_run as a plain C call
 *     void code(uint64_t *fb, wctx *t); its wasm frame was pushed by
 *     the caller (wasm_frame_push / CALL_BODY) exactly like for an
 *     interpreted function (entry goes through the op_jit_enter
 *     thunk slot so both engines are interchangeable);
 *   - wasm operands live in the shared slot pool at fb-relative
 *     offsets; the top-k operands and the first NLOC locals are
 *     cached in registers (spilled/flushed at labels, calls and
 *     helper sites);
 *   - returns/traps unwind by plain C returns: the epilogue calls
 *     wasm_ret_move (results + frame pop) and returns; after every
 *     helper/inter-op call generated code checks t->trap/t->stop and
 *     unwinds if set. No setjmp/longjmp — kernel portable.
 */
#ifndef MOOSK_WASM_JIT_H
#define MOOSK_WASM_JIT_H

#include "wasm.hh"

namespace moos {
namespace wasm {

/* ------------------------------------------------- abstract registers
 * The shared compiler works with abstract registers; the backend maps
 * them to physical registers via its link-time table. */
enum {
  ROP0, /* operand cache (top-k stack values) */
  ROP1,
  ROP2,
  ROP3,
  ROP4,
  RLOC0, /* first NLOC locals pinned in registers */
  RLOC1,
  RLOC2,
  RLOC3,
  RLOC4,
  RFB,   /* frame base (locals base, fb-relative addressing) */
  RT,    /* wctx */
  RMEM,  /* t->mem (reloaded after helper calls: grow may move it) */
  RMEMB, /* t->mem_bytes (ditto) */
  RS0,   /* scratch (transient; not live across helper calls) */
  RS1,
  RS2,
  RS3,
  NREGS,
};
static constexpr int NROP = 5, NLOC = 5;
/* fp scratch vector regs (transient within one translated op) */
enum { V0, V1, V2, V3, NVREG = 4 };

/* backend capability: 1 = the backend implements FP_CEIL / FLOOR /
 * TRUNC / NEAREST inline (arm64: frint*). 0 = rv64 (no fp->fp
 * rounding instruction): those four ops go through the wrapper
 * (interpreter handler) instead of fun. */
#ifdef WASM_JIT_ARCH_RV64
#define WASM_JIT_FP_ROUND_INLINE 0
#else
#define WASM_JIT_FP_ROUND_INLINE 1
#endif

enum width { W32, W64 };

enum cc {
  CC_EQ,
  CC_NE,
  CC_LT_S,
  CC_LT_U,
  CC_GT_S,
  CC_GT_U,
  CC_LE_S,
  CC_LE_U,
  CC_GE_S,
  CC_GE_U,
};

/* integer alu ops (dst may alias a; b is never dst) */
enum alu_op {
  ALU_ADD,
  ALU_SUB,
  ALU_MUL,
  ALU_AND,
  ALU_OR,
  ALU_XOR,
  ALU_SHL, /* wasm semantics: count mod width */
  ALU_SHRS,
  ALU_SHRU,
  ALU_ROTL,
  ALU_ROTR,
  ALU_CLZ,
  ALU_CTZ,
  ALU_DIVS, /* caller emits the div-by-zero trap check */
  ALU_DIVU,
  ALU_REMS, /* INT_MIN % -1 == 0 must hold */
  ALU_REMU,
  ALU_EXT8, /* sign-extend 8 -> width of dst */
  ALU_EXT16,
  ALU_EXT32, /* 64-bit only */
  ALU_ZEXT,  /* 32 -> 64 zero-extend */
  ALU_WRAP,  /* 64 -> 32 (result zero-extended) */
};

/* fp ops */
enum fp_op {
  FP_ADD,
  FP_SUB,
  FP_MUL,
  FP_DIV,
  FP_SQRT,
  FP_NEG,
  FP_ABS,
  FP_CEIL,
  FP_FLOOR,
  FP_TRUNC,
  FP_NEAREST, /* ties to even */
};
/* fp compare conditions (for fsetcc) */
enum fp_cc {
  FPCC_EQ,
  FPCC_NE, /* unordered-aware != (cset via... backend picks encoding) */
  FPCC_LT,
  FPCC_GT,
  FPCC_LE,
  FPCC_GE,
};

/* guest-memory access shapes (endianness: little, like the engine) */
enum mem_op {
  MEM_LD32, /* i32.load */
  MEM_LD64,
  MEM_LD8S32, /* i32.load8_s */
  MEM_LD8U32,
  MEM_LD16S32,
  MEM_LD16U32,
  MEM_LD8S64,
  MEM_LD8U64,
  MEM_LD16S64,
  MEM_LD16U64,
  MEM_LD32S64,
  MEM_LD32U64,
  MEM_LDF32,
  MEM_LDF64,
  MEM_ST32,
  MEM_ST64,
  MEM_ST8,
  MEM_ST16,
  MEM_STF32,
  MEM_STF64,
};

/* branch fixup kinds (encoding field layout is backend knowledge) */
enum fix_kind { FIX_B, FIX_BCOND, FIX_BZ, FIX_BNZ };

/* ------------------------------------------------------- jit state */

struct jfunc {
  void *code; /* published entry (exec page) */
};

struct jit {
  wasm_alloc *al;
  uint32_t *buf; /* code buffer, u32 insns */
  uint32_t len, cap;
  struct fixup {
    uint32_t at; /* insn index in buf */
    uint32_t label;
    enum fix_kind kind;
  } *fixups;
  uint32_t nfixups, fixcap;
  uint32_t *lab_at; /* label -> insn index (bound) */
  uint32_t nlab, labcap;
  struct jfunc *fns; /* per compiled function */
  uint32_t nfns;
  wslot *thunks; /* op_jit_enter entry per compiled function */
  int oom;       /* code buffer growth failed */
  int published;
  void *exec; /* published code (host exec page) */
  size_t exec_len;
};

/* shared code-buffer helpers (jit.c) — used by the backend emitters */
void put32(struct jit &j, uint32_t insn);
static inline uint32_t here(const struct jit &j) { return j.len; }
uint32_t label_new(struct jit &j);
void bind_label(struct jit &j, uint32_t label);
void add_fixup(struct jit &j, enum fix_kind kind, uint32_t at, uint32_t label);

/* shared runtime helpers (jit.c) callable from generated code */
void set_trap(wctx *t, int code);
void call(wctx *t, const wcallobj *cb);
void call_indirect(wctx *t, uint32_t tableidx, uint32_t typeidx);
/* generic wrapper: run any wrapper-callable interpreter handler on a
 * fake slot (see wasm.h) — semantics are shared with the interpreter */
void slotop(wctx *t, void (*fn)(wctx *, const wslot *), uint32_t a,
               uint32_t b, uint32_t c, uint32_t d, const void *aux);
/* br transfer for big arities: move top n to fb+abs_height */
void br_move(wctx *t, uint32_t abs_height, uint32_t n);
/* br_table for big table counts: pick + transfer (unless func-level
 * keep); returns the chosen target's slot index relative to base —
 * the caller branches to that slot's label */
uint32_t br_table(wctx *t, const wslot *pc, const wslot *base);

/* ------------------------------------------- backend ops table
 * The ONE table format shared code talks to (jit.cc calls arch.<op>).
 * Each backend fills it from its minimal encoding helpers +
 * register map (link-time selection via the extern below). */
struct arch_ops {
  void (*prologue)(struct jit &j);
  void (*epilogue_ret)(struct jit &j, uint32_t nresults);
  void (*epilogue_unwind)(struct jit &j);
  void (*mov)(struct jit &j, int dst, int src, enum width w);
  void (*zero)(struct jit &j, int dst);
  void (*imm)(struct jit &j, int dst, uint64_t val, enum width w);
  void (*ldslot)(struct jit &j, int dst, uint32_t off, enum width w);
  void (*stslot)(struct jit &j, int src, uint32_t off, enum width w);
  void (*set_sp)(struct jit &j, uint32_t off);
  void (*alu)(struct jit &j, enum alu_op op, int dst, int a, int b, enum width w);
  void (*setcc)(struct jit &j, enum cc cc, int dst, int a, int b, enum width w);
  void (*eqz)(struct jit &j, int dst, int a, enum width w);
  void (*csel)(struct jit &j, int dst, int a, int b, int cond);
  void (*b)(struct jit &j, uint32_t label);
  void (*bcond)(struct jit &j, enum cc cc, uint32_t label);
  void (*bz)(struct jit &j, int reg, enum width w, uint32_t label);
  void (*bnz)(struct jit &j, int reg, enum width w, uint32_t label);
  void (*cmp)(struct jit &j, int a, int b, enum width w);
  void (*cmp_imm)(struct jit &j, int a, uint64_t imm, enum width w);
  void (*bl)(struct jit &j, const void *fn);
  void (*arg_reg)(struct jit &j, int idx, int reg);
  void (*arg_imm)(struct jit &j, int idx, uint64_t val);
  void (*trapstub)(struct jit &j, int code, uint32_t unwind_label);
  void (*stopcheck)(struct jit &j, uint32_t unwind_label);
  void (*reload_mem)(struct jit &j);
  void (*gaddr)(struct jit &j, int dst, int addrreg, uint32_t off);
  void (*bnds)(struct jit &j, int eareg, uint32_t size, uint32_t label);
  void (*gload)(struct jit &j, enum mem_op op, int dst, int eareg);
  void (*gstore)(struct jit &j, enum mem_op op, int src, int eareg);
  void (*fldslot)(struct jit &j, int vdst, uint32_t off, int is64);
  void (*fstslot)(struct jit &j, int vsrc, uint32_t off, int is64);
  void (*fbin)(struct jit &j, enum fp_op op, int vdst, int va, int vb, int is64);
  void (*fun)(struct jit &j, enum fp_op op, int vdst, int va, int is64);
  void (*fsetcc)(struct jit &j, enum fp_cc cc, int dst, int va, int vb, int is64);
  void (*fcopysign)(struct jit &j, int vdst, int va, int vb, int is64);
  void (*fmov_g2f)(struct jit &j, int vdst, int gpr, int is64);
  void (*fmov_f2g)(struct jit &j, int gpr, int vsrc, int is64);
  int (*patch)(struct jit &j, enum fix_kind kind, uint32_t at, uint32_t target);
};

extern const arch_ops arch;


/* host exec-page hooks (NOT the backend): provided by the embedding
 * host (tool.c on POSIX; kernel/wasm.c later) */
void *jit_publish(const void *code, size_t len); /* returns RX mapping */
void jit_unpublish(void *exec, size_t len);      /* release the RX mapping */

} // namespace wasm
} // namespace moos
#endif /* MOOSK_WASM_JIT_H */
