/* moosk c-shim: sys/uio.h */
#ifndef MOOSK_CSHIM_SYS_UIO_H
#define MOOSK_CSHIM_SYS_UIO_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
#define UIO_MAXIOV 1024
struct iovec {
  void *iov_base;
  size_t iov_len;
};
ssize_t readv(int fd, const struct iovec *iov, int iovcnt);
ssize_t writev(int fd, const struct iovec *iov, int iovcnt);
#ifdef __cplusplus
}
#endif
#endif
