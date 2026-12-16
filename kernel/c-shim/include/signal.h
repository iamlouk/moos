/* moosk c-shim: signal.h — signals are no-ops (BKL, single session) */
#ifndef MOOSK_CSHIM_SIGNAL_H
#define MOOSK_CSHIM_SIGNAL_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
typedef void (*sighandler_t)(int);
#define SIG_ERR ((sighandler_t) - 1)
#define SIG_DFL ((sighandler_t)0)
#define SIG_IGN ((sighandler_t)1)
#define SIGHUP 1
#define SIGINT 2
#define SIGQUIT 3
#define SIGPIPE 13
#define SIGCHLD 17
#define SIGTERM 15
#define SIGALRM 14
#define SIGUSR1 10
#define SIGUSR2 12
#define SIGABRT 6
#define SIGBUS 7
#define SIGFPE 8
#define SIGILL 4
#define SIGKILL 9
#define SIGSEGV 11
#define SIGTRAP 5
#define SIGTTOU 22
#define SA_NOCLDSTOP 1
#define sigset_t unsigned long
struct sigaction {
  sighandler_t sa_handler;
  sigset_t sa_mask;
  int sa_flags;
};
int sigemptyset(sigset_t *set);
int sigaction(int signum, const struct sigaction *act,
              struct sigaction *oldact);
sighandler_t signal(int signum, sighandler_t handler);
int kill(pid_t pid, int sig);
#ifdef __cplusplus
}
#endif
#endif
