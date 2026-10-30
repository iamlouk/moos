/* wasm/jit.c — shared JIT compiler (arch-independent).
 *
 * Translates the interpreter's pre-resolved slot IR (wasm.h; built by
 * compile_walk — the same control-flow/height bookkeeping, no
 * duplicated validation) into native code through the arch backend's
 * arch_ops table entries (link-time table/helper set; wasm/jit.hh).
 *
 * Value model: wasm locals/operands live in the shared slot pool at
 * fb-relative offsets (identical to the interpreter, so both engines
 * interoperate freely — a JIT frame is pushed by the very same
 * wasm_frame_push). The top NROP operands and the first NLOC
 * locals are cached in registers; the cache is flushed and cleared at
 * labels, calls and helper sites (an intra-basic-block cache —
 * simple and correct). i32 values are kept ZERO-EXTENDED everywhere
 * (all 32-bit arm64 ops clear the upper half), so registers and pool
 * slots always agree.
 *
 * Anything not worth inlining (tables, bulk memory, conversions, fp
 * min/max, globals, ...) is a wrapper call into the interpreter's
 * own handler (slotop) — semantics are shared, never duplicated.
 * Functions that cannot be translated (huge frames, branch out of
 * range, out of memory) fall back to the interpreter (cb->jit stays
 * NULL and the slot stream runs as before).
 */
#include "jit.hh"

#include <stddef.h>

