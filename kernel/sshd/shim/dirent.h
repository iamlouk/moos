/* moosk sshd shim: dirent.h */
#ifndef SHIM_DIRENT_H
#define SHIM_DIRENT_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
typedef struct shim_DIR {
  int dummy;
} DIR;
struct dirent {
  char d_name[256];
};
DIR *opendir(const char *name);
struct dirent *readdir(DIR *dirp);
int closedir(DIR *dirp);
#ifdef __cplusplus
}
#endif
#endif
