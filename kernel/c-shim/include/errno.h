/* moosk c-shim: errno.h */
#ifndef MOOSK_CMOOSK_CSHIM_ERRNO_H
#define MOOSK_CMOOSK_CSHIM_ERRNO_H
#ifdef __cplusplus
extern "C" {
#endif
extern int errno;
#define EPERM 1
#define ENOENT 2
#define EINTR 4
#define EIO 5
#define ENXIO 6
#define EBADF 9
#define ECHILD 10
#define EAGAIN 11
#define ENOMEM 12
#define EACCES 13
#define EEXIST 17
#define ENODEV 19
#define ENOTDIR 20
#define EINVAL 22
#define ENOSPC 28
#define ESPIPE 29
#define EROFS 30
#define EPIPE 32
#define EDOM 33
#define ERANGE 34
#define ENOSYS 38
#define ETIMEDOUT 110
#define ECONNREFUSED 111
#define EINPROGRESS 115
#ifdef __cplusplus
}
#endif
#endif
