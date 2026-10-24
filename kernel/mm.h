/* Bump allocator over a static pool. */
#ifndef MM_H
#define MM_H

#include <stddef.h>

void *mm_alloc(size_t size, size_t align);
void mm_reset(void);

#endif /* MM_H */
