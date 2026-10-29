/* wasm/jit.h — interface between the engine (wasm.h), the shared JIT
 * compiler (wasm/jit.c) and the architecture backends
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
 *     offsets; the top-k operands and the first WJ_NLOC locals are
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
  WJ_ROP0, /* operand cache (top-k stack values) */
  WJ_ROP1,
  WJ_ROP2,
  WJ_ROP3,
  WJ_ROP4,
  WJ_RLOC0, /* first WJ_NLOC locals pinned in registers */
  WJ_RLOC1,
  WJ_RLOC2,
  WJ_RLOC3,
  WJ_RLOC4,
  WJ_RFB,   /* frame base (locals base, fb-relative addressing) */
  WJ_RT,    /* wctx */
  WJ_RMEM,  /* t->mem (reloaded after helper calls: grow may move it) */
  WJ_RMEMB, /* t->mem_bytes (ditto) */
  WJ_RS0,   /* scratch (transient; not live across helper calls) */
  WJ_RS1,
  WJ_RS2,
  WJ_RS3,
  WJ_NREGS,
};
enum { WJ_NROP = 5, WJ_NLOC = 5 };
/* fp scratch vector regs (transient within one translated op) */
enum { WJ_V0, WJ_V1, WJ_V2, WJ_V3, WJ_NVREG = 4 };

/* backend capability: 1 = the backend implements WJF_CEIL / FLOOR /
 * TRUNC / NEAREST inline (arm64: frint*). 0 = rv64 (no fp->fp
 * rounding instruction): those four ops go through the wrapper
 * (interpreter handler) instead of wja_fun. */
#ifdef WASM_JIT_ARCH_RV64
#define WASM_JIT_FP_ROUND_INLINE 0
#else
#define WASM_JIT_FP_ROUND_INLINE 1
#endif

enum wjw { WJW_32, WJW_64 };

enum wjcc {
  WJCC_EQ,
  WJCC_NE,
  WJCC_LT_S,
  WJCC_LT_U,
  WJCC_GT_S,
  WJCC_GT_U,
  WJCC_LE_S,
  WJCC_LE_U,
  WJCC_GE_S,
  WJCC_GE_U,
};

/* integer alu ops (dst may alias a; b is never dst) */
enum wjop {
  WJO_ADD,
  WJO_SUB,
  WJO_MUL,
  WJO_AND,
  WJO_OR,
  WJO_XOR,
  WJO_SHL, /* wasm semantics: count mod width */
  WJO_SHRS,
  WJO_SHRU,
  WJO_ROTL,
  WJO_ROTR,
  WJO_CLZ,
  WJO_CTZ,
  WJO_DIVS, /* caller emits the div-by-zero trap check */
  WJO_DIVU,
  WJO_REMS, /* INT_MIN % -1 == 0 must hold */
  WJO_REMU,
  WJO_EXT8, /* sign-extend 8 -> width of dst */
  WJO_EXT16,
  WJO_EXT32, /* 64-bit only */
  WJO_ZEXT,  /* 32 -> 64 zero-extend */
  WJO_WRAP,  /* 64 -> 32 (result zero-extended) */
};

/* fp ops */
enum wjfop {
  WJF_ADD,
  WJF_SUB,
  WJF_MUL,
  WJF_DIV,
  WJF_SQRT,
  WJF_NEG,
  WJF_ABS,
  WJF_CEIL,
  WJF_FLOOR,
  WJF_TRUNC,
  WJF_NEAREST, /* ties to even */
};
/* fp compare conditions (for fsetcc) */
enum wjfcc {
  WJFCC_EQ,
  WJFCC_NE, /* unordered-aware != (cset via... backend picks encoding) */
  WJFCC_LT,
  WJFCC_GT,
  WJFCC_LE,
  WJFCC_GE,
};

/* guest-memory access shapes (endianness: little, like the engine) */
enum wjmem {
  WJM_LD32, /* i32.load */
  WJM_LD64,
  WJM_LD8S32, /* i32.load8_s */
  WJM_LD8U32,
  WJM_LD16S32,
  WJM_LD16U32,
  WJM_LD8S64,
  WJM_LD8U64,
  WJM_LD16S64,
  WJM_LD16U64,
  WJM_LD32S64,
  WJM_LD32U64,
  WJM_LDF32,
  WJM_LDF64,
  WJM_ST32,
  WJM_ST64,
  WJM_ST8,
  WJM_ST16,
  WJM_STF32,
  WJM_STF64,
};

/* branch fixup kinds (encoding field layout is backend knowledge) */
enum wjfix { WJFIX_B, WJFIX_BCOND, WJFIX_BZ, WJFIX_BNZ };

/* ------------------------------------------------------- jit state */

struct wjfunc {
  void *code; /* published entry (exec page) */
};

struct wjit {
  wasm_alloc *al;
  uint32_t *buf; /* code buffer, u32 insns */
  uint32_t len, cap;
  struct wjfixup {
    uint32_t at; /* insn index in buf */
    uint32_t label;
    enum wjfix kind;
  } *fixups;
  uint32_t nfixups, fixcap;
  uint32_t *lab_at; /* label -> insn index (bound) */
  uint32_t nlab, labcap;
  struct wjfunc *fns; /* per compiled function */
  uint32_t nfns;
  wslot *thunks; /* op_jit_enter entry per compiled function */
  int oom;       /* code buffer growth failed */
  int published;
  void *exec; /* published code (host exec page) */
  size_t exec_len;
};

/* shared code-buffer helpers (jit.c) — used by the backend emitters */
void wj_put32(struct wjit *j, uint32_t insn);
static inline uint32_t wj_here(const struct wjit *j) { return j->len; }
uint32_t wj_label_new(struct wjit *j);
void wj_bind(struct wjit *j, uint32_t label);
void wj_fixup(struct wjit *j, enum wjfix kind, uint32_t at, uint32_t label);

