/* moosk c-shim: sys/stat.h */
#ifndef MOOSK_CSHIM_SYS_STAT_H
#define MOOSK_CSHIM_SYS_STAT_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
typedef long off_t;
#define S_IFMT 0170000
#define S_IFREG 0100000
#define S_IFDIR 0040000
#define S_IRUSR 0400
#define S_IWUSR 0200
#define S_IRWXU 0700
#define S_IRWXG 0070
#define S_IRWXO 0007
#define S_IWGRP 0020
#define S_IWOTH 0002
#define S_IRGRP 0040
#define S_IROTH 0004
struct stat {
  mode_t st_mode;
  off_t st_size;
  uid_t st_uid;
  gid_t st_gid;
};
int stat(const char *path, struct stat *st);
int fstat(int fd, struct stat *st);
#ifdef __cplusplus
}
#endif
#endif
