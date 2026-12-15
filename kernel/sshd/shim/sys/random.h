/* moosk sshd shim: sys/random.h */
#ifndef SHIM_SYS_RANDOM_H
#define SHIM_SYS_RANDOM_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
#define GRND_NONBLOCK 1
ssize_t getrandom(void *buf, size_t buflen, unsigned int flags);
#ifdef __cplusplus
}
#endif
#endif
