#include <stdbool.h>
#include <stdint.h>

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

/* Pools big enough for QEMU virt blobs with room to spare. */
#define MAX_NODES 128
#define MAX_PROPS 640
#define MAX_DEPTH 16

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

static struct dtb_node *node_new(const char *name) {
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

  strings = (const char *)fdt + rd32(&h->off_strings);
  const uint32_t *p =
      (const uint32_t *)((const char *)fdt + rd32(&h->off_struct));

  struct dtb_node *stack[MAX_DEPTH];
  unsigned depth = 0;

  for (;;) {
    uint32_t tok = rd32(p++);
    switch (tok) {
    case FDT_BEGIN_NODE: {
      const char *name = (const char *)p;
      unsigned long len = strlen(name) + 1;
      p = (const uint32_t *)((const char *)p + ((len + 3) & ~3UL));
      if (depth >= MAX_DEPTH)
        return NULL;
      struct dtb_node *n = node_new(name);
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
      uint32_t len = rd32(p++);
      uint32_t nameoff = rd32(p++);
      if (!depth || n_props >= MAX_PROPS)
        return NULL;
      struct dtb_prop *pr = &props[n_props++];
      pr->name = strings + nameoff;
      pr->val = p;
      pr->len = len;
      node_add_prop(stack[depth - 1], pr);
      p = (const uint32_t *)((const char *)p + ((len + 3) & ~3UL));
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
  const struct fdt_header *h = (const struct fdt_header *)fdt;
  if (rd32(&h->magic) != FDT_MAGIC)
    return 0;
  return rd32(&h->totalsize);
}

const struct dtb_prop *dtb_get_prop(const struct dtb_node *n,
                                    const char *name) {
  if (!n)
    return NULL;
  for (const struct dtb_prop *p = n->props; p; p = p->next)
    if (!strcmp(p->name, name))
      return p;
  return NULL;
}

const struct dtb_node *dtb_get_child(const struct dtb_node *n,
                                     const char *name) {
  if (!n)
    return NULL;
  for (const struct dtb_node *c = n->child; c; c = c->sibling)
    if (!name || !strcmp(c->name, name))
      return c;
  return NULL;
}

static bool compat_match(const struct dtb_prop *p, const char *compat) {
  const char *s = (const char *)p->val;
  const char *end = s + p->len;
  while (s < end) {
    if (!strcmp(s, compat))
      return true;
    s += strlen(s) + 1;
  }
  return false;
}

const struct dtb_node *dtb_find_compatible(const struct dtb_node *root,
                                           const char *compat) {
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

unsigned dtb_count_compatible(const struct dtb_node *root, const char *compat) {
  unsigned n = 0;
  const struct dtb_prop *p = dtb_get_prop(root, "compatible");
  if (p && compat_match(p, compat))
    n++;
  for (const struct dtb_node *c = root ? root->child : NULL; c; c = c->sibling)
    n += dtb_count_compatible(c, compat);
  return n;
}

void dtb_for_each_compatible(const struct dtb_node *root, const char *compat,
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
} /* namespace moos */
