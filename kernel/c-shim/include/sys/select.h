/* moosk c-shim: sys/select.h */
#ifndef MOOSK_CSHIM_SYS_SELECT_H
#define MOOSK_CSHIM_SYS_SELECT_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
#include <sys/time.h>
#define FD_SETSIZE 1024
typedef struct {
  unsigned long fds_bits[FD_SETSIZE / (8 * sizeof(unsigned long))];
} fd_set;
#define FD_ZERO(s)                                                             \
  do {                                                                         \
    unsigned _i;                                                               \
    for (_i = 0; _i < FD_SETSIZE / (8 * sizeof(unsigned long)); _i++)          \
      (s)->fds_bits[_i] = 0;                                                   \
  } while (0)
#define FD_SET(fd, s)                                                          \
  ((s)->fds_bits[(fd) / (8 * sizeof(unsigned long))] |=                        \
   (1UL << ((fd) % (8 * sizeof(unsigned long)))))
#define FD_CLR(fd, s)                                                          \
  ((s)->fds_bits[(fd) / (8 * sizeof(unsigned long))] &=                        \
   ~(1UL << ((fd) % (8 * sizeof(unsigned long)))))
#define FD_ISSET(fd, s)                                                        \
  (((s)->fds_bits[(fd) / (8 * sizeof(unsigned long))] >>                       \
    ((fd) % (8 * sizeof(unsigned long)))) &                                    \
   1UL)
int select(int nfds, fd_set *readfds, fd_set *writefds, fd_set *exceptfds,
           struct timeval *timeout);
#ifdef __cplusplus
}
#endif
#endif
