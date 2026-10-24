/* Kernel memory: free-page allocator + buddy arena. */
#ifndef MM_H
#define MM_H

#include <stddef.h>
#include <stdint.h>

/* register a physical range the page allocator must never hand out
 * (e.g. the boot dtb); call before mm_page_init */
void mm_add_reserved(uintptr_t start, size_t len);

/* build the free-page list from RAM above the kernel image */
void mm_page_init(uintptr_t ram_base, size_t ram_size);

/* 4 KiB page alloc/free; NULL when out */
void *mm_page_alloc(void);
void mm_page_free(void *page);

/* n physically contiguous pages, or NULL */
void *mm_pages_alloc_contig(size_t n);

unsigned long mm_free_pages(void);

/* pow-2 aligned allocation from the kernel arena (buddy), locked */
void *mm_alloc(size_t size, size_t align);
void mm_free(void *p);

#endif /* MM_H */
