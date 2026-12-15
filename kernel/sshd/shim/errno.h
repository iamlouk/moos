/* moosk sshd shim: errno.h */
#ifndef SHIM_ERRNO_H
#define SHIM_ERRNO_H
#ifdef __cplusplus
extern "C" {
#endif
extern int errno;
#define EPERM 1
#define ENOENT 2
#define EIO 5
#define ENXIO 6
#define EBADF 9
#define EAGAIN 11
#define ENOMEM 12
#define EACCES 13
#define EEXIST 17
#define ENOTDIR 20
#define EINVAL 22
#define ENOSPC 28
#define EPIPE 32
#define ENOSYS 38
#define ECONNREFUSED 111
#define EINPROGRESS 115
#define EINTR 4
#define ENODEV 19
#define ERANGE 34
#define ECHILD 10
#define EROFS 30
#ifdef __cplusplus
}
#endif
#endif
