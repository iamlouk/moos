/* Kernel memory allocation. */
#ifndef MM_H
#define MM_H

#include <stddef.h>

/* pow-2 aligned allocation from the kernel arena (buddy) */
void *mm_alloc(size_t size, size_t align);

#endif /* MM_H */
