/* Minimal flattened device tree (dtb) parser: in-place, static pools. */
#ifndef DTB_H
#define DTB_H

#include <stddef.h>
#include <stdint.h>
namespace moos {

struct dtb_prop {
  const char *name;
  const uint32_t *val;
  uint32_t len;
  struct dtb_prop *next;
};

struct dtb_node {
  const char *name;
  struct dtb_prop *props;
  struct dtb_node *child, *sibling;
};

/* Parse blob in place; nodes/props land in static pools. NULL on error. */
const struct dtb_node *dtb_parse(const void *fdt);
const struct dtb_node *dtb_root(void);
size_t dtb_blob_size(const void *fdt); /* total blob size, 0 if invalid */
const struct dtb_prop *dtb_get_prop(const struct dtb_node *n, const char *name);
const struct dtb_node *dtb_get_child(const struct dtb_node *n,
                                     const char *name);
const struct dtb_node *dtb_find_compatible(const struct dtb_node *root,
                                           const char *compat);
unsigned dtb_count_compatible(const struct dtb_node *root, const char *compat);
void dtb_for_each_compatible(const struct dtb_node *root, const char *compat,
                             void (*fn)(const struct dtb_node *n, void *arg),
                             void *arg);
uint32_t dtb_prop_u32(const struct dtb_prop *p, unsigned idx);
uint64_t dtb_prop_u64(const struct dtb_prop *p, unsigned idx);
/* /chosen/bootargs string (QEMU -append lands here on arm/riscv), NULL if absent */
const char *dtb_bootargs(void);

} /* namespace moos */

#endif /* DTB_H */
