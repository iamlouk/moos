/* moosk c-shim: pwd.h — one fixed user (see shim.cc) */
#ifndef MOOSK_CSHIM_PWD_H
#define MOOSK_CSHIM_PWD_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
struct passwd {
  char *pw_name;
  char *pw_passwd;
  uid_t pw_uid;
  gid_t pw_gid;
  char *pw_gecos;
  char *pw_dir;
  char *pw_shell;
};
struct passwd *getpwnam(const char *name);
struct passwd *getpwuid(uid_t uid);
#ifdef __cplusplus
}
#endif
#endif
