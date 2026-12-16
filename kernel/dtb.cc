#include <stdbool.h>
#include <stdint.h>

#include "config.hh"
#include "dtb.hh"
#include "printk.hh"
#include "util.hh"
namespace moos {

#define FDT_MAGIC 0xd00dfeedu
#define FDT_BEGIN_NODE 1
#define FDT_END_NODE 2
#define FDT_PROP 3
#define FDT_NOP 4
#define FDT_END 9

/* Pools big enough for QEMU virt blobs with room to spare (limits.dtb). */
#define MAX_NODES cfg::dtb_max_nodes
#define MAX_PROPS cfg::dtb_max_props
#define MAX_DEPTH cfg::dtb_max_depth

struct fdt_header {
  uint32_t magic, totalsize, off_struct, off_strings, off_mem_rsv, version;
  uint32_t last_comp, boot_cpuid, size_strings, size_struct;
};

static struct dtb_node nodes[MAX_NODES];
static struct dtb_prop props[MAX_PROPS];
static unsigned n_nodes, n_props;
static const char *strings;
static struct dtb_node *root_node;

static uint32_t rd32(const void *p) {
  const uint8_t *b = (const uint8_t *)p;
  return ((uint32_t)b[0] << 24) | ((uint32_t)b[1] << 16) |
         ((uint32_t)b[2] << 8) | (uint32_t)b[3];
}

/* NUL-terminated within [s, end)? Returns the NUL position, else NULL. */
static const char *bounded_nul(const char *s, const char *end) {
  while (s < end && *s)
    s++;
  return s < end ? s : NULL;
}

static struct dtb_node *node_new(moosk::strref name) {
  if (n_nodes >= MAX_NODES)
    return NULL;
  struct dtb_node *n = &nodes[n_nodes++];
  n->name = name;
  n->props = NULL;
  n->child = n->sibling = NULL;
  return n;
}

static void node_add_child(struct dtb_node *parent, struct dtb_node *c) {
  if (!parent->child) {
    parent->child = c;
    return;
  }
  struct dtb_node *it = parent->child;
  while (it->sibling)
    it = it->sibling;
  it->sibling = c;
}

static void node_add_prop(struct dtb_node *n, struct dtb_prop *p) {
  p->next = NULL;
  if (!n->props) {
    n->props = p;
    return;
  }
  struct dtb_prop *it = n->props;
  while (it->next)
    it = it->next;
  it->next = p;
}

const struct dtb_node *dtb_parse(const void *fdt) {
  if (!fdt)
    return NULL;

  const struct fdt_header *h = (const struct fdt_header *)fdt;
  if (rd32(&h->magic) != FDT_MAGIC)
    return NULL;

  /* Every header offset/block must fit inside the declared blob. */
  uint32_t totalsize = rd32(&h->totalsize);
  uint32_t off_struct = rd32(&h->off_struct);
  uint32_t size_struct = rd32(&h->size_struct);
  uint32_t off_strings = rd32(&h->off_strings);
  uint32_t size_strings = rd32(&h->size_strings);
  uint32_t off_mem_rsv = rd32(&h->off_mem_rsv);
  if (totalsize < sizeof(struct fdt_header) ||
      off_struct < sizeof(struct fdt_header) ||
      size_struct > totalsize - off_struct || off_strings >= totalsize ||
      size_strings > totalsize - off_strings || off_mem_rsv > totalsize)
    return NULL;

  n_nodes = n_props = 0;
  root_node = NULL;
  strings = (const char *)fdt + off_strings;
  const char *str_end = strings + size_strings;
  const uint8_t *p = (const uint8_t *)fdt + off_struct;
  const uint8_t *end = (const uint8_t *)fdt + totalsize;

  struct dtb_node *stack[MAX_DEPTH];
  unsigned depth = 0;

  for (;;) {
    if ((size_t)(end - p) < 4)
      return NULL;
    uint32_t tok = rd32(p);
    p += 4;
    switch (tok) {
    case FDT_BEGIN_NODE: {
      const char *name = (const char *)p;
      const char *nul = bounded_nul(name, (const char *)end);
      if (!nul)
        return NULL;
      uint64_t adv = ((uint64_t)(nul - name) + 1 + 3) & ~3ULL;
      if (adv > (uint64_t)(end - p))
        return NULL;
      p += adv;
      if (depth >= MAX_DEPTH)
        return NULL;
      struct dtb_node *n =
          node_new(moosk::strref(name, (unsigned)(nul - name)));
      if (!n)
        return NULL;
      if (depth == 0)
        root_node = n;
      else
        node_add_child(stack[depth - 1], n);
      stack[depth++] = n;
      break;
    }
    case FDT_END_NODE:
      if (depth)
        depth--;
      break;
    case FDT_PROP: {
      if ((size_t)(end - p) < 8)
        return NULL;
      uint32_t len = rd32(p);
      uint32_t nameoff = rd32(p + 4);
      p += 8;
      if (!depth || n_props >= MAX_PROPS)
        return NULL;
      const char *pname = strings + nameoff;
      const char *pnul =
          nameoff < size_strings ? bounded_nul(pname, str_end) : NULL;
      if (!pnul)
        return NULL;
      uint64_t adv = ((uint64_t)len + 3) & ~3ULL;
      if (adv > (uint64_t)(end - p))
        return NULL;
      struct dtb_prop *pr = &props[n_props++];
      pr->name = moosk::strref(pname, (unsigned)(pnul - pname));
      pr->val = (const uint32_t *)p;
      pr->len = len;
      node_add_prop(stack[depth - 1], pr);
      p += adv;
      break;
    }
    case FDT_NOP:
      break;
    case FDT_END:
      return depth ? NULL : root_node;
    default:
      return NULL;
    }
  }
}

const struct dtb_node *dtb_root(void) { return root_node; }

size_t dtb_blob_size(const void *fdt) {
  if (!fdt)
    return 0;
  const struct fdt_header *h = (const struct fdt_header *)fdt;
  if (rd32(&h->magic) != FDT_MAGIC)
    return 0;
  return rd32(&h->totalsize);
}

const struct dtb_prop *dtb_get_prop(const struct dtb_node *n,
                                    moosk::strref name) {
  if (!n)
    return NULL;
  for (const struct dtb_prop *p = n->props; p; p = p->next)
    if (p->name == name)
      return p;
  return NULL;
}

const struct dtb_node *dtb_get_child(const struct dtb_node *n,
                                     moosk::strref name) {
  if (!n)
    return NULL;
  for (const struct dtb_node *c = n->child; c; c = c->sibling)
    if (name.empty() || c->name == name)
      return c;
  return NULL;
}

/* `compatible` is a list of NUL-separated strings packed into one prop */
static bool compat_match(const struct dtb_prop *p, moosk::strref compat) {
  const char *s = (const char *)p->val;
  const char *end = s + p->len;
  while (s < end) {
    const char *nul = bounded_nul(s, end);
    if (!nul)
      return false;
    if (moosk::strref(s, (unsigned)(nul - s)) == compat)
      return true;
    s = nul + 1;
  }
  return false;
}

const struct dtb_node *dtb_find_compatible(const struct dtb_node *root,
                                           moosk::strref compat) {
  const struct dtb_prop *p = dtb_get_prop(root, "compatible");
  if (p && compat_match(p, compat))
    return root;
  for (const struct dtb_node *c = root ? root->child : NULL; c;
       c = c->sibling) {
    const struct dtb_node *r = dtb_find_compatible(c, compat);
    if (r)
      return r;
  }
  return NULL;
}

unsigned dtb_count_compatible(const struct dtb_node *root,
                              moosk::strref compat) {
  unsigned n = 0;
  const struct dtb_prop *p = dtb_get_prop(root, "compatible");
  if (p && compat_match(p, compat))
    n++;
  for (const struct dtb_node *c = root ? root->child : NULL; c; c = c->sibling)
    n += dtb_count_compatible(c, compat);
  return n;
}

void dtb_for_each_compatible(const struct dtb_node *root, moosk::strref compat,
                             void (*fn)(const struct dtb_node *n, void *arg),
                             void *arg) {
  const struct dtb_prop *p = dtb_get_prop(root, "compatible");
  if (p && compat_match(p, compat))
    fn(root, arg);
  for (const struct dtb_node *c = root ? root->child : NULL; c; c = c->sibling)
    dtb_for_each_compatible(c, compat, fn, arg);
}

uint32_t dtb_prop_u32(const struct dtb_prop *p, unsigned idx) {
  if (!p || idx >= p->len / 4)
    return 0;
  return rd32(&p->val[idx]);
}

uint64_t dtb_prop_u64(const struct dtb_prop *p, unsigned idx) {
  return ((uint64_t)dtb_prop_u32(p, idx * 2) << 32) |
         dtb_prop_u32(p, idx * 2 + 1);
}

moosk::strref dtb_prop_str(const struct dtb_prop *p) {
  if (!p || !p->len)
    return moosk::strref();
  const char *s = (const char *)p->val;
  const char *nul = bounded_nul(s, s + p->len);
  return moosk::strref(s, (unsigned)((nul ? nul : s + p->len) - s));
}

moosk::strref dtb_bootargs(void) {
  const struct dtb_node *chosen = dtb_get_child(root_node, "chosen");
  return dtb_prop_str(chosen ? dtb_get_prop(chosen, "bootargs") : NULL);
}

moosk::strref dtb_ci_wasm(void) {
  const struct dtb_node *chosen = dtb_get_child(root_node, "chosen");
  return dtb_prop_str(chosen ? dtb_get_prop(chosen, "moosk,ci-wasm") : NULL);
}
} /* namespace moos */
