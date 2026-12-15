/* moosk sshd shim: grp.h */
#ifndef SHIM_GRP_H
#define SHIM_GRP_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
struct group {
  char *gr_name;
  char *gr_passwd;
  gid_t gr_gid;
  char **gr_mem;
};
struct group *getgrnam(const char *name);
int setgroups(size_t size, const gid_t *list);
#ifdef __cplusplus
}
#endif
#endif
