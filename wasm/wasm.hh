/* moos wasm runtime — public API + internal engine declarations.
 *
 * Freestanding C11, arch-independent, no libc deps beyond stdint/stddef.
 * Placement-agnostic: the same core links into the moosk kernel (kernel-space
 * guests) or into any host (test-moosk-wasm on POSIX, future moosk userspace).
 * No global mutable state; everything hangs off the instance/wctx.
 */
#ifndef MOOSK_WASM_H
#define MOOSK_WASM_H

#include <stddef.h>
#include <stdint.h>

/* memory helpers: the host build uses libc; the moosk kernel build uses
 * the shared freestanding moosk/string.h (the mem and str helpers
 * compiled into the kernel). MOOSK_WASM_HOST is defined by the wasm
 * Makefile only. */
#ifdef MOOSK_WASM_HOST
#include <string.h>
#else
#include "moosk/string.hh"

#endif

namespace moos {
namespace wasm {

// FIXME: No more WT_ or wasm_ prefixes or so, we use C++ namespaces now, or
// class enums!
extern "C" {

/* bounded err-string copy shared by the decode/validate/jit error paths */
static inline void wasm_err_set(char *dst, size_t cap, const char *s) {
  size_t i = 0;
  if (!dst || !cap)
    return;
  while (s[i] && i + 1 < cap) {
    dst[i] = s[i];
    i++;
  }
  dst[i] = 0;
}

/* ---------------------------------------------------------------- values */

enum {
  WT_I32 = 0x7f,
  WT_I64 = 0x7e,
  WT_F32 = 0x7d,
  WT_F64 = 0x7c,
  WT_FUNCREF = 0x70,
  WT_EXTERNREF = 0x6f,
};

typedef struct wasm_val {
  uint8_t type;
  union {
    uint32_t i32;
    uint64_t i64;
    uint32_t f32_bits;
    uint64_t f64_bits;
    void *ref;
  } u;
} wasm_val;

static inline int wt_is_num(uint8_t t) {
  return t == WT_I32 || t == WT_I64 || t == WT_F32 || t == WT_F64;
}
static inline int wt_is_ref(uint8_t t) {
  return t == WT_FUNCREF || t == WT_EXTERNREF;
}

/* ------------------------------------------------------------- allocator */

// FIXME: Just always use the moosk memory allocation functions, its just that
// when using it as userspace tool for tests, libc is used to impl. them insted.
typedef struct wasm_alloc {
  void *(*alloc)(void *ctx, size_t size);          /* required */
  void (*free)(void *ctx, void *ptr);              /* required */
  void *(*calloc)(void *ctx, size_t n, size_t sz); /* optional */
  void *ctx;
} wasm_alloc;

/* NULL = default (libc malloc/free on hosts; kernel passes its own). */
extern wasm_alloc wasm_alloc_libc;

/* ---------------------------------------------------------------- limits */

typedef struct wasm_limits {
  uint32_t mem_max_pages;   /* hard cap for memory.grow (wasm pages) */
  size_t value_stack_bytes; /* operand/local slot pool */
  uint32_t call_depth;      /* frames */
} wasm_limits;

wasm_limits wasm_limits_default(void); /* 16 MiB mem, 64 KiB stack, 256 calls */

/* ---------------------------------------------------------------- module */

typedef struct {
  const char *ptr;
  uint32_t len;
} wname;

typedef struct {
  uint32_t nparams, nresults;
  uint8_t *params;  /* [nparams] valtypes */
  uint8_t *results; /* [nresults] valtypes */
} wfunctype;

typedef struct {
  uint32_t min, max;
  int has_max;
} wlimits;

typedef struct {
  wname mod, field;
  uint8_t kind; /* 0=func 1=table 2=memory 3=global */
  /* func: */
  uint32_t typeidx;
  /* table: */
  uint8_t reftype;
  wlimits table;
  /* memory: */
  wlimits mem;
  /* global: */
  uint8_t gt;
  int mut;
} wimport;

typedef struct {
  uint8_t type;
  int mut;
  const uint8_t *init; /* raw const-expr bytes (evaluated at inst.) */
  size_t init_len;
} wglobal;

typedef struct {
  wname name;
  uint8_t kind; /* 0=func 1=table 2=memory 3=global */
  uint32_t idx;
} wexport;

typedef struct {
  uint8_t typeidx_pad_;  /* unused; keeps designated-init style uniform */
  const uint8_t *locals; /* raw decl pairs (count, valtype)* */
  size_t locals_len;
  const uint8_t *code; /* raw expr bytes */
  size_t code_len;
} wfunc;

enum { WELEM_ACTIVE = 0, WELEM_PASSIVE = 1, WELEM_DECL = 2 };

/* ------------------------------------------------------ binary vocabulary */

enum wsec {
  WSEC_CUSTOM = 0,
  WSEC_TYPE = 1,
  WSEC_IMPORT = 2,
  WSEC_FUNC = 3,
  WSEC_TABLE = 4,
  WSEC_MEMORY = 5,
  WSEC_GLOBAL = 6,
  WSEC_EXPORT = 7,
  WSEC_START = 8,
  WSEC_ELEM = 9,
  WSEC_CODE = 10,
  WSEC_DATA = 11,
  WSEC_DATACOUNT = 12,
};

/* import/export index kinds share this numbering (spec: kind byte) */
enum wkind {
  WK_FUNC = 0,
  WK_TABLE = 1,
  WK_MEMORY = 2,
  WK_GLOBAL = 3,
};

enum wblocktype {
  WBT_EMPTY = 0x40,
  WFT_FUNC = 0x60, /* functype form byte */
};

/* table section entry marker: 0x40 0x00 rt limits expr = table with
 * inline per-element initializer (function-references form) */
enum { WTAB_INIT = 0x40 };

enum wlimits_flag {
  WLIMITS_HAS_MAX = 0x01,
};

enum welemkind {
  WELEMKIND_FUNCREF = 0x00,
};

enum wop {
  WOP_UNREACHABLE = 0x00,
  WOP_NOP = 0x01,
  WOP_BLOCK = 0x02,
  WOP_LOOP = 0x03,
  WOP_IF = 0x04,
  WOP_ELSE = 0x05,
  WOP_END = 0x0b,
  WOP_BR = 0x0c,
  WOP_BR_IF = 0x0d,
  WOP_BR_TABLE = 0x0e,
  WOP_RETURN = 0x0f,
  WOP_CALL = 0x10,
  WOP_CALL_INDIRECT = 0x11,
  WOP_DROP = 0x1a,
  WOP_SELECT = 0x1b,
  WOP_SELECT_T = 0x1c,
  WOP_LOCAL_GET = 0x20,
  WOP_LOCAL_SET = 0x21,
  WOP_LOCAL_TEE = 0x22,
  WOP_GLOBAL_GET = 0x23,
  WOP_GLOBAL_SET = 0x24,
  WOP_TABLE_GET = 0x25, /* unsupported: reference-types tables */
  WOP_TABLE_SET = 0x26, /* unsupported */
  WOP_I32_LOAD = 0x28,
  WOP_I64_LOAD = 0x29,
  WOP_F32_LOAD = 0x2a,
  WOP_F64_LOAD = 0x2b,
  WOP_I32_LOAD8_S = 0x2c,
  WOP_I32_LOAD8_U = 0x2d,
  WOP_I32_LOAD16_S = 0x2e,
  WOP_I32_LOAD16_U = 0x2f,
  WOP_I64_LOAD8_S = 0x30,
  WOP_I64_LOAD8_U = 0x31,
  WOP_I64_LOAD16_S = 0x32,
  WOP_I64_LOAD16_U = 0x33,
  WOP_I64_LOAD32_S = 0x34,
  WOP_I64_LOAD32_U = 0x35,
  WOP_I32_STORE = 0x36,
  WOP_I64_STORE = 0x37,
  WOP_F32_STORE = 0x38,
  WOP_F64_STORE = 0x39,
  WOP_I32_STORE8 = 0x3a,
  WOP_I32_STORE16 = 0x3b,
  WOP_I64_STORE8 = 0x3c,
  WOP_I64_STORE16 = 0x3d,
  WOP_I64_STORE32 = 0x3e,
  WOP_MEMORY_SIZE = 0x3f,
  WOP_MEMORY_GROW = 0x40,
  WOP_I32_CONST = 0x41,
  WOP_I64_CONST = 0x42,
  WOP_F32_CONST = 0x43,
  WOP_F64_CONST = 0x44,
  WOP_I32_EQZ = 0x45,
  WOP_I32_EQ = 0x46,
  WOP_I32_NE = 0x47,
  WOP_I32_LT_S = 0x48,
  WOP_I32_LT_U = 0x49,
  WOP_I32_GT_S = 0x4a,
  WOP_I32_GT_U = 0x4b,
  WOP_I32_LE_S = 0x4c,
  WOP_I32_LE_U = 0x4d,
  WOP_I32_GE_S = 0x4e,
  WOP_I32_GE_U = 0x4f,
  WOP_I64_EQZ = 0x50,
  WOP_I64_EQ = 0x51,
  WOP_I64_NE = 0x52,
  WOP_I64_LT_S = 0x53,
  WOP_I64_LT_U = 0x54,
  WOP_I64_GT_S = 0x55,
  WOP_I64_GT_U = 0x56,
  WOP_I64_LE_S = 0x57,
  WOP_I64_LE_U = 0x58,
  WOP_I64_GE_S = 0x59,
  WOP_I64_GE_U = 0x5a,
  WOP_F32_EQ = 0x5b,
  WOP_F32_NE = 0x5c,
  WOP_F32_LT = 0x5d,
  WOP_F32_GT = 0x5e,
  WOP_F32_LE = 0x5f,
  WOP_F32_GE = 0x60,
  WOP_F64_EQ = 0x61,
  WOP_F64_NE = 0x62,
  WOP_F64_LT = 0x63,
  WOP_F64_GT = 0x64,
  WOP_F64_LE = 0x65,
  WOP_F64_GE = 0x66,
  WOP_I32_CLZ = 0x67,
  WOP_I32_CTZ = 0x68,
  WOP_I32_POPCNT = 0x69,
  WOP_I32_ADD = 0x6a,
  WOP_I32_SUB = 0x6b,
  WOP_I32_MUL = 0x6c,
  WOP_I32_DIV_S = 0x6d,
  WOP_I32_DIV_U = 0x6e,
  WOP_I32_REM_S = 0x6f,
  WOP_I32_REM_U = 0x70,
  WOP_I32_AND = 0x71,
  WOP_I32_OR = 0x72,
  WOP_I32_XOR = 0x73,
  WOP_I32_SHL = 0x74,
  WOP_I32_SHR_S = 0x75,
  WOP_I32_SHR_U = 0x76,
  WOP_I32_ROTL = 0x77,
  WOP_I32_ROTR = 0x78,
  WOP_I64_CLZ = 0x79,
  WOP_I64_CTZ = 0x7a,
  WOP_I64_POPCNT = 0x7b,
  WOP_I64_ADD = 0x7c,
  WOP_I64_SUB = 0x7d,
  WOP_I64_MUL = 0x7e,
  WOP_I64_DIV_S = 0x7f,
  WOP_I64_DIV_U = 0x80,
  WOP_I64_REM_S = 0x81,
  WOP_I64_REM_U = 0x82,
  WOP_I64_AND = 0x83,
  WOP_I64_OR = 0x84,
  WOP_I64_XOR = 0x85,
  WOP_I64_SHL = 0x86,
  WOP_I64_SHR_S = 0x87,
  WOP_I64_SHR_U = 0x88,
  WOP_I64_ROTL = 0x89,
  WOP_I64_ROTR = 0x8a,
  WOP_F32_ABS = 0x8b,
  WOP_F32_NEG = 0x8c,
  WOP_F32_CEIL = 0x8d,
  WOP_F32_FLOOR = 0x8e,
  WOP_F32_TRUNC = 0x8f,
  WOP_F32_NEAREST = 0x90,
  WOP_F32_SQRT = 0x91,
  WOP_F32_ADD = 0x92,
  WOP_F32_SUB = 0x93,
  WOP_F32_MUL = 0x94,
  WOP_F32_DIV = 0x95,
  WOP_F32_MIN = 0x96,
  WOP_F32_MAX = 0x97,
  WOP_F32_COPYSIGN = 0x98,
  WOP_F64_ABS = 0x99,
  WOP_F64_NEG = 0x9a,
  WOP_F64_CEIL = 0x9b,
  WOP_F64_FLOOR = 0x9c,
  WOP_F64_TRUNC = 0x9d,
  WOP_F64_NEAREST = 0x9e,
  WOP_F64_SQRT = 0x9f,
  WOP_F64_ADD = 0xa0,
  WOP_F64_SUB = 0xa1,
  WOP_F64_MUL = 0xa2,
  WOP_F64_DIV = 0xa3,
  WOP_F64_MIN = 0xa4,
  WOP_F64_MAX = 0xa5,
  WOP_F64_COPYSIGN = 0xa6,
  WOP_I32_WRAP_I64 = 0xa7,
  WOP_I32_TRUNC_F32_S = 0xa8,
  WOP_I32_TRUNC_F32_U = 0xa9,
  WOP_I32_TRUNC_F64_S = 0xaa,
  WOP_I32_TRUNC_F64_U = 0xab,
  WOP_I64_EXTEND_I32_S = 0xac,
  WOP_I64_EXTEND_I32_U = 0xad,
  WOP_I64_TRUNC_F32_S = 0xae,
  WOP_I64_TRUNC_F32_U = 0xaf,
  WOP_I64_TRUNC_F64_S = 0xb0,
  WOP_I64_TRUNC_F64_U = 0xb1,
  WOP_F32_CONVERT_I32_S = 0xb2,
  WOP_F32_CONVERT_I32_U = 0xb3,
  WOP_F32_CONVERT_I64_S = 0xb4,
  WOP_F32_CONVERT_I64_U = 0xb5,
  WOP_F32_DEMOTE_F64 = 0xb6,
  WOP_F64_CONVERT_I32_S = 0xb7,
  WOP_F64_CONVERT_I32_U = 0xb8,
  WOP_F64_CONVERT_I64_S = 0xb9,
  WOP_F64_CONVERT_I64_U = 0xba,
  WOP_F64_PROMOTE_F32 = 0xbb,
  WOP_I32_REINTERPRET_F32 = 0xbc,
  WOP_I64_REINTERPRET_F64 = 0xbd,
  WOP_F32_REINTERPRET_I32 = 0xbe,
  WOP_F64_REINTERPRET_I64 = 0xbf,
  WOP_I32_EXTEND8_S = 0xc0,
  WOP_I32_EXTEND16_S = 0xc1,
  WOP_I64_EXTEND8_S = 0xc2,
  WOP_I64_EXTEND16_S = 0xc3,
  WOP_I64_EXTEND32_S = 0xc4,
  WOP_REF_NULL = 0xd0,
  WOP_REF_IS_NULL = 0xd1,
  WOP_REF_FUNC = 0xd2,
  WOP_PREFIX_FC = 0xfc, /* sub-opcode follows (enum wfc) */
};

enum wfc {
  WFC_I32_TRUNC_SAT_F32_S = 0,
  WFC_I32_TRUNC_SAT_F32_U = 1,
  WFC_I32_TRUNC_SAT_F64_S = 2,
  WFC_I32_TRUNC_SAT_F64_U = 3,
  WFC_I64_TRUNC_SAT_F32_S = 4,
  WFC_I64_TRUNC_SAT_F32_U = 5,
  WFC_I64_TRUNC_SAT_F64_S = 6,
  WFC_I64_TRUNC_SAT_F64_U = 7,
  WFC_MEMORY_INIT = 8,
  WFC_DATA_DROP = 9,
  WFC_MEMORY_COPY = 10,
  WFC_MEMORY_FILL = 11,
  /* table.init binary order: elemidx FIRST, then tableidx */
  WFC_TABLE_INIT = 12,
  WFC_ELEM_DROP = 13,
  WFC_TABLE_COPY = 14,
  WFC_TABLE_GROW = 15,
  WFC_TABLE_SIZE = 16,
  WFC_TABLE_FILL = 17,
};

/* element segment entry: funcidx, null, or global.get (immutable
 * funcref global; resolved at instantiation) */
enum { WEK_FUNC = 0, WEK_NULL, WEK_GLOBAL };
typedef struct {
  uint32_t idx;
  uint8_t kind;
} welem_entry;

// FIXME: Start using types from moosk.hh
typedef struct {
  int mode;
  uint32_t tableidx;
  const uint8_t *offset; /* raw const-expr (active) */
  size_t offset_len;
  welem_entry *funcs;
  uint32_t nfuncs;
} welem;

enum { WDATA_ACTIVE = 0, WDATA_PASSIVE = 1 };

// FIXME: Start using types from moosk.hh
typedef struct {
  int mode;
  uint32_t memidx;
  const uint8_t *offset; /* raw const-expr (active) */
  size_t offset_len;
  const uint8_t *data;
  size_t len;
} wdata;

// FIXME: Start using types from moosk.hh
typedef struct wasm_module {
  wasm_alloc *al;
  uint8_t *bytes; /* owned copy of the input buffer */
  size_t len;

  uint32_t ntypes;
  wfunctype *types;

  uint32_t nimports;
  wimport *imports;
  uint32_t nimp_funcs;   /* imports of kind func (lowest funcidx range) */
  uint32_t nimp_globals; /* imports of kind global (lowest globalidx) */
  uint32_t nimp_mems;    /* imports of kind memory (lowest memidx) */

  uint32_t ntables;
  struct {
    uint8_t reftype;
    wlimits lim;
    /* inline per-element initializer (function-references
     * table form 0x40 0x00 rt limits expr); NULL = none */
    const uint8_t *init;
    size_t init_len;
  } *tables;

  uint32_t nmems;
  wlimits *mems;

  uint32_t nglobals;
  wglobal *globals;

  uint32_t nfuncs; /* local (non-imported) */
  wfunc *funcs;
  uint32_t *func_types; /* [nimp_funcs + nfuncs] typeidx per funcidx */

  uint32_t nexports;
  wexport *exports;
  int has_start;
  uint32_t start;

  uint32_t nelems;
  welem *elems;

  uint32_t ndatas;
  wdata *datas;

  uint32_t ndatas_checked; /* datacount section */
  int has_datacount;
} wasm_module;

/* decode = structural parse only; wasm_module_validate is the full check */
wasm_module *wasm_module_decode(const uint8_t *buf, size_t len, wasm_alloc *al,
                                char *err, size_t errsz);
void wasm_module_free(wasm_module *m);
/* 0 = ok; -1 = invalid (err set with spec-ish reason) */
int wasm_module_validate(const wasm_module *m, char *err, size_t errsz);

/* debug: human summary of the module (host tool `dump`) */
void wasm_module_dump(const wasm_module *m);

/* ---------------------------------------------------------------- traps */

enum {
  WTRAP_NONE = 0,
  WTRAP_UNREACHABLE,
  WTRAP_OOB_MEMORY,
  WTRAP_OOB_TABLE,
  WTRAP_DIV_ZERO,
  WTRAP_INT_OVERFLOW,
  WTRAP_BAD_TYPE,        /* indirect call signature mismatch */
  WTRAP_UNINIT_ELEM,     /* null table element */
  WTRAP_EXHAUSTED_STACK, /* value stack */
  WTRAP_EXHAUSTED_CALLS, /* frame pool */
  WTRAP_DATA_OOB,
  WTRAP_ELEMOFF_OOB,
  WTRAP_BAD_CONV,  /* NaN into integer (trunc) */
  WTRAP_INTERNAL,  /* engine limitation (unsupported feature at runtime) */
  WTRAP_TABLE_OOB, /* table.get/set/fill/copy/init bounds ("out of bounds
                      table access"); WTRAP_OOB_TABLE stays the
                      call_indirect "undefined element" */
};
const char *wasm_trap_name(int trap);

/* ------------------------------------------------------------- hostcalls */

typedef struct wctx wctx;
typedef struct wasm_instance wasm_instance;

/* Host function. Reads/writes guest state via t (memory helper below).
 * Sets t->stop (proc_exit) to end execution. */
typedef void (*wasm_hostfn)(void *hctx, wctx *t, const wasm_val *params,
                            uint32_t nparams, wasm_val *results,
                            uint32_t nresults);

/* guest memory access (bounds-checked; NULL = OOB) */
void *wasm_mem_ptr(wasm_instance *in, uint32_t addr, uint32_t size);

struct wctx {
  wasm_instance *inst;
  uint8_t *mem;       /* guest linear memory (updated on grow) */
  uint64_t mem_bytes; /* current size in bytes (u64: 65536 pages = 4 GiB must not wrap) */
  uint64_t *sp_base, *sp_end, *sp, *fb; /* value/locals slot pool */
  struct wframe {
    const struct wslot *ret_pc;
    uint64_t *ret_sp;
    uint64_t *caller_fb; /* restored on return */
  } *frames;
  int32_t fp; /* -1 = none */
  uint32_t fp_max;
  int trap;
  int stop; /* host requested end (proc_exit) */
  uint32_t exit_code;
};

/* exported funcidx (for wasm_instance_run_by_idx) */
const wexport *wasm_module_find_export(const wasm_module *m, const char *name);
/* length-aware form (names may contain NUL bytes) */
const wexport *wasm_module_find_export_n(const wasm_module *m,
                                         const uint8_t *name, uint32_t len);

/* ------------------------------------------------------------- instance */

typedef struct wasm_host_imports {
  /* arrays parallel to module->imports (func kind only, in order) */
  wasm_hostfn *fns; /* [nimp_funcs] */
  void **ctxs;      /* [nimp_funcs] */
  /* initial values for imported globals, in import order; NULL or
   * zero-filled entries become 0 (the kernel has no host globals) */
  const wasm_val *gvals; /* [nimp_globals] */
  /* host memory backing an imported memory: an imported memory is
   * instantiated as a private allocation of at least this many
   * pages (the spectest host exports a 1-page memory; modules
   * may declare a smaller minimum); 0 = declared minimum only */
  uint32_t mem_min_pages;
} wasm_host_imports;

wasm_instance *wasm_instance_new(const wasm_module *m,
                                 const wasm_host_imports *hi,
                                 const wasm_limits *lim, wasm_alloc *al,
                                 char *err, size_t errsz);
void wasm_instance_free(wasm_instance *in);
/* exec an exported function by name; returns trap (0 = ok) */
/* after a run: guest exit code (proc_exit) + whether the guest exited */
uint32_t wasm_instance_exit_code(const wasm_instance *in, int *stopped);

int wasm_instance_run(wasm_instance *in, const char *func,
                      const wasm_val *params, uint32_t nparams,
                      wasm_val *results, uint32_t nresults, char *err,
                      size_t errsz);
/* run by export entry (avoids name lookup; used by the wast runner) */
/* engine busy? (one wctx per instance; cross-instance callers use
 * this to refuse recursion into a running instance) */
int wasm_instance_busy(const wasm_instance *in);
int wasm_instance_run_export(wasm_instance *in, const wexport *e,
                             const wasm_val *params, uint32_t nparams,
                             wasm_val *results, uint32_t nresults, char *err,
                             size_t errsz);
uint32_t wasm_instance_mem_size(wasm_instance *in); /* bytes */
/* 0 = ok, -1 = failed (not grown) */
int wasm_instance_mem_grow(wasm_instance *in, uint32_t pages);

/* host read/write of a global (module-level gidx, imports first);
 * for tooling/wast get/set actions */
int wasm_instance_get_global(wasm_instance *in, uint32_t gidx, wasm_val *out);
int wasm_instance_set_global(wasm_instance *in, uint32_t gidx,
                             const wasm_val *v);
int wasm_instance_mem_grow(wasm_instance *in, uint32_t pages);

/* backend selection: "interp" (always) or "jit" (native code backend,
 * compiled in when the build has one for the host architecture; check
 * wasm_jit_available()). The jit compiles whole functions upfront and
 * falls back to the interpreter per function for anything it cannot
 * translate. */
int wasm_jit_available(void);
wasm_instance *wasm_instance_new_backend(const wasm_module *m,
                                         const wasm_host_imports *hi,
                                         const wasm_limits *lim, wasm_alloc *al,
                                         const char *backend, char *err,
                                         size_t errsz);

/* debug dump of the compiled slot IR of one function (host tool `dump`) */
typedef struct wdump {
  void (*puts)(void *ctx, const char *s); /* required */
  void *ctx;
} wdump;
void wasm_instance_dump_ir(wasm_instance *in, uint32_t funcidx, wdump *d);

/* --------------------------------------------------- wasi preview1 layer */

typedef struct wasi_backend {
  void *ctx;
  /* each returns errno-style 0 on success; -1 falls back to generic */
  uint32_t (*write)(void *ctx, uint32_t fd, const uint8_t *buf, uint32_t len);
  uint32_t (*read)(void *ctx, uint32_t fd, uint8_t *buf, uint32_t len);
  uint32_t (*close)(void *ctx, uint32_t fd);
  void (*exit)(void *ctx, uint32_t code);
  uint64_t (*clock)(void *ctx, uint32_t clock_id); /* ns */
  void (*random)(void *ctx, uint8_t *buf, uint32_t len);
  /* args/environ */
  char **args;
  uint32_t nargs;
  char **envs;
  uint32_t nenvs;
} wasi_backend;

/* Installs handlers for the module's "wasi_snapshot_preview1" FUNC
 * imports. hi->fns/ctxs are indexed by FUNC-IMPORT index (matching the
 * engine's hosts[]); slots for other imports are left untouched (the
 * caller fills them). */
int wasi_p1_install(const wasm_module *m, wasm_host_imports *hi,
                    const wasi_backend *be);
}

/* ------------------------------------------------------------ internal --
 * Shared cursor/LEB helpers (decode.c) used by validate.c and interp.c. */

typedef struct wcur {
  const uint8_t *p, *end;
} wcur;

int w_u32(wcur *c, uint32_t *out);
int w_s32(wcur *c, int32_t *out);
int w_s64(wcur *c, int64_t *out);
int w_name(wcur *c, wname *out);
/* 0 = valid UTF-8 (no overlongs, no surrogates, <= U+10FFFF) */
int w_utf8_valid(const uint8_t *p, uint32_t n);
int w_skip_bytes(wcur *c, size_t n);
int w_valtype(wcur *c, uint8_t *out);
int w_limits(wcur *c, wlimits *out);

/* module-level lookups used by validator/builder */
static inline uint32_t w_total_funcs(const wasm_module *m) {
  return m->nimp_funcs + m->nfuncs;
}

/* -------------------------------------------------- slot IR + instance
 * (defined in interp.c; shared with the JIT compiler in wasm/jit.c so
 * it can translate the interpreter's pre-resolved slot stream) */

typedef struct wslot wslot;
struct wslot {
  void (*fn)(wctx *t, const wslot *pc);
  const wslot *next;
  const void *aux; /* br target / br_table base / wcallobj* / whost* */
  uint32_t a, b, c, d;
};

typedef struct wtarget { /* br_table entry */
  const wslot *pc;
  uint32_t height;
  uint32_t arity;
  uint32_t keep; /* func-level target: jump, stack untouched */
} wtarget;

struct jfunc; /* JIT-compiled function entry (wasm/jit.cc) */

typedef struct wcallobj {
  const wslot *entry;
  uint32_t ns; /* slot stream length (jit) */
  uint32_t typeidx;
  uint32_t nparams, nresults;
  uint32_t nlocals_extra; /* beyond params */
  uint32_t maxstack;      /* operand slots */
  const uint8_t *ops;     /* wasm opcode per slot (dump + jit dispatch) */
  uint32_t *heights;      /* operand height at each slot (jit only) */
  uint8_t *reach;         /* slot reachable (jit skips dead code) */
  struct jfunc *jit;      /* NULL = run the slot stream (interpreter) */
  wslot *pool;            /* allocation base (slots+targets+ops+heights) */
} wcallobj;

typedef struct whost {
  wasm_hostfn fn;
  void *ctx;
  uint32_t typeidx;
} whost;

/* host-thunk signature cap (interp.cc pv[]/rv[]): decode accepts up to
 * 1000 params per functype, thunks trap beyond this */
enum { WHOST_MAX_SIG = 32 };

struct wtab {
  wcallobj **slots;
  uint32_t len;
};

struct jit; /* per-instance JIT state (wasm/jit.cc) */

// FIXME: Start using types from moosk.hh
typedef struct wasm_instance {
  const wasm_module *m;
  wasm_alloc *al;
  wasm_limits lim;
  uint32_t ncb;      /* nimp_funcs + nfuncs */
  wcallobj *cbs;     /* by module funcidx (imports first) */
  whost *hosts;      /* [nimp_funcs] */
  struct wtab *tabs; /* [ntables] funcref tables */
  uint8_t *elem_dropped;
  uint8_t *mem; /* NULL if no memory */
  uint32_t mem_pages;
  uint64_t *globals; /* flat slots */
  uint32_t nglobals;
  uint8_t *data_dropped;
  struct jit *jit; /* NULL = interpreter only */
  wctx t;          /* single engine thread */
  uint64_t *vstack;
  struct wctx::wframe *frames;
} wasm_instance;

/* ------------------------------------------------- engine hooks (interp.c)
 * Shared with the JIT (wasm/jit.cc) so no semantics are duplicated:
 * the handlers below all end in GO(pc->next) or a plain-return trap,
 * so a C caller may invoke one directly with a slot whose ->next is
 * the resume slot (see wj_slotop in jit.c): the musttail GO lands on
 * the resume slot, which plain-returns to the C caller. */
void op_jit_enter(wctx *t, const wslot *pc);
void op_if(wctx *t, const wslot *pc);
void op_br(wctx *t, const wslot *pc);
void op_br_if(wctx *t, const wslot *pc);
void op_br_ret(wctx *t, const wslot *pc);
void op_br_if_ret(wctx *t, const wslot *pc);
void op_br_table(wctx *t, const wslot *pc);
void op_ret(wctx *t, const wslot *pc);
void op_call(wctx *t, const wslot *pc);
void op_call_indirect(wctx *t, const wslot *pc);
/* wrapper-callable ops (no control flow; end NEXT or trap) */
void op_i32_trunc_f32_s(wctx *t, const wslot *pc);
void op_i32_trunc_f32_u(wctx *t, const wslot *pc);
void op_i32_trunc_f64_s(wctx *t, const wslot *pc);
void op_i32_trunc_f64_u(wctx *t, const wslot *pc);
void op_i64_trunc_f32_s(wctx *t, const wslot *pc);
void op_i64_trunc_f32_u(wctx *t, const wslot *pc);
void op_i64_trunc_f64_s(wctx *t, const wslot *pc);
void op_i64_trunc_f64_u(wctx *t, const wslot *pc);
void op_f32_convert_i32_s(wctx *t, const wslot *pc);
void op_f32_convert_i32_u(wctx *t, const wslot *pc);
void op_f32_convert_i64_s(wctx *t, const wslot *pc);
void op_f32_convert_i64_u(wctx *t, const wslot *pc);
void op_f32_demote_f64(wctx *t, const wslot *pc);
void op_f64_convert_i32_s(wctx *t, const wslot *pc);
void op_f64_convert_i32_u(wctx *t, const wslot *pc);
void op_f64_convert_i64_s(wctx *t, const wslot *pc);
void op_f64_convert_i64_u(wctx *t, const wslot *pc);
void op_f64_promote_f32(wctx *t, const wslot *pc);
void op_i32_trunc_sat_f32_s(wctx *t, const wslot *pc);
void op_i32_trunc_sat_f32_u(wctx *t, const wslot *pc);
void op_i32_trunc_sat_f64_s(wctx *t, const wslot *pc);
void op_i32_trunc_sat_f64_u(wctx *t, const wslot *pc);
void op_i64_trunc_sat_f32_s(wctx *t, const wslot *pc);
void op_i64_trunc_sat_f32_u(wctx *t, const wslot *pc);
void op_i64_trunc_sat_f64_s(wctx *t, const wslot *pc);
void op_i64_trunc_sat_f64_u(wctx *t, const wslot *pc);
void op_f32_min(wctx *t, const wslot *pc);
void op_f32_max(wctx *t, const wslot *pc);
void op_f64_min(wctx *t, const wslot *pc);
void op_f64_max(wctx *t, const wslot *pc);
void op_i32_popcnt(wctx *t, const wslot *pc);
void op_i64_popcnt(wctx *t, const wslot *pc);
void op_memory_size(wctx *t, const wslot *pc);
void op_memory_grow(wctx *t, const wslot *pc);
void op_memory_init(wctx *t, const wslot *pc);
void op_memory_copy(wctx *t, const wslot *pc);
void op_memory_fill(wctx *t, const wslot *pc);
void op_data_drop(wctx *t, const wslot *pc);
void op_table_get(wctx *t, const wslot *pc);
void op_table_set(wctx *t, const wslot *pc);
void op_table_grow(wctx *t, const wslot *pc);
void op_table_fill(wctx *t, const wslot *pc);
void op_table_copy(wctx *t, const wslot *pc);
void op_table_init(wctx *t, const wslot *pc);
void op_table_size(wctx *t, const wslot *pc);
void op_elem_drop(wctx *t, const wslot *pc);
void op_ref_func(wctx *t, const wslot *pc);
void op_global_get(wctx *t, const wslot *pc);
void op_global_set(wctx *t, const wslot *pc);

/* factored engine pieces shared by handlers and the JIT (no
 * duplicated semantics between interpreter and JIT) */
void wasm_br_move(wctx *t, uint32_t abs_height, uint32_t n);
const wtarget *wasm_br_table_pick(wctx *t, const wslot *pc);
const wcallobj *
wasm_call_indirect_resolve(wctx *t, uint32_t tableidx,
                           uint32_t typeidx); /* NULL=trap set */
int wasm_frame_push(wctx *t, const wcallobj *f, const wslot *ret_pc);
void wasm_ret_move(wctx *t, uint32_t n); /* moves results + pops frame */
const wslot *wasm_jit_resume_slot(void);

/* JIT driver hooks (wasm/jit.c, or wasm/jitstub.c in no-backend builds) */
int wasm_jit_compile_all(wasm_instance *in, char *err, size_t errsz);
void wasm_jit_free(wasm_instance *in);
void wj_run(wctx *t, const wcallobj *cb); /* execute a jit-compiled function */

} // namespace wasm
} // namespace moos
#endif /* MOOSK_WASM_H */
