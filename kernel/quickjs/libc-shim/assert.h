#ifdef __cplusplus
extern "C" {
#endif
#pragma once
void abort(void) __attribute__((noreturn));
#define assert(x) ((void)((x) ? 0 : (abort(), 0)))
#ifdef __cplusplus
}
#endif
