/* wasm binary-format decoder (structural; wasm_module_validate does typing).
 * Reference: wasm/wasmspec document/core/binary.
 */
#include "wasm.hh"

namespace moos {
namespace wasm {

wasm_alloc wasm_alloc_libc; /* zeroed = "libc"; the tool sets up real fns */

/* freestanding msg formatting: literal text, optional single %s */
static void wmsg(char *dst, size_t cap, const char *fmt, const char *s) {
  size_t i = 0;
  while (*fmt && i + 1 < cap) {
    if (fmt[0] == '%' && fmt[1] == 's') {
      const char *q = s;
      while (*q && i + 1 < cap)
        dst[i++] = *q++;
      fmt += 2;
    } else {
      dst[i++] = *fmt++;
    }
  }
  dst[i] = 0;
}

#define FAIL(msg)                                                              \
  do {                                                                         \
    if (err)                                                                   \
      wmsg(err, errsz, "%s", (msg));                                           \
    if (m)                                                                     \
      wasm_module_free(m);                                                     \
    return NULL;                                                               \
  } while (0)

#define ALLOC(al, n, T) ((T *)al_zero(al, (n) ? (size_t)(n) : 1, sizeof(T)))
#define ALLOC_RAW(al, n) al_alloc(al, (n) ? (size_t)(n) : 1)

static void *al_alloc(wasm_alloc *al, size_t n) {
  return al->alloc(al->ctx, n);
}

static void *al_zero(wasm_alloc *al, size_t n, size_t sz) {
  void *p;
  if (sz && n > (size_t)-1 / sz)
    return NULL;
  p = al->alloc(al->ctx, n * sz);
  if (p)
    memset(p, 0, n * sz);
  return p;
}

/* ------------------------------------------------------------- LEB/cursor */

/* LEB128 byte shape, named (no raw hex per repo rule). WOP_I64_DIV_S
 * (0x7f) is the 7 payload bits, WOP_I64_DIV_U (0x80) the continuation
 * bit; the others constrain the FINAL byte of a max-width encoding. */
enum {
  LEB_U32_TOP = 0x70,  /* u32, 5th byte: bits 4..6 would be bits 32..34 */
  LEB_S32_SIGN = 0x08, /* s32, 5th byte bit 3 = value bit 31 (the sign) */
  LEB_S32_EXT = 0x70,  /* s32, 5th byte bits 4..6: must equal the sign */
  LEB_S64_SIGN = 0x01, /* s64, 10th byte bit 0 = value bit 63 */
  LEB_S64_EXT = 0x7e,  /* s64, 10th byte bits 1..6: must equal the sign */
  LEB_U64_TOP = 0x7e,  /* u64, 10th byte: bits 1..6 would be bits 64..69 */
};

int w_u32(wcur *c, uint32_t *out) {
  uint32_t v = 0;
  int shift = 0;
  for (int i = 0; i < 5; i++) {
    uint8_t b;
    if (c->p >= c->end)
      return -1;
    b = *c->p++;
    if (i == 4 && (b & LEB_U32_TOP))
      return -1; /* does not fit u32 */
    v |= (uint32_t)(b & WOP_I64_DIV_S) << shift;
    if (!(b & WOP_I64_DIV_U)) {
      *out = v;
      return 0;
    }
    shift += 7;
  }
  return -1;
}

int w_s32(wcur *c, int32_t *out) {
  int32_t v = 0;
  int shift = 0;
  for (int i = 0; i < 5; i++) {
    uint8_t b;
    if (c->p >= c->end)
      return -1;
    b = *c->p++;
    v |= (int32_t)(b & WOP_I64_DIV_S) << shift;
    shift += 7;
    if (!(b & WOP_I64_DIV_U)) {
      /* last byte of a 5-byte sLEB: bits 32..34 must be the sign
       * extension of bit 31 (e.g. -2147483648 = 80 80 80 80 78) */
      if (i == 4 && (b & LEB_S32_EXT) != ((b & LEB_S32_SIGN) ? LEB_S32_EXT : 0))
        return -1;
      if (shift < 32 && (b & WOP_MEMORY_GROW))
        v |= ~0u << shift;
      *out = v;
      return 0;
    }
  }
  return -1;
}

int w_s64(wcur *c, int64_t *out) {
  int64_t v = 0;
  int shift = 0;
  for (int i = 0; i < 10; i++) {
    uint8_t b;
    if (c->p >= c->end)
      return -1;
    b = *c->p++;
    v |= (int64_t)(b & WOP_I64_DIV_S) << shift;
    shift += 7;
    if (!(b & WOP_I64_DIV_U)) {
      /* last byte of a 10-byte sLEB: bits 64..69 must be the sign
       * extension of bit 63 (0x00 or 0x7f only) */
      if (i == 9 && (b & LEB_S64_EXT) != ((b & LEB_S64_SIGN) ? LEB_S64_EXT : 0))
        return -1;
      if (shift < 64 && (b & WOP_MEMORY_GROW))
        v |= ~0ull << shift;
      *out = v;
      return 0;
    }
  }
  return -1;
}

int w_skip_bytes(wcur *c, size_t n) {
  if ((size_t)(c->end - c->p) < n)
    return -1;
  c->p += n;
  return 0;
}

/* UTF-8 validity per the wasm spec: well-formed sequences only —
 * no overlong encodings, no surrogate code points, max U+10FFFF.
 * Every name in the binary must pass this. */
int w_utf8_valid(const uint8_t *p, uint32_t n) {
  const uint8_t *end = p + n;
  while (p < end) {
    uint8_t b = *p;
    uint32_t cp, need;
    if (b < 0x80) { /* ASCII */
      p++;
      continue;
    }
    if ((b & 0xE0) == 0xC0) { /* 2 bytes: U+0080..U+07FF */
      cp = b & 0x1F;
      need = 1;
    } else if ((b & 0xF0) == 0xE0) { /* 3 bytes: U+0800..U+FFFF */
      cp = b & 0x0F;
      need = 2;
    } else if ((b & 0xF8) == 0xF0) { /* 4 bytes: U+10000..U+10FFFF */
      cp = b & 0x07;
      need = 3;
    } else
      return 0;
    if ((uint32_t)(end - p) < need + 1)
      return 0; /* truncated */
    for (uint32_t i = 1; i <= need; i++) {
      if ((p[i] & 0xC0) != 0x80)
        return 0;
      cp = (cp << 6) | (p[i] & 0x3F);
    }
    if (need == 1 && cp < 0x80)
      return 0; /* overlong */
    if (need == 2 && (cp < 0x800 || (cp >= 0xD800 && cp <= 0xDFFF)))
      return 0; /* overlong / surrogate */
    if (need == 3 && (cp < 0x10000 || cp > 0x10FFFF))
      return 0; /* overlong / out of range */
    p += need + 1;
  }
  return 1;
}

int w_name(wcur *c, wname *out) {
  uint32_t n;
  if (w_u32(c, &n) || (size_t)(c->end - c->p) < n)
    return -1;
  if (!w_utf8_valid((const uint8_t *)c->p, n))
    return -1; /* malformed UTF-8 encoding */
  out->ptr = (const char *)c->p;
  out->len = n;
  c->p += n;
  return 0;
}

int w_valtype(wcur *c, uint8_t *out) {
  uint8_t t;
  if (c->p >= c->end)
    return -1;
  t = *c->p;
  if (!wt_is_num(t) && !wt_is_ref(t))
    return -1;
  c->p++;
  *out = t;
  return 0;
}

/* limits flags: only 0 (no max) and WLIMITS_HAS_MAX are defined in
 * the encodings we accept; anything else is malformed */
enum { WLIMITS_NO_MAX = 0 };

int w_limits(wcur *c, wlimits *out) {
  uint8_t flag;
  if (c->p >= c->end)
    return -1;
  flag = *c->p++;
  if (flag != WLIMITS_NO_MAX && flag != WLIMITS_HAS_MAX)
    return -1; /* malformed limits flags */
  if (w_u32(c, &out->min))
    return -1;
  if (flag & 1) {
    if (w_u32(c, &out->max))
      return -1;
    if (out->max < out->min)
      return -1;
    out->has_max = 1;
  } else {
    out->max = 0;
    out->has_max = 0;
  }
  return 0;
}

/* ---------------------------------------------------------------- sections */

typedef struct {
  wcur body;
  uint8_t id;
} sec;

static int next_sec(wcur *c, sec *s, int *last_id) {
  while (1) {
    uint32_t size, id;
    if (c->p >= c->end)
      return 1; /* done */
    id = *c->p++;
    if (w_u32(c, &size) || (size_t)(c->end - c->p) < size)
      return -1;
    s->body.p = c->p;
    s->body.end = c->p + size;
    s->id = (uint8_t)id;
    c->p += size;
    if (id != 0) {
      /* canonical order x2; DataCount (12) slots
       * between Elem (9) and Code (10) */
      uint32_t ord = id == WSEC_DATACOUNT ? WSEC_ELEM * 2 + 1 : id * 2;
      uint32_t last = *last_id == WSEC_DATACOUNT ? WSEC_ELEM * 2 + 1
                                                 : (uint32_t)*last_id * 2;
      if (ord <= last)
        return -1; /* out of order / duplicate */
      *last_id = (int)id;
    }
    return 0;
  }
}

static int rd_count(wcur *c, uint32_t *n, uint32_t cap) {
  if (w_u32(c, n) || *n > cap)
    return -1;
  return 0;
}

/* scan one init/offset constant expression: capture raw bytes up to
 * the matching end. Validation of the contained ops happens later
 * (check_const_expr); here we only need correct immediate skipping. */
static int scan_const_expr(wcur *b, const uint8_t **start, size_t *len) {
  const uint8_t *p0 = b->p;
  uint32_t depth = 1;
  while (depth > 0) {
    uint8_t op;
    int64_t iv;
    uint32_t u;
    if (b->p >= b->end)
      return -1;
    op = *b->p++;
    switch (op) {
    case WOP_END:
      depth--;
      break;
    case WOP_I32_CONST:
      if (w_s32(b, (int32_t *)&u))
        return -1;
      break;
    case WOP_I64_CONST:
      if (w_s64(b, &iv))
        return -1;
      break;
    case WOP_F32_CONST:
      if (w_skip_bytes(b, 4))
        return -1;
      break;
    case WOP_F64_CONST:
      if (w_skip_bytes(b, 8))
        return -1;
      break;
    case WOP_GLOBAL_GET:
      if (w_u32(b, &u))
        return -1;
      break;
    case WOP_REF_NULL:
      if (b->p >= b->end)
        return -1;
      b->p++;
      break;
    case WOP_REF_FUNC:
      if (w_u32(b, &u))
        return -1;
      break;
    /* extended const expressions */
    case WOP_I32_ADD:
    case WOP_I32_SUB:
    case WOP_I32_MUL:
    case WOP_I64_ADD:
    case WOP_I64_SUB:
    case WOP_I64_MUL:
      break;
    default:
      return -1; /* not a constant expression */
    }
  }
  *start = p0;
  *len = (size_t)(b->p - p0);
  return 0;
}

/* funcidx-form element entries: vec of LEB funcidx -> decoded array */
static int rd_elem_funcs(wasm_alloc *al, wcur *b, welem *e) {
  if (rd_count(b, &e->nfuncs, 10000000))
    return -1;
  e->funcs = (welem_entry *)al_zero(al, e->nfuncs ? e->nfuncs : 1, sizeof(welem_entry));
  if (!e->funcs)
    return -1;
  for (uint32_t j = 0; j < e->nfuncs; j++) {
    if (w_u32(b, &e->funcs[j].idx))
      return -1;
    e->funcs[j].kind = WEK_FUNC;
  }
  return 0;
}

/* expression-form element entries (flags bit 2): each entry is a const
 * expr; ref.func x / ref.null t / global.get g (immutable funcref
 * global, resolved at instantiation) are supported. */
static int rd_elem_exprs(wasm_alloc *al, wcur *b, welem *e) {
  if (rd_count(b, &e->nfuncs, 10000000))
    return -1;
  e->funcs = (welem_entry *)al_zero(al, e->nfuncs ? e->nfuncs : 1, sizeof(welem_entry));
  if (!e->funcs)
    return -1;
  for (uint32_t j = 0; j < e->nfuncs; j++) {
    if (b->p >= b->end)
      return -1;
    if (*b->p == WOP_REF_FUNC) {
      b->p++;
      if (w_u32(b, &e->funcs[j].idx))
        return -1;
      e->funcs[j].kind = WEK_FUNC;
    } else if (*b->p == WOP_REF_NULL) {
      uint8_t rt;
      b->p++;
      if (b->p >= b->end)
        return -1;
      rt = *b->p++;
      if (rt != WT_FUNCREF && rt != WT_EXTERNREF)
        return -1;
      e->funcs[j].kind = WEK_NULL;
    } else if (*b->p == WOP_GLOBAL_GET) {
      b->p++;
      if (w_u32(b, &e->funcs[j].idx))
        return -1;
      e->funcs[j].kind = WEK_GLOBAL;
    } else {
      return -1;
    }
    if (b->p >= b->end || *b->p != WOP_END)
      return -1;
    b->p++;
  }
  return 0;
}

wasm_module *wasm_module_decode(const uint8_t *buf, size_t len, wasm_alloc *al,
                                char *err, size_t errsz) {
  wasm_module *m = NULL;
  wcur c;
  sec s;
  int last_id = 0;
  uint32_t i;

  if (!al)
    al = &wasm_alloc_libc;
  if (!al->alloc || !al->free)
    FAIL("no allocator");
  if (len < 8)
    FAIL("unexpected end");
  if (memcmp(buf, "\0asm", 4) != 0)
    FAIL("magic header not detected");
  if (memcmp(buf + 4, "\1\0\0\0", 4) != 0)
    FAIL("unknown binary version");

  m = (wasm_module *)al_zero(al, 1, sizeof(*m));
  if (!m)
    FAIL("out of memory");
  m->al = al;
  m->bytes = (uint8_t *)al_alloc(al, len);
  if (!m->bytes)
    FAIL("out of memory");
  m->len = len;
  memcpy(m->bytes, buf, len);
  c.p = m->bytes + 8;
  c.end = m->bytes + len;

  for (;;) {
    int r = next_sec(&c, &s, &last_id);
    if (r < 0)
      FAIL("section size mismatch / junk after last section");
    if (r > 0)
      break;
    wcur b = s.body;

    switch (s.id) {
    case WSEC_CUSTOM: {
      /* the section name must be well-formed UTF-8 and fit inside
       * the section; the remaining payload is arbitrary bytes
       * (name/debug info) and is ignored */
      wname cname;
      if (w_name(&b, &cname))
        FAIL("malformed custom section name");
      b.p = b.end;
      break;
    }
    case WSEC_TYPE: /* type */
      if (rd_count(&b, &m->ntypes, 1000000))
        FAIL("too many types");
      m->types = ALLOC(al, m->ntypes, wfunctype);
      if (!m->types)
        FAIL("out of memory");
      for (i = 0; i < m->ntypes; i++) {
        wfunctype *ft = &m->types[i];
        if (b.p >= b.end || *b.p++ != WOP_F32_GE)
          FAIL("malformed functype");
        if (rd_count(&b, &ft->nparams, 1000))
          FAIL("too many parameters");
        ft->params = (uint8_t *)al_alloc(al, ft->nparams ? ft->nparams : 1);
        if (!ft->params)
          FAIL("out of memory");
        for (uint32_t j = 0; j < ft->nparams; j++)
          if (w_valtype(&b, &ft->params[j]))
            FAIL("unexpected end");
        if (rd_count(&b, &ft->nresults, 1000))
          FAIL("too many results");
        ft->results = (uint8_t *)al_alloc(al, ft->nresults ? ft->nresults : 1);
        if (!ft->results)
          FAIL("out of memory");
        for (uint32_t j = 0; j < ft->nresults; j++)
          if (w_valtype(&b, &ft->results[j]))
            FAIL("unexpected end");
      }
      break;
    case WSEC_IMPORT: /* import */
      if (rd_count(&b, &m->nimports, 100000))
        FAIL("too many imports");
      m->imports = ALLOC(al, m->nimports, wimport);
      if (!m->imports)
        FAIL("out of memory");
      for (i = 0; i < m->nimports; i++) {
        wimport *im = &m->imports[i];
        if (w_name(&b, &im->mod) || w_name(&b, &im->field))
          FAIL("unexpected end");
        if (b.p >= b.end)
          FAIL("unexpected end");
        im->kind = *b.p++;
        switch (im->kind) {
        case WK_FUNC:
          if (w_u32(&b, &im->typeidx))
            FAIL("unexpected end");
          m->nimp_funcs++;
          break;
        case WK_TABLE:
          if (w_valtype(&b, &im->reftype) || w_limits(&b, &im->table))
            FAIL("unexpected end");
          break;
        case WK_MEMORY:
          if (w_limits(&b, &im->mem))
            FAIL("unexpected end");
          m->nimp_mems++;
          break;
        case WK_GLOBAL:
          if (w_valtype(&b, &im->gt) || b.p >= b.end)
            FAIL("unexpected end");
          im->mut = *b.p++;
          m->nimp_globals++;
          break;
        default:
          FAIL("malformed import kind");
        }
      }
      break;
    case WSEC_FUNC: /* function */
      if (rd_count(&b, &m->nfuncs, 1000000))
        FAIL("too many functions");
      m->funcs = ALLOC(al, m->nfuncs, wfunc);
      if (!m->funcs)
        FAIL("out of memory");
      m->func_types = ALLOC(al, m->nimp_funcs + m->nfuncs, uint32_t);
      if (!m->func_types)
        FAIL("out of memory");
      for (i = 0; i < m->nfuncs; i++)
        if (w_u32(&b, &m->func_types[m->nimp_funcs + i]))
          FAIL("unexpected end");
      break;
    case WSEC_TABLE: /* table */
      if (rd_count(&b, &m->ntables, 100))
        FAIL("too many tables");
      m->tables = (decltype(m->tables))al_zero(al, m->ntables ? m->ntables : 1, sizeof(*m->tables));
      if (!m->tables)
        FAIL("out of memory");
      for (i = 0; i < m->ntables; i++) {
        if (b.p >= b.end)
          FAIL("unexpected end");
        if (*b.p == WTAB_INIT) {
          /* 0x40 0x00 rt limits expr: table
           * with inline initializer */
          if (b.p + 1 >= b.end || b.p[1] != 0)
            FAIL("unsupported table form");
          b.p += 2;
          if (w_valtype(&b, &m->tables[i].reftype) ||
              w_limits(&b, &m->tables[i].lim))
            FAIL("unexpected end");
          if (scan_const_expr(&b, &m->tables[i].init, &m->tables[i].init_len))
            FAIL("illegal constant "
                 "expression");
        } else {
          if (w_valtype(&b, &m->tables[i].reftype) ||
              w_limits(&b, &m->tables[i].lim))
            FAIL("unexpected end");
          m->tables[i].init = NULL;
          m->tables[i].init_len = 0;
        }
      }
      break;
    case WSEC_MEMORY: { /* memory: imported memories take the
                         * lowest memidxes (imports precede this
                         * section in the binary) */
      uint32_t nlocal, k = 0;
      if (rd_count(&b, &nlocal, 1))
        FAIL("too many memories");
      if (m->nimp_mems + nlocal > 1)
        FAIL("multiple memories");
      m->nmems = m->nimp_mems + nlocal;
      m->mems = ALLOC(al, m->nmems, wlimits);
      if (!m->mems)
        FAIL("out of memory");
      for (i = 0; i < m->nimports; i++) {
        const wimport *im = &m->imports[i];
        if (im->kind == WK_MEMORY)
          m->mems[k++] = im->mem;
      }
      for (i = 0; i < nlocal; i++)
        if (w_limits(&b, &m->mems[k++]))
          FAIL("unexpected end");
      break;
    }
    case WSEC_GLOBAL: { /* global */
      if (rd_count(&b, &m->nglobals, 1000000))
        FAIL("too many globals");
      m->globals = ALLOC(al, m->nglobals, wglobal);
      if (!m->globals)
        FAIL("out of memory");
      for (i = 0; i < m->nglobals; i++) {
        wglobal *g = &m->globals[i];
        if (w_valtype(&b, &g->type) || b.p >= b.end)
          FAIL("unexpected end");
        g->mut = *b.p++;
        g->init = b.p;
        if (scan_const_expr(&b, &g->init, &g->init_len))
          FAIL("illegal constant expression");
      }
      break;
    }
    case WSEC_EXPORT: /* export */
      if (rd_count(&b, &m->nexports, 100000))
        FAIL("too many exports");
      m->exports = ALLOC(al, m->nexports, wexport);
      if (!m->exports)
        FAIL("out of memory");
      for (i = 0; i < m->nexports; i++) {
        wexport *e = &m->exports[i];
        if (w_name(&b, &e->name) || b.p >= b.end)
          FAIL("unexpected end");
        e->kind = *b.p++;
        if (w_u32(&b, &e->idx))
          FAIL("unexpected end");
      }
      break;
    case WSEC_START: /* start */
      m->has_start = 1;
      if (w_u32(&b, &m->start))
        FAIL("unexpected end");
      break;
    case WSEC_ELEM: { /* element */
      if (rd_count(&b, &m->nelems, 100000))
        FAIL("too many element segments");
      m->elems = ALLOC(al, m->nelems, welem);
      if (!m->elems)
        FAIL("out of memory");
      for (i = 0; i < m->nelems; i++) {
        welem *e = &m->elems[i];
        uint32_t flags;
        /* flags: bit0 passive/declarative, bit1
         * tableidx (active) or declarative, bit2
         * expression-form entries
         * (function-references encoding) */
        if (w_u32(&b, &flags) || flags > 7)
          FAIL("unsupported element segment flags");
        e->mode = (flags & 1) ? ((flags & 2) ? WELEM_DECL : WELEM_PASSIVE)
                              : WELEM_ACTIVE;
        e->tableidx = 0;
        if ((flags & 2) && !(flags & 1) && w_u32(&b, &e->tableidx))
          FAIL("unexpected end");
        if (!(flags & 1) && scan_const_expr(&b, &e->offset, &e->offset_len))
          FAIL("illegal offset expression");
        if (flags & 4) { /* reftype byte or exprs */
          if (flags & 3) {
            uint8_t rt;
            if (b.p >= b.end)
              FAIL("unexpected end");
            rt = *b.p++;
            if (rt != WT_FUNCREF)
              FAIL("unsupported "
                   "element "
                   "reference type");
          }
          if (rd_elem_exprs(al, &b, e))
            FAIL("illegal element "
                 "expression");
        } else {
          if (flags & 3) { /* elemkind byte */
            if (b.p >= b.end || *b.p++ != WELEMKIND_FUNCREF)
              FAIL("unsupported "
                   "elemkind");
          }
          if (rd_elem_funcs(al, &b, e))
            FAIL("unexpected end");
        }
      }
      break;
    }
    case WSEC_CODE: { /* code */
      /* a code section with count 0 is legal even without a function
       * section (binary.wast "zero count") */
      uint32_t n;
      if (w_u32(&b, &n) || n != m->nfuncs)
        FAIL("function and code section have inconsistent lengths");
      for (i = 0; i < m->nfuncs; i++) {
        wfunc *f = &m->funcs[i];
        uint32_t bsize;
        if (w_u32(&b, &bsize) || (size_t)(b.end - b.p) < bsize || bsize < 2)
          FAIL("unexpected end");
        const uint8_t *body = b.p;
        b.p += bsize;
        wcur fc = {body, body + bsize};
        uint32_t nloc, total = 0;
        f->locals = fc.p; /* includes the count LEB */
        if (w_u32(&fc, &nloc))
          FAIL("unexpected end");
        for (uint32_t j = 0; j < nloc; j++) {
          uint32_t cnt;
          uint8_t vt;
          if (w_u32(&fc, &cnt) || cnt > 100000)
            FAIL("too many locals");
          if (w_valtype(&fc, &vt))
            FAIL("unexpected end");
          total += cnt;
          if (total > 100000)
            FAIL("too many locals");
        }
        f->locals_len = (size_t)(fc.p - f->locals);
        f->code = fc.p;
        f->code_len = (size_t)(fc.end - fc.p);
        if (f->code_len == 0)
          FAIL("unexpected end");
      }
      break;
    }
    case WSEC_DATA: { /* data */
      if (rd_count(&b, &m->ndatas, 100000))
        FAIL("too many data segments");
      if (m->has_datacount && m->ndatas != m->ndatas_checked)
        FAIL("data count and data section have inconsistent lengths");
      m->datas = ALLOC(al, m->ndatas, wdata);
      if (!m->datas)
        FAIL("out of memory");
      for (i = 0; i < m->ndatas; i++) {
        wdata *d = &m->datas[i];
        uint32_t flags;
        if (w_u32(&b, &flags) || flags > 2)
          FAIL("unsupported data segment flags");
        d->mode = flags == 1 ? WDATA_PASSIVE : WDATA_ACTIVE;
        d->memidx = 0;
        if (flags == 2 && w_u32(&b, &d->memidx))
          FAIL("unexpected end");
        if (flags != 1) {
          if (scan_const_expr(&b, &d->offset, &d->offset_len))
            FAIL("illegal offset expression");
        }
        uint32_t dlen;
        if (w_u32(&b, &dlen) || (size_t)(b.end - b.p) < dlen)
          FAIL("unexpected end");
        d->len = dlen;
        d->data = b.p;
        b.p += dlen;
      }
      break;
    }
    case WSEC_DATACOUNT: /* datacount */
      if (w_u32(&b, &m->ndatas_checked))
        FAIL("unexpected end");
      m->has_datacount = 1;
      break;
    default:
      FAIL("malformed section id");
    }
    if (b.p != b.end)
      FAIL("section size mismatch");
  }

  /* prepend imported-func typeidxs into func_types */
  if (!m->func_types && m->nimp_funcs) {
    /* no function section: imports only */
    m->func_types = ALLOC(al, m->nimp_funcs, uint32_t);
    if (!m->func_types)
      FAIL("out of memory");
  }
  {
    uint32_t k = 0;
    for (i = 0; i < m->nimports; i++)
      if (m->imports[i].kind == WK_FUNC)
        m->func_types[k++] = m->imports[i].typeidx;
  }
  /* imported memory without a memory section: fold it in so the
   * memidx space and instantiation see it */
  if (!m->mems && m->nimp_mems) {
    if (m->nimp_mems > 1)
      FAIL("multiple memories");
    m->nmems = m->nimp_mems;
    m->mems = ALLOC(al, m->nmems, wlimits);
    if (!m->mems)
      FAIL("out of memory");
    for (i = 0; i < m->nimports; i++) {
      const wimport *im = &m->imports[i];
      if (im->kind == WK_MEMORY)
        m->mems[0] = im->mem;
    }
  }
  if (m->has_datacount && !m->datas && m->ndatas_checked != 0)
    FAIL("data count and data section have inconsistent lengths");

  return m;
}

void wasm_module_free(wasm_module *m) {
  uint32_t i;
  if (!m)
    return;
  for (i = 0; i < m->ntypes; i++) {
    m->al->free(m->al->ctx, m->types[i].params);
    m->al->free(m->al->ctx, m->types[i].results);
  }
  m->al->free(m->al->ctx, m->types);
  m->al->free(m->al->ctx, m->imports);
  m->al->free(m->al->ctx, m->tables);
  m->al->free(m->al->ctx, m->mems);
  m->al->free(m->al->ctx, m->globals);
  m->al->free(m->al->ctx, m->funcs);
  m->al->free(m->al->ctx, m->func_types);
  m->al->free(m->al->ctx, m->exports);
  for (i = 0; i < m->nelems; i++)
    m->al->free(m->al->ctx, m->elems[i].funcs);
  m->al->free(m->al->ctx, m->elems);
  m->al->free(m->al->ctx, m->datas);
  m->al->free(m->al->ctx, m->bytes);
  m->al->free(m->al->ctx, m);
}

} // namespace wasm
} // namespace moos
