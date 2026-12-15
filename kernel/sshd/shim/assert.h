/* moosk sshd shim: assert.h */
#ifndef SHIM_ASSERT_H
#define SHIM_ASSERT_H
#ifdef __cplusplus
extern "C" {
#endif
void shim_assert_fail(const char *expr, const char *file, int line);
#define assert(x)                                                              \
  do {                                                                         \
    if (!(x))                                                                  \
      shim_assert_fail(#x, __FILE__, __LINE__);                                \
  } while (0)
#define NDEBUG_UNUSED 0
#ifdef __cplusplus
}
#endif
#endif
