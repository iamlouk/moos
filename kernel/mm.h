/* Kernel memory: free-page allocator + buddy arena. */
#ifndef MM_H
#define MM_H

#include <stddef.h>
#include <stdint.h>

#include "moosk/moosk.h"
#include "moosk/attrs.h"
#ifdef __cplusplus
namespace moos {

/* register a physical range the page allocator must never hand out
 * (e.g. the boot dtb); call before mm_page_init */
void mm_add_reserved(uintptr_t start, size_t len);

/* build the free-page list from RAM above the kernel image */
void mm_page_init(uintptr_t ram_base, size_t ram_size);

/* arch-page alloc/free (hal::page_size); NULL when out */
void *mm_page_alloc(void) MOOSK_MALLOC;
void mm_page_free(void *page) MOOSK_TAKES(1);

/* n physically contiguous pages, or NULL */
void *mm_pages_alloc_contig(size_t n) MOOSK_MALLOC;

unsigned long mm_free_pages(void);

/* pow-2 aligned allocation from the kernel arena (buddy), locked */
void *mm_alloc(size_t size, size_t align) MOOSK_MALLOC;
void mm_free(void *p) MOOSK_TAKES(1);

/* ---- shared page-permission layer ----
 * Arch-agnostic prot flags passed to aspace_map(); the arch
 * backends translate them to PTE bits. Combine MMU_PROT_R with any of
 * W/X; USER selects EL0/U-mode access. W^X callers: text is R|X,
 * data/stack/heap are R|W — never W|X. */
#define MMU_PROT_R 0x1u    /* readable */
#define MMU_PROT_W 0x2u    /* writable */
#define MMU_PROT_X 0x4u    /* executable */
#define MMU_PROT_USER 0x8u /* user mode may access */

/* common validation; returns MOOSK_OK or MOOSK_EINVAL */
static inline int mmu_prot_valid(unsigned prot) {
  if (!(prot & MMU_PROT_R))
    return MOOSK_EINVAL;
  if ((prot & MMU_PROT_W) && (prot & MMU_PROT_X))
    return MOOSK_EINVAL; /* no W^X pages */
  return MOOSK_OK;
}
} /* namespace moos */
#endif

#endif /* MM_H */
