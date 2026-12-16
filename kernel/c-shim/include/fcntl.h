/* moosk c-shim: fcntl.h */
#ifndef MOOSK_CSHIM_FCNTL_H
#define MOOSK_CSHIM_FCNTL_H
#ifdef __cplusplus
extern "C" {
#endif
#define O_RDONLY 0
#define O_WRONLY 1
#define O_RDWR 2
#define O_CREAT 0100
#define O_TRUNC 01000
#define O_APPEND 02000
#define O_NONBLOCK 04000
#define O_EXCL 0200
int open(const char *path, int flags, ...);
int fcntl(int fd, int cmd, ...);
#define F_GETFL 3
#define F_SETFL 4
#ifdef __cplusplus
}
#endif
#endif
