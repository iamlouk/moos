/* moosk c-shim: sys/resource.h */
#ifndef MOOSK_CSHIM_SYS_RESOURCE_H
#define MOOSK_CSHIM_SYS_RESOURCE_H
#ifdef __cplusplus
extern "C" {
#endif
#define RLIMIT_CORE 4
struct rlimit {
  unsigned long rlim_cur, rlim_max;
};
int getrlimit(int resource, struct rlimit *rlim);
int setrlimit(int resource, const struct rlimit *rlim);
#ifdef __cplusplus
}
#endif
#endif
