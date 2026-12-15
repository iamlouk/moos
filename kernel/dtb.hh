/* Minimal flattened device tree (dtb) parser: in-place, static pools. */
#ifndef DTB_H
#define DTB_H

#include <stddef.h>
#include <stdint.h>

#include "moosk.hh"

namespace moos {

/* Names are views INTO the blob (the fdt stores them NUL-terminated, so
 * the length is the distance to the NUL): parsing never copies or
 * allocates a string. */
struct dtb_prop {
  moosk::strref name;
  const uint32_t *val;
  uint32_t len;
  struct dtb_prop *next;
};

struct dtb_node {
  moosk::strref name;
  struct dtb_prop *props;
  struct dtb_node *child, *sibling;
};

/* Parse blob in place; nodes/props land in static pools. NULL on error. */
const struct dtb_node *dtb_parse(const void *fdt);
const struct dtb_node *dtb_root(void);
size_t dtb_blob_size(const void *fdt); /* total blob size, 0 if invalid */
const struct dtb_prop *dtb_get_prop(const struct dtb_node *n,
                                    moosk::strref name);
const struct dtb_node *dtb_get_child(const struct dtb_node *n,
                                     moosk::strref name);
const struct dtb_node *dtb_find_compatible(const struct dtb_node *root,
                                           moosk::strref compat);
unsigned dtb_count_compatible(const struct dtb_node *root,
                              moosk::strref compat);
void dtb_for_each_compatible(const struct dtb_node *root, moosk::strref compat,
                             void (*fn)(const struct dtb_node *n, void *arg),
                             void *arg);
uint32_t dtb_prop_u32(const struct dtb_prop *p, unsigned idx);
uint64_t dtb_prop_u64(const struct dtb_prop *p, unsigned idx);
/* a string-valued property (compatible, model, bootargs, ...) as a view
 * into the blob, cut at the first NUL; empty when p is NULL or has no NUL */
moosk::strref dtb_prop_str(const struct dtb_prop *p);
/* /chosen/bootargs (QEMU -append lands here on arm/riscv), empty if absent */
moosk::strref dtb_bootargs(void);
/* /chosen/moos,ci-wasm: CI auto-run wasm path (guest VFS path), empty if
 * absent */
moosk::strref dtb_ci_wasm(void);

} /* namespace moos */

#endif /* DTB_H */
