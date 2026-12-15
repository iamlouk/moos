/* moosk sshd shim: sys/param.h */
#ifndef SHIM_SYS_PARAM_H
#define SHIM_SYS_PARAM_H
#ifdef __cplusplus
extern "C" {
#endif
#define MAX(a, b) ((a) > (b) ? (a) : (b))
#define MIN(a, b) ((a) < (b) ? (a) : (b))
#ifdef __cplusplus
}
#endif
#endif
