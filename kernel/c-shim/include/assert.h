/* moosk c-shim: assert.h — asserts are always on and panic loudly */
#ifndef MOOSK_CMOOSK_CSHIM_ASSERT_H
#define MOOSK_CMOOSK_CSHIM_ASSERT_H
#ifdef __cplusplus
extern "C" {
#endif
void abort(void) __attribute__((noreturn));
void moos_cshim_assert_fail(const char *expr, const char *file, int line)
    __attribute__((noreturn));
#define assert(x)                                                              \
  do {                                                                         \
    if (!(x))                                                                  \
      moos_cshim_assert_fail(#x, __FILE__, __LINE__);                          \
  } while (0)
#ifdef __cplusplus
}
#endif
#endif
