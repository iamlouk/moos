/* moosk c-shim: unistd.h */
#ifndef MOOSK_CSHIM_UNISTD_H
#define MOOSK_CSHIM_UNISTD_H
#ifdef __cplusplus
extern "C" {
#endif
#include <sys/types.h>
#include <stddef.h>
#define STDIN_FILENO 0
#define STDOUT_FILENO 1
#define STDERR_FILENO 2
ssize_t read(int fd, void *buf, size_t count);
ssize_t write(int fd, const void *buf, size_t count);
int close(int fd);
int pipe(int fds[2]);
off_t lseek(int fd, off_t offset, int whence);
int dup2(int oldfd, int newfd);
int ftruncate(int fd, off_t length);
unsigned int sleep(unsigned int seconds);
int usleep(unsigned int usec);
pid_t getpid(void);
pid_t getppid(void);
uid_t getuid(void);
uid_t geteuid(void);
gid_t getgid(void);
gid_t getegid(void);
pid_t fork(void);
pid_t vfork(void);
int execvp(const char *file, char *const argv[]);
int execv(const char *path, char *const argv[]);
int execve(const char *path, char *const argv[], char *const envp[]);
int setsid(void);
int chdir(const char *path);
char *getcwd(char *buf, size_t size);
int gethostname(char *name, size_t len);
int kill(pid_t pid, int sig);
extern char **environ;
int getgroups(int size, gid_t list[]);
int link(const char *oldpath, const char *newpath);
int unlink(const char *path);
int fsync(int fd);
int fdatasync(int fd);
int chown(const char *path, uid_t owner, gid_t group);
int chmod(const char *path, mode_t mode);
int setuid(uid_t uid);
int setgid(gid_t gid);
int initgroups(const char *user, gid_t group);
#ifdef __cplusplus
}
#endif
#endif