namespace moos {
namespace wasm {

/* frame-size cap: slot addressing uses ldr/str immediates scaled by 8
 * (imm12 -> 32760 bytes); bigger frames fall back to the interpreter */
enum { MAX_FRAME_SLOTS = 4095 };
/* br_table arms above this count go through the br_table helper
 * instead of an inline compare chain */
enum { BRT_INLINE = 4 };

/* ------------------------------------------------------- code buffer */

static int jgrow(struct jit &j) {
  uint32_t ncap = j.cap ? j.cap * 2 : 1024;
  uint32_t *nb = (uint32_t *)j.al->alloc(j.al->ctx, ncap * sizeof(uint32_t));
  if (!nb)
    return -1;
  if (j.buf) {
    for (uint32_t i = 0; i < j.len; i++)
      nb[i] = j.buf[i];
    j.al->free(j.al->ctx, j.buf);
  }
  j.buf = nb;
  j.cap = ncap;
  return 0;
}

void put32(struct jit &j, uint32_t insn) {
  if (j.len == j.cap && jgrow(j)) {
    j.oom = 1;
    return;
  }
  j.buf[j.len++] = insn;
}

uint32_t label_new(struct jit &j) {
  if (j.nlab == j.labcap) {
    uint32_t nc = j.labcap ? j.labcap * 2 : 256;
    uint32_t *nb = (uint32_t *)j.al->alloc(j.al->ctx, nc * sizeof(uint32_t));
    if (!nb)
      return 0;
    if (j.lab_at) {
      for (uint32_t i = 0; i < j.nlab; i++)
        nb[i] = j.lab_at[i];
      j.al->free(j.al->ctx, j.lab_at);
    }
    j.lab_at = nb;
    j.labcap = nc;
  }
  j.lab_at[j.nlab++] = 0xffffffffu; /* unbound */
  return j.nlab;                     /* labels start at 1 */
}

void bind_label(struct jit &j, uint32_t label) { j.lab_at[label - 1] = j.len; }

void add_fixup(struct jit &j, enum fix_kind kind, uint32_t at, uint32_t label) {
  if (j.nfixups == j.fixcap) {
    uint32_t nc = j.fixcap ? j.fixcap * 2 : 256;
    struct jit::fixup *nb = (struct jit::fixup *)j.al->alloc(j.al->ctx, nc * sizeof(*nb));
    if (!nb) {
      j.oom = 1;
      return;
    }
    if (j.fixups) {
      for (uint32_t i = 0; i < j.nfixups; i++)
        nb[i] = j.fixups[i];
      j.al->free(j.al->ctx, j.fixups);
    }
    j.fixups = nb;
    j.fixcap = nc;
  }
  j.fixups[j.nfixups].at = at;
  j.fixups[j.nfixups].label = label;
  j.fixups[j.nfixups].kind = kind;
  j.nfixups++;
}

/* -------------------------------------------------- runtime helpers */

void set_trap(wctx *t, int code) { t->trap = code; }

void wj_run(wctx *t, const wcallobj *cb) {
  ((void (*)(uint64_t *, wctx *))cb->jit->code)(t->fb, t);
}

/* call any callee (jit or interpreter) from generated code; the frame
 * is pushed by the shared wasm_frame_push; interpreted callees run as
 * a musttail chain whose resume slot plain-returns right here, jit
 * callees run nested and restore the frame themselves */
void call(wctx *t, const wcallobj *cb) {
  int r = wasm_frame_push(t, cb, wasm_jit_resume_slot());
  if (r) {
    t->trap = r; /* frame_push only returns the code; stopcheck unwinds */
    return;
  }
  if (cb->jit) {
    wj_run(t, cb);
    return;
  }
  /* plain call: the interpreter keeps its own musttail chains; the
   * callee's op_ret GOes the resume slot, whose plain return lands
   * right back here (one C frame per cross-boundary call, bounded by
   * the frame guard) */
  cb->entry->fn(t, cb->entry);
}

void call_indirect(wctx *t, uint32_t tableidx, uint32_t typeidx) {
  const wcallobj *tgt = wasm_call_indirect_resolve(t, tableidx, typeidx);
  if (!tgt)
    return; /* t->trap set */
  call(t, tgt);
}

/* run one wrapper-callable interpreter handler on a fake slot: the
 * handler's musttail GO(pc->next) lands on the resume slot, whose
 * plain return unwinds the single C frame back into generated code.
 * The fake slot lives in this frame; handlers read every pc field
 * before their tail call (verified pattern in interp.c). */
void slotop(wctx *t, void (*fn)(wctx *, const wslot *), uint32_t a,
               uint32_t b, uint32_t c, uint32_t d, const void *aux) {
  wslot s = {.fn = fn,
             .next = wasm_jit_resume_slot(),
             .aux = aux,
             .a = a,
             .b = b,
             .c = c,
             .d = d};
  fn(t, &s);
}

uint32_t br_table(wctx *t, const wslot *pc, const wslot *base) {
  const wtarget *e = wasm_br_table_pick(t, pc);
  if (!e->keep)
    wasm_br_move(t, e->height, e->arity);
  return (uint32_t)(e->pc - base);
}

/* ------------------------------------------------ per-function state */

typedef struct {
  struct jit *j;
  wcallobj *cb;       /* function under translation */
  const wslot *slots; /* slot stream base */
  uint32_t ns;
  uint32_t lo;        /* locals base offset (slots) */
  uint8_t *localtype; /* [lo] valtype per local index */
  uint32_t h;         /* current operand height */
  int32_t *regof;     /* [maxstack] cache reg or -1 */
  uint8_t *dirty;     /* [maxstack] */
  int freeops[NROP];
  int nfree;
  uint32_t *slot_label; /* [ns] label id or 0 */
  uint32_t unwind;      /* unwind epilogue label */
  int failed;
} wjc;

static uint32_t slot_off(const wjc *c, uint32_t depth) {
  return (c->lo + depth) * 8;
}

/* writeback dirty cached values + sync t->sp; keeps the mappings */
static void flush(wjc *c) {
  for (uint32_t d = 0; d < c->h; d++) {
    if (c->regof[d] >= 0 && c->dirty[d]) {
      arch.stslot(*c->j, c->regof[d], slot_off(c, d), W64);
      c->dirty[d] = 0;
    }
  }
  arch.set_sp(*c->j, (c->lo + c->h) * 8);
}

/* flush + drop ALL cache mappings (labels, calls, helper sites):
 * the free list resets to the full cache; stale mappings above the
 * current height (branch transfers, dead code) must not leak regs */
static void flush_clear(wjc *c) {
  flush(c);
  for (uint32_t d = 0; d < c->cb->maxstack; d++)
    c->regof[d] = -1;
  c->nfree = NROP;
  for (int k = 0; k < NROP; k++)
    c->freeops[k] = ROP0 + k;
}

static int alloc_reg(wjc *c) {
  if (c->nfree)
    return c->freeops[--c->nfree];
  /* evict the bottom-most mapped depth (top-k keeps the hot top) */
  for (uint32_t d = 0; d < c->h; d++) {
    if (c->regof[d] >= 0) {
      if (c->dirty[d]) {
        arch.stslot(*c->j, c->regof[d], slot_off(c, d), W64);
        c->dirty[d] = 0;
      }
      int r = c->regof[d];
      c->regof[d] = -1;
      return r;
    }
  }
  c->failed = 1; /* more live values than cache regs: model violated */
  return ROP0;
}

static int get_input(wjc *c, uint32_t d) {
  if (c->regof[d] >= 0)
    return c->regof[d];
  int r = alloc_reg(c);
  if (c->failed)
    return r;
  arch.ldslot(*c->j, r, slot_off(c, d), W64);
  c->regof[d] = r;
  c->dirty[d] = 0; /* loaded == pool copy */
  return r;
}

/* value at depth d consumed: release its reg (no writeback) */
static void consume(wjc *c, uint32_t d) {
  if (c->regof[d] >= 0) {
    c->freeops[c->nfree++] = c->regof[d];
    c->regof[d] = -1;
  }
}

static void push_reg(wjc *c, int r) {
  c->regof[c->h] = r;
  c->dirty[c->h] = 1;
  c->h++;
}

static void replace_reg(wjc *c, uint32_t d, int r) {
  /* r is typically a just-consumed input's reg: it is on the free
   * list — remove it, or the next alloc hands it out again and
   * clobbers this (dirty) result */
  for (int k = 0; k < c->nfree; k++) {
    if (c->freeops[k] == r) {
      c->freeops[k] = c->freeops[--c->nfree];
      break;
    }
  }
  c->regof[d] = r;
  c->dirty[d] = 1;
}

static uint32_t label_for_slot(wjc *c, uint32_t idx) {
  if (idx >= c->ns) { /* can't happen: targets are in-stream */
    c->failed = 1;
    return 1;
  }
  if (!c->slot_label[idx]) {
    uint32_t l = label_new(*c->j);
    if (!l) {
      c->failed = 1;
      return 1;
    }
    c->slot_label[idx] = l;
  }
  return c->slot_label[idx];
}

/* ------------------------------------------------- branch transfers */

/* move the top `arity` values from the current top to depth dst
 * (heights[] invariant: branch transfers land exactly at the linear
 * height of the target slot); inline for small arities, the shared
 * wasm_br_move helper otherwise */
static void br_transfer(wjc *c, uint32_t dst_h, uint32_t arity) {
  uint32_t src = c->h;
  if (!arity || src == dst_h) {
    c->h = dst_h;
    if (src != dst_h)
      arch.set_sp(*c->j, (c->lo + dst_h) * 8);
    return;
  }
  if (arity <= 2) {
    for (uint32_t k = 0; k < arity; k++) {
      arch.ldslot(*c->j, RS0, slot_off(c, src - arity + k), W64);
      arch.stslot(*c->j, RS0, slot_off(c, dst_h - arity + k), W64);
    }
    arch.set_sp(*c->j, (c->lo + dst_h) * 8);
  } else {
    arch.arg_reg(*c->j, 0, RT);
    arch.arg_imm(*c->j, 1, c->lo + dst_h - arity); /* fb-relative */
    arch.arg_imm(*c->j, 2, arity);
    arch.bl(*c->j, (const void *)(uintptr_t)wasm_br_move);
  }
  c->h = dst_h;
}

/* ------------------------------------------------------- emit glue */

static void emit_const(wjc *c, uint64_t val, enum width w) {
  int r = alloc_reg(c);
  if (c->failed)
    return;
  arch.imm(*c->j, r, val, w);
  push_reg(c, r);
}

static void emit_local_get(wjc *c, uint32_t idx) {
  int r = alloc_reg(c);
  if (c->failed)
    return;
  if (idx < NLOC)
    arch.mov(*c->j, r, RLOC0 + (int)idx, W64);
  else
    arch.ldslot(*c->j, r, idx * 8, W64);
  push_reg(c, r);
}

static void emit_local_set(wjc *c, uint32_t idx, int tee) {
  int r = get_input(c, c->h - 1);
  if (c->failed)
    return;
  if (!tee)
    consume(c, c->h - 1);
  if (idx < NLOC) {
    enum width w = (c->localtype[idx] == WT_I32 || c->localtype[idx] == WT_F32)
                     ? W32
                     : W64;
    arch.mov(*c->j, RLOC0 + (int)idx, r, w); /* mov w clears upper */
  } else {
    arch.stslot(*c->j, r, idx * 8, W64);
  }
  if (!tee)
    c->h--;
}

/* div/rem with inline trap checks (INT_MIN % -1 == 0 falls out of
 * sdiv+msub on arm64) */
static int emit_divrem(wjc *c, uint8_t op) {
  enum width w;
  enum alu_op dop;
  switch (op) {
  case WOP_I32_DIV_S:
    w = W32, dop = ALU_DIVS;
    break;
  case WOP_I32_DIV_U:
    w = W32, dop = ALU_DIVU;
    break;
  case WOP_I32_REM_S:
    w = W32, dop = ALU_REMS;
    break;
  case WOP_I32_REM_U:
    w = W32, dop = ALU_REMU;
    break;
  case WOP_I64_DIV_S:
    w = W64, dop = ALU_DIVS;
    break;
  case WOP_I64_DIV_U:
    w = W64, dop = ALU_DIVU;
    break;
  case WOP_I64_REM_S:
    w = W64, dop = ALU_REMS;
    break;
  case WOP_I64_REM_U:
    w = W64, dop = ALU_REMU;
    break;
  default:
    return 0;
  }
  int ra = get_input(c, c->h - 2);
  int rb = get_input(c, c->h - 1);
  if (c->failed)
    return 1;
  uint32_t tz = label_new(*c->j);
  uint32_t done = label_new(*c->j);
  if (!tz || !done) {
    c->failed = 1;
    return 1;
  }
  arch.bz(*c->j, rb, w, tz);
  if (dop == ALU_DIVS) {
    uint32_t to = label_new(*c->j), ok = label_new(*c->j);
    if (!to || !ok) {
      c->failed = 1;
      return 1;
    }
    arch.cmp_imm(*c->j, ra, w == W32 ? 0x80000000u : 0x8000000000000000u, w);
    arch.bcond(*c->j, CC_NE, ok);
    arch.cmp_imm(*c->j, rb, w == W32 ? 0xffffffffu : 0xffffffffffffffffu, w);
    arch.bcond(*c->j, CC_EQ, to);
    bind_label(*c->j, ok);
    arch.alu(*c->j, dop, ra, ra, rb, w);
    arch.b(*c->j, done); /* trap stubs are inline: skip over them */
    bind_label(*c->j, tz);
    arch.trapstub(*c->j, WTRAP_DIV_ZERO, c->unwind);
    bind_label(*c->j, to);
    arch.trapstub(*c->j, WTRAP_INT_OVERFLOW, c->unwind);
    bind_label(*c->j, done);
  } else {
    arch.alu(*c->j, dop, ra, ra, rb, w);
    arch.b(*c->j, done);
    bind_label(*c->j, tz);
    arch.trapstub(*c->j, WTRAP_DIV_ZERO, c->unwind);
    bind_label(*c->j, done);
  }
  consume(c, c->h - 1);
  consume(c, c->h - 2);
  c->h--;
  replace_reg(c, c->h - 1, ra);
  return 1;
}

/* integer alu/comparison/extension inline dispatch */
static int alu_inline(wjc *c, uint8_t op) {
  enum width w;
  enum alu_op aop;
  int cmp_cc = -1;
  switch (op) {
  case WOP_I32_ADD:
    w = W32, aop = ALU_ADD;
    break;
  case WOP_I64_ADD:
    w = W64, aop = ALU_ADD;
    break;
  case WOP_I32_SUB:
    w = W32, aop = ALU_SUB;
    break;
  case WOP_I64_SUB:
    w = W64, aop = ALU_SUB;
    break;
  case WOP_I32_MUL:
    w = W32, aop = ALU_MUL;
    break;
  case WOP_I64_MUL:
    w = W64, aop = ALU_MUL;
    break;
  case WOP_I32_AND:
    w = W32, aop = ALU_AND;
    break;
  case WOP_I64_AND:
    w = W64, aop = ALU_AND;
    break;
  case WOP_I32_OR:
    w = W32, aop = ALU_OR;
    break;
  case WOP_I64_OR:
    w = W64, aop = ALU_OR;
    break;
  case WOP_I32_XOR:
    w = W32, aop = ALU_XOR;
    break;
  case WOP_I64_XOR:
    w = W64, aop = ALU_XOR;
    break;
  case WOP_I32_SHL:
    w = W32, aop = ALU_SHL;
    break;
  case WOP_I64_SHL:
    w = W64, aop = ALU_SHL;
    break;
  case WOP_I32_SHR_S:
    w = W32, aop = ALU_SHRS;
    break;
  case WOP_I64_SHR_S:
    w = W64, aop = ALU_SHRS;
    break;
  case WOP_I32_SHR_U:
    w = W32, aop = ALU_SHRU;
    break;
  case WOP_I64_SHR_U:
    w = W64, aop = ALU_SHRU;
    break;
  case WOP_I32_ROTL:
    w = W32, aop = ALU_ROTL;
    break;
  case WOP_I64_ROTL:
    w = W64, aop = ALU_ROTL;
    break;
  case WOP_I32_ROTR:
    w = W32, aop = ALU_ROTR;
    break;
  case WOP_I64_ROTR:
    w = W64, aop = ALU_ROTR;
    break;
  case WOP_I32_CLZ:
    w = W32, aop = ALU_CLZ;
    break;
  case WOP_I64_CLZ:
    w = W64, aop = ALU_CLZ;
    break;
  case WOP_I32_CTZ:
    w = W32, aop = ALU_CTZ;
    break;
  case WOP_I64_CTZ:
    w = W64, aop = ALU_CTZ;
    break;
  case WOP_I32_EQZ:
  case WOP_I64_EQZ: {
    w = op == WOP_I32_EQZ ? W32 : W64;
    int r = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    int d = alloc_reg(c);
    arch.eqz(*c->j, d, r, w);
    consume(c, c->h - 1);
    replace_reg(c, c->h - 1, d);
    return 1;
  }
  case WOP_I32_EQ:
    cmp_cc = CC_EQ, w = W32;
    break;
  case WOP_I32_NE:
    cmp_cc = CC_NE, w = W32;
    break;
  case WOP_I32_LT_S:
    cmp_cc = CC_LT_S, w = W32;
    break;
  case WOP_I32_LT_U:
    cmp_cc = CC_LT_U, w = W32;
    break;
  case WOP_I32_GT_S:
    cmp_cc = CC_GT_S, w = W32;
    break;
  case WOP_I32_GT_U:
    cmp_cc = CC_GT_U, w = W32;
    break;
  case WOP_I32_LE_S:
    cmp_cc = CC_LE_S, w = W32;
    break;
  case WOP_I32_LE_U:
    cmp_cc = CC_LE_U, w = W32;
    break;
  case WOP_I32_GE_S:
    cmp_cc = CC_GE_S, w = W32;
    break;
  case WOP_I32_GE_U:
    cmp_cc = CC_GE_U, w = W32;
    break;
  case WOP_I64_EQ:
    cmp_cc = CC_EQ, w = W64;
    break;
  case WOP_I64_NE:
    cmp_cc = CC_NE, w = W64;
    break;
  case WOP_I64_LT_S:
    cmp_cc = CC_LT_S, w = W64;
    break;
  case WOP_I64_LT_U:
    cmp_cc = CC_LT_U, w = W64;
    break;
  case WOP_I64_GT_S:
    cmp_cc = CC_GT_S, w = W64;
    break;
  case WOP_I64_GT_U:
    cmp_cc = CC_GT_U, w = W64;
    break;
  case WOP_I64_LE_S:
    cmp_cc = CC_LE_S, w = W64;
    break;
  case WOP_I64_LE_U:
    cmp_cc = CC_LE_U, w = W64;
    break;
  case WOP_I64_GE_S:
    cmp_cc = CC_GE_S, w = W64;
    break;
  case WOP_I64_GE_U:
    cmp_cc = CC_GE_U, w = W64;
    break;
  case WOP_I32_WRAP_I64:
    w = W32, aop = ALU_WRAP;
    break;
  case WOP_I64_EXTEND_I32_S:
    w = W64, aop = ALU_EXT32;
    break;
  case WOP_I64_EXTEND_I32_U:
    w = W64, aop = ALU_ZEXT;
    break;
  case WOP_I32_EXTEND8_S:
    w = W32, aop = ALU_EXT8;
    break;
  case WOP_I32_EXTEND16_S:
    w = W32, aop = ALU_EXT16;
    break;
  case WOP_I64_EXTEND8_S:
    w = W64, aop = ALU_EXT8;
    break;
  case WOP_I64_EXTEND16_S:
    w = W64, aop = ALU_EXT16;
    break;
  case WOP_I64_EXTEND32_S:
    w = W64, aop = ALU_EXT32;
    break;
  default:
    return 0;
  }
  if (cmp_cc >= 0) {
    int ra = get_input(c, c->h - 2);
    int rb = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    int d = alloc_reg(c);
    arch.setcc(*c->j, (enum cc)cmp_cc, d, ra, rb, w);
    consume(c, c->h - 1);
    consume(c, c->h - 2);
    c->h--;
    replace_reg(c, c->h - 1, d);
    return 1;
  }
  /* binary alu / unary (clz/ctz/extend) */
  if (aop == ALU_CLZ || aop == ALU_CTZ || aop == ALU_EXT8 || aop == ALU_EXT16 ||
      aop == ALU_EXT32 || aop == ALU_ZEXT || aop == ALU_WRAP) {
    int ra = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    arch.alu(*c->j, aop, ra, ra, 0, w); /* in place */
    c->dirty[c->h - 1] = 1;
    return 1;
  }
  int ra = get_input(c, c->h - 2);
  int rb = get_input(c, c->h - 1);
  if (c->failed)
    return 1;
  arch.alu(*c->j, aop, ra, ra, rb, w); /* dst = ra (value consumed) */
  consume(c, c->h - 1);
  consume(c, c->h - 2);
  c->h--;
  replace_reg(c, c->h - 1, ra);
  return 1;
}

/* fp inline ops: operands/results travel through pool slots (fp
 * values are never cached in the integer cache) */
static int fp_inline(wjc *c, uint8_t op) {
  int is64;
  enum fp_op fop = FP_ADD;
  int cmp = 0;
  enum fp_cc fcc = FPCC_EQ;
  switch (op) {
  case WOP_F32_ADD:
    is64 = 0, fop = FP_ADD;
    break;
  case WOP_F32_SUB:
    is64 = 0, fop = FP_SUB;
    break;
  case WOP_F32_MUL:
    is64 = 0, fop = FP_MUL;
    break;
  case WOP_F32_DIV:
    is64 = 0, fop = FP_DIV;
    break;
  case WOP_F64_ADD:
    is64 = 1, fop = FP_ADD;
    break;
  case WOP_F64_SUB:
    is64 = 1, fop = FP_SUB;
    break;
  case WOP_F64_MUL:
    is64 = 1, fop = FP_MUL;
    break;
  case WOP_F64_DIV:
    is64 = 1, fop = FP_DIV;
    break;
  case WOP_F32_SQRT:
    is64 = 0, fop = FP_SQRT;
    goto un;
  case WOP_F64_SQRT:
    is64 = 1, fop = FP_SQRT;
    goto un;
  case WOP_F32_ABS:
    is64 = 0, fop = FP_ABS;
    goto un;
  case WOP_F64_ABS:
    is64 = 1, fop = FP_ABS;
    goto un;
  case WOP_F32_NEG:
    is64 = 0, fop = FP_NEG;
    goto un;
  case WOP_F64_NEG:
    is64 = 1, fop = FP_NEG;
    goto un;
#if WASM_JIT_FP_ROUND_INLINE
  case WOP_F32_CEIL:
    is64 = 0, fop = FP_CEIL;
    goto un;
  case WOP_F64_CEIL:
    is64 = 1, fop = FP_CEIL;
    goto un;
  case WOP_F32_FLOOR:
    is64 = 0, fop = FP_FLOOR;
    goto un;
  case WOP_F64_FLOOR:
    is64 = 1, fop = FP_FLOOR;
    goto un;
  case WOP_F32_TRUNC:
    is64 = 0, fop = FP_TRUNC;
    goto un;
  case WOP_F64_TRUNC:
    is64 = 1, fop = FP_TRUNC;
    goto un;
  case WOP_F32_NEAREST:
    is64 = 0, fop = FP_NEAREST;
    goto un;
  case WOP_F64_NEAREST:
    is64 = 1, fop = FP_NEAREST;
    goto un;
#else
    /* backends without a hardware fp->fp rounding insn (rv64) have no
     * inline lowering; fall through to the interpreter wrapper */
#endif
  case WOP_F32_COPYSIGN:
  case WOP_F64_COPYSIGN: {
    is64 = (op == WOP_F64_COPYSIGN);
    flush(c); /* inputs may sit in int-cache regs (const bits) */
    arch.fldslot(*c->j, V0, slot_off(c, c->h - 2), is64);
    arch.fldslot(*c->j, V1, slot_off(c, c->h - 1), is64);
    arch.fcopysign(*c->j, V2, V0, V1, is64);
    arch.fstslot(*c->j, V2, slot_off(c, c->h - 2), is64);
    /* the pool slot changed: any cached mapping for it is stale */
    consume(c, c->h - 1);
    consume(c, c->h - 2);
    c->h--;
    return 1;
  }
  case WOP_F32_EQ:
    is64 = 0, cmp = 1, fcc = FPCC_EQ;
    break;
  case WOP_F32_NE:
    is64 = 0, cmp = 1, fcc = FPCC_NE;
    break;
  case WOP_F32_LT:
    is64 = 0, cmp = 1, fcc = FPCC_LT;
    break;
  case WOP_F32_GT:
    is64 = 0, cmp = 1, fcc = FPCC_GT;
    break;
  case WOP_F32_LE:
    is64 = 0, cmp = 1, fcc = FPCC_LE;
    break;
  case WOP_F32_GE:
    is64 = 0, cmp = 1, fcc = FPCC_GE;
    break;
  case WOP_F64_EQ:
    is64 = 1, cmp = 1, fcc = FPCC_EQ;
    break;
  case WOP_F64_NE:
    is64 = 1, cmp = 1, fcc = FPCC_NE;
    break;
  case WOP_F64_LT:
    is64 = 1, cmp = 1, fcc = FPCC_LT;
    break;
  case WOP_F64_GT:
    is64 = 1, cmp = 1, fcc = FPCC_GT;
    break;
  case WOP_F64_LE:
    is64 = 1, cmp = 1, fcc = FPCC_LE;
    break;
  case WOP_F64_GE:
    is64 = 1, cmp = 1, fcc = FPCC_GE;
    break;
  default:
    return 0;
  }
  if (cmp) {
    flush(c);
    arch.fldslot(*c->j, V0, slot_off(c, c->h - 2), is64);
    arch.fldslot(*c->j, V1, slot_off(c, c->h - 1), is64);
    int d = alloc_reg(c);
    if (c->failed)
      return 1;
    arch.fsetcc(*c->j, fcc, d, V0, V1, is64);
    consume(c, c->h - 1);
    c->h--;
    replace_reg(c, c->h - 1, d); /* i32 result enters the cache */
    return 1;
  }
  flush(c);
  arch.fldslot(*c->j, V0, slot_off(c, c->h - 2), is64);
  arch.fldslot(*c->j, V1, slot_off(c, c->h - 1), is64);
  arch.fbin(*c->j, fop, V2, V0, V1, is64);
  arch.fstslot(*c->j, V2, slot_off(c, c->h - 2), is64);
  /* the pool slot changed: any cached mapping for it is stale */
  consume(c, c->h - 1);
  consume(c, c->h - 2);
  c->h--;
  return 1;
un:
  flush(c);
  arch.fldslot(*c->j, V0, slot_off(c, c->h - 1), is64);
  arch.fun(*c->j, fop, V1, V0, is64);
  arch.fstslot(*c->j, V1, slot_off(c, c->h - 1), is64);
  consume(c, c->h - 1); /* same: drop the stale mapping */
  return 1;
}

/* guest load/store with inline bounds check */
static int mem_inline(wjc *c, uint8_t op, uint32_t off) {
  enum mem_op mop = (enum mem_op)0;
  uint32_t size = 0;
  int is_store = 0;
  switch (op) {
  case WOP_I32_LOAD:
    mop = MEM_LD32, size = 4;
    break;
  case WOP_I64_LOAD:
    mop = MEM_LD64, size = 8;
    break;
  case WOP_F32_LOAD:
    mop = MEM_LDF32, size = 4;
    break;
  case WOP_F64_LOAD:
    mop = MEM_LDF64, size = 8;
    break;
  case WOP_I32_LOAD8_S:
    mop = MEM_LD8S32, size = 1;
    break;
  case WOP_I32_LOAD8_U:
    mop = MEM_LD8U32, size = 1;
    break;
  case WOP_I32_LOAD16_S:
    mop = MEM_LD16S32, size = 2;
    break;
  case WOP_I32_LOAD16_U:
    mop = MEM_LD16U32, size = 2;
    break;
  case WOP_I64_LOAD8_S:
    mop = MEM_LD8S64, size = 1;
    break;
  case WOP_I64_LOAD8_U:
    mop = MEM_LD8U64, size = 1;
    break;
  case WOP_I64_LOAD16_S:
    mop = MEM_LD16S64, size = 2;
    break;
  case WOP_I64_LOAD16_U:
    mop = MEM_LD16U64, size = 2;
    break;
  case WOP_I64_LOAD32_S:
    mop = MEM_LD32S64, size = 4;
    break;
  case WOP_I64_LOAD32_U:
    mop = MEM_LD32U64, size = 4;
    break;
  case WOP_I32_STORE:
    mop = MEM_ST32, size = 4, is_store = 1;
    break;
  case WOP_I64_STORE:
    mop = MEM_ST64, size = 8, is_store = 1;
    break;
  case WOP_F32_STORE:
    mop = MEM_STF32, size = 4, is_store = 1;
    break;
  case WOP_F64_STORE:
    mop = MEM_STF64, size = 8, is_store = 1;
    break;
  case WOP_I32_STORE8:
    mop = MEM_ST8, size = 1, is_store = 1;
    break;
  case WOP_I32_STORE16:
    mop = MEM_ST16, size = 2, is_store = 1;
    break;
  case WOP_I64_STORE8:
    mop = MEM_ST8, size = 1, is_store = 1;
    break;
  case WOP_I64_STORE16:
    mop = MEM_ST16, size = 2, is_store = 1;
    break;
  case WOP_I64_STORE32:
    mop = MEM_ST32, size = 4, is_store = 1;
    break;
  default:
    return 0;
  }
  int is_fp = (mop == MEM_LDF32 || mop == MEM_LDF64 || mop == MEM_STF32 ||
               mop == MEM_STF64);
  if (is_fp)
    flush(c); /* fp values travel through the pool */
  if (is_store) {
    int ra = get_input(c, c->h - 2); /* address */
    int rv = get_input(c, c->h - 1); /* value (int ops only for fp
                                        stores via pool) */
    if (c->failed)
      return 1;
    uint32_t trap = label_new(*c->j);
    uint32_t ok = label_new(*c->j);
    if (!trap || !ok) {
      c->failed = 1;
      return 1;
    }
    arch.gaddr(*c->j, RS0, ra, off);
    arch.bnds(*c->j, RS0, size, trap);
    if (is_fp) {
      arch.fldslot(*c->j, V0, slot_off(c, c->h - 1), mop == MEM_STF64);
      arch.gstore(*c->j, mop, V0, RS0);
    } else {
      arch.gstore(*c->j, mop, rv, RS0);
    }
    arch.b(*c->j, ok); /* trap stub is inline: skip over it */
    bind_label(*c->j, trap);
    arch.trapstub(*c->j, WTRAP_OOB_MEMORY, c->unwind);
    bind_label(*c->j, ok);
    consume(c, c->h - 1);
    consume(c, c->h - 2);
    c->h -= 2;
  } else {
    /* peek-replace: the address slot becomes the value */
    int ra = get_input(c, c->h - 1);
    if (c->failed)
      return 1;
    uint32_t trap = label_new(*c->j);
    uint32_t ok = label_new(*c->j);
    if (!trap || !ok) {
      c->failed = 1;
      return 1;
    }
    arch.gaddr(*c->j, RS0, ra, off);
    arch.bnds(*c->j, RS0, size, trap);
    if (is_fp) {
      arch.gload(*c->j, mop, V0, RS0);
      consume(c, c->h - 1); /* value replaced; no writeback */
      arch.fstslot(*c->j, V0, slot_off(c, c->h - 1), mop == MEM_LDF64);
    } else {
      arch.gload(*c->j, mop, ra, RS0); /* result replaces address */
      c->dirty[c->h - 1] = 1;
    }
    arch.b(*c->j, ok); /* trap stub is inline: skip over it */
    bind_label(*c->j, trap);
    arch.trapstub(*c->j, WTRAP_OOB_MEMORY, c->unwind);
    bind_label(*c->j, ok);
  }
  return 1;
}

/* generic wrapper: run the interpreter handler for this slot */
static void emit_wrapper(wjc *c, const wslot *s) {
  flush_clear(c);
  arch.arg_reg(*c->j, 0, RT);
  arch.arg_imm(*c->j, 1, (uintptr_t)(void *)s->fn);
  arch.arg_imm(*c->j, 2, s->a);
  arch.arg_imm(*c->j, 3, s->b);
  arch.arg_imm(*c->j, 4, s->c);
  arch.arg_imm(*c->j, 5, s->d);
  arch.arg_imm(*c->j, 6, (uintptr_t)s->aux);
  arch.bl(*c->j, (const void *)(uintptr_t)slotop);
  arch.reload_mem(*c->j);
  arch.stopcheck(*c->j, c->unwind);
}

/* ------------------------------------------------------ translator */

static int translate(wjc *c) {
  struct jit &j = *c->j;
  const wslot *slots = c->slots;
  const uint32_t *hts = c->cb->heights;
  const uint8_t *ops = c->cb->ops;

  arch.prologue(j);
  /* pinned locals: params from the frame, extras zeroed */
  for (uint32_t i = 0; i < NLOC && i < c->lo; i++) {
    if (i < c->cb->nparams)
      arch.ldslot(j, RLOC0 + (int)i, i * 8, W64);
    else
      arch.zero(j, RLOC0 + (int)i);
  }
  bind_label(j, label_for_slot(c, 0));

  for (uint32_t i = 0; i < c->ns && !c->failed && !j.oom; i++) {
    const wslot *s = &slots[i];
    if (hts[i] > c->cb->maxstack || !c->cb->reach[i])
      continue;    /* dead code (unreachable-typed): never executed */
    c->h = hts[i]; /* authoritative at every slot */
    if (c->slot_label[i]) {
      flush_clear(c);
      bind_label(j, c->slot_label[i]);
    }

    if (s->fn == op_br || s->fn == op_br_ret) {
      uint32_t tgt = (uint32_t)((const wslot *)s->aux - slots);
      flush_clear(c);
      c->h = hts[i];
      /* br_ret: the interp "keeps" the values and lets op_ret read
       * the top n; here the target label entry would resync sp to
       * the (lower) recorded height, so move the top nresults to the
       * target height exactly like a normal br */
      br_transfer(c, hts[tgt], s->fn == op_br ? s->b : c->cb->nresults);
      arch.b(j, label_for_slot(c, tgt));
      continue;
    }
    if (s->fn == op_br_if || s->fn == op_br_if_ret) {
      uint32_t tgt = (uint32_t)((const wslot *)s->aux - slots);
      int cond = get_input(c, c->h - 1);
      consume(c, c->h - 1);
      c->h--;
      flush_clear(c);
      if (s->fn == op_br_if) {
        uint32_t skip = label_new(j);
        if (!skip) {
          c->failed = 1;
          continue;
        }
        arch.bz(j, cond, W32, skip);
        br_transfer(c, hts[tgt], s->b);
        arch.b(j, label_for_slot(c, tgt));
        bind_label(j, skip);
      } else { /* br_if_ret: taken -> func end (top nresults read) */
        uint32_t skip = label_new(j);
        if (!skip) {
          c->failed = 1;
          continue;
        }
        arch.bz(j, cond, W32, skip);
        br_transfer(c, hts[tgt], c->cb->nresults);
        arch.b(j, label_for_slot(c, tgt));
        bind_label(j, skip);
      }
      continue;
    }
    if (s->fn == op_br_table) {
      const wtarget *tab = (const wtarget *)s->aux;
      uint32_t n = s->a;
      uint32_t h0 = c->h - 1; /* after popping the index */
      int idx = get_input(c, c->h - 1);
      /* the helper path pops the index from the POOL at runtime: mark
       * it dirty so the flush writes the register back; the inline
       * path compares the register itself (flush stores it too, but
       * the value stays in the reg for the cmp chain) */
      c->dirty[c->h - 1] = 1;
      flush_clear(c);
      if (n <= BRT_INLINE) {
        for (uint32_t k = 0; k <= n; k++) {
          uint32_t tidx = (uint32_t)(tab[k].pc - slots);
          if (k < n) {
            uint32_t skip = label_new(j);
            if (!skip) {
              c->failed = 1;
              break;
            }
            arch.cmp_imm(j, idx, k, W32);
            arch.bcond(j, CC_NE, skip);
            c->h = h0;
            if (!tab[k].keep)
              br_transfer(c, hts[tidx], tab[k].arity);
            arch.b(j, label_for_slot(c, tidx));
            bind_label(j, skip);
          } else { /* default arm */
            c->h = h0;
            if (!tab[k].keep)
              br_transfer(c, hts[tidx], tab[k].arity);
            arch.b(j, label_for_slot(c, tidx));
          }
        }
      } else {
        arch.arg_reg(j, 0, RT);
        arch.arg_imm(j, 1, (uintptr_t)s);
        arch.arg_imm(j, 2, (uintptr_t)slots);
        arch.bl(j, (const void *)(uintptr_t)br_table);
        /* chosen slot index in w0: compare chain to labels */
        for (uint32_t k = 0; k <= n; k++) {
          /* the helper returns the TARGET SLOT INDEX, not the arm
           * number: compare against tidx itself */
          uint32_t tidx = (uint32_t)(tab[k].pc - slots);
          arch.cmp_imm(j, RS0, tidx, W32); /* return value in x0 */
          arch.bcond(j, CC_EQ, label_for_slot(c, tidx));
        }
      }
      continue;
    }
    if (s->fn == op_if) {
      uint32_t tgt = (uint32_t)((const wslot *)s->aux - slots);
      int cond = get_input(c, c->h - 1);
      consume(c, c->h - 1);
      c->h--;
      flush_clear(c);
      arch.bz(j, cond, W32, label_for_slot(c, tgt));
      continue;
    }
    if (s->fn == op_call) {
      flush_clear(c);
      arch.arg_reg(j, 0, RT);
      arch.arg_imm(j, 1, (uintptr_t)s->aux);
      arch.bl(j, (const void *)(uintptr_t)call);
      arch.reload_mem(j);
      arch.stopcheck(j, c->unwind);
      c->h = hts[i + 1 < c->ns ? i + 1 : i];
      continue;
    }
    if (s->fn == op_call_indirect) {
      flush_clear(c);
      arch.arg_reg(j, 0, RT);
      arch.arg_imm(j, 1, s->a);
      arch.arg_imm(j, 2, s->c);
      arch.bl(j, (const void *)(uintptr_t)call_indirect);
      arch.reload_mem(j);
      arch.stopcheck(j, c->unwind);
      c->h = hts[i + 1 < c->ns ? i + 1 : i];
      continue;
    }
    if (s->fn == op_ret) {
      flush(c);
      arch.epilogue_ret(j, c->cb->nresults);
      continue;
    }

    /* linear ops, dispatched on the recorded wasm opcode */
    switch (ops[i]) {
    case WOP_NOP:
    case WOP_I32_REINTERPRET_F32:
    case WOP_I64_REINTERPRET_F64:
    case WOP_F32_REINTERPRET_I32:
    case WOP_F64_REINTERPRET_I64:
      break; /* bit-identical in slots: no code */
    case WOP_UNREACHABLE:
      arch.trapstub(j, WTRAP_UNREACHABLE, c->unwind);
      break;
    case WOP_DROP:
      consume(c, c->h - 1);
      c->h--;
      break;
    case WOP_SELECT:
    case WOP_SELECT_T: {
      int cond = get_input(c, c->h - 1);
      int b = get_input(c, c->h - 2);
      int a = get_input(c, c->h - 3);
      if (c->failed)
        break;
      consume(c, c->h - 1);
      consume(c, c->h - 2);
      arch.csel(j, a, a, b, cond); /* dst = a's reg */
      c->h -= 2;
      replace_reg(c, c->h - 1, a);
      break;
    }
    case WOP_I32_CONST:
    case WOP_F32_CONST:
      emit_const(c, s->a, W32);
      break;
    case WOP_I64_CONST:
    case WOP_F64_CONST:
      emit_const(c, (uint64_t)s->a | (uint64_t)s->b << 32, W64);
      break;
    case WOP_REF_NULL:
      emit_const(c, 0, W64);
      break;
    case WOP_LOCAL_GET:
      emit_local_get(c, s->a);
      break;
    case WOP_LOCAL_SET:
      emit_local_set(c, s->a, 0);
      break;
    case WOP_LOCAL_TEE:
      emit_local_set(c, s->a, 1);
      break;
    case WOP_REF_IS_NULL: {
      int r = get_input(c, c->h - 1);
      if (c->failed)
        break;
      arch.eqz(j, r, r, W64);
      c->dirty[c->h - 1] = 1;
      break;
    }
    default:
      if (emit_divrem(c, ops[i]))
        break;
      if (alu_inline(c, ops[i]))
        break;
      if (fp_inline(c, ops[i]))
        break;
      if (mem_inline(c, ops[i], s->a))
        break;
      emit_wrapper(c, s); /* everything else: interpreter handler */
      c->h = hts[i + 1 < c->ns ? i + 1 : i];
      break;
    }
  }
  if (c->failed || j.oom)
    return -1;
  /* unwind epilogue (trap/stop unwind paths) */
  bind_label(j, c->unwind);
  arch.epilogue_unwind(j);
  /* patch fixups (labels are function-local) */
  for (uint32_t k = 0; k < j.nfixups; k++) {
    uint32_t target = j.lab_at[j.fixups[k].label - 1];
    if (target == 0xffffffffu)
      return -1; /* unbound label: corrupt stream — fall back */
    if (arch.patch(j, j.fixups[k].kind, j.fixups[k].at, target))
      return -1; /* branch out of range — fall back */
  }
  return 0;
}

/* ------------------------------------------------------- driver api */

static void *jalloc(wasm_alloc *al, size_t n) {
  return al->alloc(al->ctx, n ? n : 1);
}

static void jerr(char *err, size_t errsz, const char *msg) {
  size_t i = 0;
  if (!err || !errsz)
    return;
  while (msg[i] && i + 1 < errsz) {
    err[i] = msg[i];
    i++;
  }
  err[i] = 0;
}

int wasm_jit_available(void) { return 1; }

int wasm_jit_compile_all(wasm_instance *in, char *err, size_t errsz) {
  const wasm_module *m = in->m;
  struct jit *j;
  wjc c;
  uint32_t fi;

  j = (struct jit *)jalloc(in->al, sizeof(*j));
  if (!j)
    goto oom;
  memset(j, 0, sizeof(*j));
  j->al = in->al;
  in->jit = j;

  j->fns = (struct jfunc *)jalloc(in->al, (m->nfuncs ? m->nfuncs : 1) * sizeof(*j->fns));
  j->thunks = (wslot *)jalloc(in->al, (m->nfuncs ? m->nfuncs : 1) * sizeof(wslot));
  if (!j->fns || !j->thunks)
    goto oom;
  memset(j->fns, 0, (m->nfuncs ? m->nfuncs : 1) * sizeof(*j->fns));

  memset(&c, 0, sizeof(c));
  c.j = j;

  for (fi = 0; fi < m->nfuncs; fi++) {
    wcallobj *cb = &in->cbs[m->nimp_funcs + fi];
    const wfunc *wf = &m->funcs[fi];
    uint32_t start = j->len;
    uint32_t nloc;
    wcur lc;
    uint32_t li = 0;

    /* per-function compiler state */
    j->nfixups = 0;
    j->nlab = 0;
    c.cb = cb;
    c.slots = cb->entry;
    c.ns = cb->ns;
    c.lo = cb->nparams + cb->nlocals_extra;
    c.h = 0;
    c.nfree = 0;
    c.failed = 0;
    for (int k = 0; k < NROP; k++)
      c.freeops[c.nfree++] = ROP0 + k;

    c.regof = (int32_t *)jalloc(
        in->al, (cb->maxstack ? cb->maxstack : 1) * sizeof(*c.regof));
    c.dirty = (uint8_t *)jalloc(in->al, (cb->maxstack ? cb->maxstack : 1));
    c.slot_label = (uint32_t *)jalloc(in->al, (c.ns ? c.ns : 1) * sizeof(uint32_t));
    c.localtype = (uint8_t *)jalloc(in->al, (c.lo ? c.lo : 1));
    if (!c.regof || !c.dirty || !c.slot_label || !c.localtype)
      goto oom_fn;
    memset(c.regof, 0xff,
           (cb->maxstack ? cb->maxstack : 1) * sizeof(*c.regof)); /* -1 */
    memset(c.dirty, 0, cb->maxstack ? cb->maxstack : 1);
    memset(c.slot_label, 0, (c.ns ? c.ns : 1) * sizeof(uint32_t));

    /* local types: params first, then the decl pairs (count, vt) */
    for (uint32_t k = 0; k < cb->nparams; k++)
      c.localtype[k] = m->types[cb->typeidx].params[k];
    li = cb->nparams;
    lc.p = wf->locals;
    lc.end = wf->locals + wf->locals_len;
    if (w_u32(&lc, &nloc)) {
      jerr(err, errsz, "jit: bad locals");
      goto fail_fn;
    }
    for (uint32_t k = 0; k < nloc; k++) {
      uint32_t cnt;
      uint8_t vt;
      if (w_u32(&lc, &cnt) || w_valtype(&lc, &vt)) {
        jerr(err, errsz, "jit: bad locals");
        goto fail_fn;
      }
      for (uint32_t q = 0; q < cnt && li < c.lo; q++)
        c.localtype[li++] = vt;
    }

    c.unwind = label_new(*j);
    if (!c.unwind)
      goto oom_fn;

    if (c.lo + cb->maxstack > MAX_FRAME_SLOTS) {
      /* frame too large for slot immediates: interpreter fallback */
      in->al->free(in->al->ctx, c.regof);
      in->al->free(in->al->ctx, c.dirty);
      in->al->free(in->al->ctx, c.slot_label);
      in->al->free(in->al->ctx, c.localtype);
      continue;
    }

    if (translate(&c) == 0) {
      /* success: entry offset stored until publish; install the
       * op_jit_enter thunk (original stream kept in thunk->next for
       * debugging/fallback) */
      j->fns[fi].code = (void *)(uintptr_t)start; /* entry offset */
      cb->jit = &j->fns[fi];
      j->thunks[fi] = (wslot){.fn = op_jit_enter,
                              .next = cb->entry,
                              .aux = cb,
                              .a = 0,
                              .b = 0,
                              .c = 0,
                              .d = 0};
      cb->entry = &j->thunks[fi];
    } else {
      j->len = start; /* truncate: interpreter fallback */
    }
    in->al->free(in->al->ctx, c.regof);
    in->al->free(in->al->ctx, c.dirty);
    in->al->free(in->al->ctx, c.slot_label);
    in->al->free(in->al->ctx, c.localtype);
    continue;
  oom_fn:
    in->al->free(in->al->ctx, c.regof);
    in->al->free(in->al->ctx, c.dirty);
    in->al->free(in->al->ctx, c.slot_label);
    in->al->free(in->al->ctx, c.localtype);
    goto oom;
  fail_fn:
    in->al->free(in->al->ctx, c.regof);
    in->al->free(in->al->ctx, c.dirty);
    in->al->free(in->al->ctx, c.slot_label);
    in->al->free(in->al->ctx, c.localtype);
    return -1;
  }

  if (j->len) {
    j->exec = wjit_publish(j->buf, (size_t)j->len * 4);
    if (!j->exec) {
      jerr(err, errsz, "jit: publish failed");
      return -1;
    }
    j->exec_len = (size_t)j->len * 4;
    j->published = 1;
    for (fi = 0; fi < m->nfuncs; fi++)
      if (in->cbs[m->nimp_funcs + fi].jit) {
        j->fns[fi].code = (char *)j->exec + (uintptr_t)j->fns[fi].code * 4;
      }
  }
  return 0;
oom:
  jerr(err, errsz, "out of memory");
  return -1;
}

void wasm_jit_free(wasm_instance *in) {
  struct jit *j = in->jit;
  if (!j)
    return;
  /* NOTE(exec): the published page stays mapped for the process
   * lifetime (hosts exit with the instance; kernel integration will
   * add an unmap hook when exec pages come from the kernel pool) */
  if (j->buf)
    in->al->free(in->al->ctx, j->buf);
  if (j->fixups)
    in->al->free(in->al->ctx, j->fixups);
  if (j->lab_at)
    in->al->free(in->al->ctx, j->lab_at);
  if (j->fns)
    in->al->free(in->al->ctx, j->fns);
  if (j->thunks)
    in->al->free(in->al->ctx, j->thunks);
  in->al->free(in->al->ctx, j);
  in->jit = NULL;
}

} // namespace wasm
} // namespace moos