/* shared runtime helpers (jit.c) callable from generated code */
void wj_trap(wctx *t, int code);
void wj_call(wctx *t, const wcallobj *cb);
void wj_call_indirect(wctx *t, uint32_t tableidx, uint32_t typeidx);
/* generic wrapper: run any wrapper-callable interpreter handler on a
 * fake slot (see wasm.h) — semantics are shared with the interpreter */
void wj_slotop(wctx *t, void (*fn)(wctx *, const wslot *), uint32_t a,
               uint32_t b, uint32_t c, uint32_t d, const void *aux);
/* br transfer for big arities: move top n to fb+abs_height */
void wj_br_move(wctx *t, uint32_t abs_height, uint32_t n);
/* br_table for big table counts: pick + transfer (unless func-level
 * keep); returns the chosen target's slot index relative to base —
 * the caller branches to that slot's label */
uint32_t wj_br_table(wctx *t, const wslot *pc, const wslot *base);

/* ------------------------------------------- backend emit interface
 * All take the jit state + abstract regs; one arch file implements
 * these (link-time selection). Offsets are byte offsets from the
 * frame base (fb). Helpers marked [trap] need t->sp current (the
 * shared compiler flushes before). */

/* function frame: entry (x0=fb, x1=t), prologue, epilogues */
void wja_prologue(struct wjit *j);
void wja_epilogue_ret(struct wjit *j, uint32_t nresults);
void wja_epilogue_unwind(struct wjit *j);

/* moves + constants */
void wja_mov(struct wjit *j, int dst, int src, enum wjw w);
void wja_zero(struct wjit *j, int dst);
void wja_imm(struct wjit *j, int dst, uint64_t val, enum wjw w);
/* frame-slot access (byte offset from fb; width 32 zero-extends) */
void wja_ldslot(struct wjit *j, int dst, uint32_t off, enum wjw w);
void wja_stslot(struct wjit *j, int src, uint32_t off, enum wjw w);

/* t->sp = fb + off (sync the operand stack before helper calls) */
void wja_set_sp(struct wjit *j, uint32_t off);

/* integer ops */
void wja_alu(struct wjit *j, enum wjop op, int dst, int a, int b, enum wjw w);
void wja_setcc(struct wjit *j, enum wjcc cc, int dst, int a, int b, enum wjw w);
void wja_eqz(struct wjit *j, int dst, int a, enum wjw w);
/* select: dst = cond ? a : b (cond is a reg, != 0 test) */
void wja_csel(struct wjit *j, int dst, int a, int b, int cond);

/* branches (labels from wj_label_new/wj_bind) */
void wja_b(struct wjit *j, uint32_t label);
void wja_bcond(struct wjit *j, enum wjcc cc, uint32_t label);
void wja_bz(struct wjit *j, int reg, enum wjw w, uint32_t label);
void wja_bnz(struct wjit *j, int reg, enum wjw w, uint32_t label);
/* cmp for a following bcond */
void wja_cmp(struct wjit *j, int a, int b, enum wjw w);
void wja_cmp_imm(struct wjit *j, int a, uint64_t imm, enum wjw w);

/* helper calls (args: x0..x7; t is passed by the shared code) */
void wja_bl(struct wjit *j, const void *fn);
void wja_arg_reg(struct wjit *j, int idx, int reg);
void wja_arg_imm(struct wjit *j, int idx, uint64_t val);

/* per-site trap stub: sets t->trap=code, unwinds (b unwind_label);
 * also the post-call check for t->trap/t->stop */
void wja_trapstub(struct wjit *j, int code, uint32_t unwind_label);
void wja_stopcheck(struct wjit *j, uint32_t unwind_label);
/* reload WJ_RMEM/WJ_RMEMB from t (grow may have changed them) */
void wja_reload_mem(struct wjit *j);

/* guest memory: ea = addr + off (u64); bounds check traps to label;
 * then load/store through WJ_RMEM */
void wja_gaddr(struct wjit *j, int dst, int addrreg, uint32_t off);
void wja_bnds(struct wjit *j, int eareg, uint32_t size, uint32_t label);
void wja_gload(struct wjit *j, enum wjmem op, int dst, int eareg);
void wja_gstore(struct wjit *j, enum wjmem op, int src, int eareg);

/* fp: values live in frame slots; v regs are transient */
void wja_fldslot(struct wjit *j, int vdst, uint32_t off, int is64);
void wja_fstslot(struct wjit *j, int vsrc, uint32_t off, int is64);
void wja_fbin(struct wjit *j, enum wjfop op, int vdst, int va, int vb,
              int is64);
void wja_fun(struct wjit *j, enum wjfop op, int vdst, int va, int is64);
void wja_fsetcc(struct wjit *j, enum wjfcc cc, int dst, int va, int vb,
                int is64);
void wja_fcopysign(struct wjit *j, int vdst, int va, int vb, int is64);
/* reinterpret moves between gpr and fp regs */
void wja_fmov_g2f(struct wjit *j, int vdst, int gpr, int is64);
void wja_fmov_f2g(struct wjit *j, int gpr, int vsrc, int is64);

/* patch a recorded fixup (called by the shared compiler at publish;
 * returns -1 if the branch offset is out of range — the function then
 * falls back to the interpreter) */
int wja_patch(struct wjit *j, enum wjfix kind, uint32_t at, uint32_t target);

/* host exec-page hooks (NOT the backend): provided by the embedding
 * host (tool.c on POSIX; kernel/wasm.c later) */
void *wjit_publish(const void *code, size_t len); /* returns RX mapping */

} // namespace wasm
} // namespace moos
#endif /* MOOSK_WASM_JIT_H */
