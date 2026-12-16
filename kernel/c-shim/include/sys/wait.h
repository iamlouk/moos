/* moosk c-shim: sys/wait.h */
#ifndef MOOSK_CSHIM_SYS_WAIT_H
#define MOOSK_CSHIM_SYS_WAIT_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
#define WNOHANG 1
#define WEXITSTATUS(s) (((s) >> 8) & 0xff)
#define WTERMSIG(s) ((s) & 0x7f)
#define WIFEXITED(s) (((s) & 0x7f) == 0)
#define WIFSIGNALED(s) (((s) & 0x7f) != 0 && ((s) & 0x7f) != 0x7f)
pid_t waitpid(pid_t pid, int *status, int options);
pid_t wait(int *status);
#ifdef __cplusplus
}
#endif
#endif
