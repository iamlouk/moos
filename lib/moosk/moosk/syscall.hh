/* moosk syscall interface — arch-independent guest app API.
 *
 * All errors are negative return codes (linux-ish errno values); there
 * is no errno-style global state in moos.
 */
#ifndef MOOSK_SYSCALL_H
#define MOOSK_SYSCALL_H

#include <stddef.h>
#include <stdint.h>

#include "moosk/moosk.hh" /* error codes + moosk::strref, shared with the kernel */

/* syscall numbers, shared across all moos arches */
#define MOOSK_SYS_WRITE 1
#define MOOSK_SYS_EXIT 2
#define MOOSK_SYS_READ 3
#define MOOSK_SYS_OPEN 4
#define MOOSK_SYS_CLOSE 5
#define MOOSK_SYS_MKDIR 6
#define MOOSK_SYS_MMAP 7
#define MOOSK_SYS_CHDIR 8
#define MOOSK_SYS_GETCWD 9
#define MOOSK_SYS_FSTAT 10
#define MOOSK_SYS_STAT 11
#define MOOSK_SYS_POLL 12
#define MOOSK_SYS_CONFIG_GET 14
#define MOOSK_SYS_CONFIG_SET 15
#define MOOSK_SYS_ENV_GET 16
#define MOOSK_SYS_ENV_SET 17
#define MOOSK_SYS_ENV_LIST 18
#define MOOSK_SYS_TIME 13
#define MOOSK_SYS_SPAWN 19
#define MOOSK_SYS_WAIT 20
#define MOOSK_SYS_FUTEX_WAIT 21
#define MOOSK_SYS_FUTEX_WAKE 22
#define MOOSK_SYS_THREAD_CREATE 23
#define MOOSK_SYS_CAP_GET 24
#define MOOSK_SYS_CAP_DROP 25
#define MOOSK_SYS_PIPE 26
#define MOOSK_SYS_SPAWN2 27
#define MOOSK_SYS_SEEK 28
#define MOOSK_SYS_READDIR 29
#define MOOSK_SYS_PPOLL 30
#define MOOSK_SYS_MUNMAP 31
#define MOOSK_SYS_SOCKET 32
#define MOOSK_SYS_BIND 33
#define MOOSK_SYS_LISTEN 34
#define MOOSK_SYS_ACCEPT 35
#define MOOSK_SYS_CONNECT 36
#define MOOSK_SYS_SEND 37
#define MOOSK_SYS_RECV 38
#define MOOSK_SYS_UNLINK 39
#define MOOSK_SYS_RENAME 40
#define MOOSK_SYS_TRUNCATE 41

/* poll(2)-ish event bits (linux values) */
#define MOOSK_POLLIN 0x001  /* readable (data or EOF) */
#define MOOSK_POLLOUT 0x004 /* writable */
#define MOOSK_POLLERR                                                          \
  0x008 /* error condition (e.g. pipe write end, no readers) */
#define MOOSK_POLLHUP                                                          \
  0x010 /* hangup (e.g. pipe read end, all writers closed) */
#define MOOSK_POLLNVAL 0x020 /* fd not open (revents only, never in events) */

/* pollfd array element (linux struct pollfd layout) */
struct moosk_pollfd {
  int32_t fd;
  int16_t events;  /* requested events (MOOSK_POLL*) */
  int16_t revents; /* returned events, written by the kernel */
};

struct moosk_timespec {
  int64_t tv_sec;
  int64_t tv_nsec;
};

/* open(2)-ish flags (linux values, 9P2000.L compatible) */
#define MOOSK_O_RDONLY 0
#define MOOSK_O_WRONLY 1
#define MOOSK_O_RDWR 2
#define MOOSK_O_CREAT 0100
#define MOOSK_O_DIRECTORY 0200000

/* mmap: anonymous only for now; the kernel picks the address */
#define MOOSK_PROT_READ 0x1
#define MOOSK_PROT_WRITE 0x2
#define MOOSK_MAP_ANON 0x20

/* lseek(2)-ish whence values (same numbers as linux SEEK_*) */
#define MOOSK_SEEK_SET 0
#define MOOSK_SEEK_CUR 1
#define MOOSK_SEEK_END 2

struct moosk_stat {
  uint64_t size;
  uint32_t mode; /* unix-ish bits; 0x4000 = directory */
};
#define MOOSK_S_IFDIR 0040000

/* sockets (IP/TCP only): MOOSK_SYS_SOCKET..RECV over lib/net smoltcp.
 * A socket is an ordinary fd in the task table, so moosk_close (and
 * moosk_read/moosk_write/moosk_poll) work on it too; SEND/RECV are the
 * flag-carrying variants. */
#define MOOSK_AF_INET 2
#define MOOSK_SOCK_STREAM 1
#define MOOSK_IPPROTO_TCP 6

/* IPv4 socket address; both fields host byte order, no NULs anywhere */
struct moosk_sockaddr_in {
  uint16_t sin_family; /* MOOSK_AF_INET */
  uint16_t sin_port;   /* host byte order */
  uint32_t sin_addr;   /* host byte order IPv4; 0 = INADDR_ANY */
};

extern "C" {

#if defined(__riscv)
static inline long moosk_syscall4(long n, long a, long b, long c, long d) {
  register long a0 __asm__("a0") = a;
  register long a1 __asm__("a1") = b;
  register long a2 __asm__("a2") = c;
  register long a3 __asm__("a3") = d;
  register long a7 __asm__("a7") = n;
  __asm__ volatile("ecall"
                   : "+r"(a0)
                   : "r"(a1), "r"(a2), "r"(a3), "r"(a7)
                   : "memory");
  return a0;
}
#elif defined(__aarch64__)
/* brk #0, not svc: on the host runner the runner IS a user process of the
 * host OS, whose kernel owns every svc (it would run the guest's syscall
 * number as a host syscall). brk traps to EL1 on real hardware and raises
 * SIGTRAP in a host process, so both platforms reach the kernel. */
static inline long moosk_syscall4(long n, long a, long b, long c, long d) {
  register long x0 __asm__("x0") = a;
  register long x1 __asm__("x1") = b;
  register long x2 __asm__("x2") = c;
  register long x3 __asm__("x3") = d;
  register long x8 __asm__("x8") = n;
  __asm__ volatile("brk #0"
                   : "+r"(x0)
                   : "r"(x1), "r"(x2), "r"(x3), "r"(x8)
                   : "memory", "cc");
  return x0;
}
#elif defined(__x86_64__)
/* int $0x80 gate (IDT dpl 3): rax = nr, rdi/rsi/rdx/r10 = args */
static inline long moosk_syscall4(long n, long a, long b, long c, long d) {
  register long rax __asm__("rax") = n;
  register long rdi __asm__("rdi") = a;
  register long rsi __asm__("rsi") = b;
  register long rdx __asm__("rdx") = c;
  register long r10 __asm__("r10") = d;
  __asm__ volatile("int $0x80"
                   : "+r"(rax)
                   : "r"(rdi), "r"(rsi), "r"(rdx), "r"(r10)
                   : "memory");
  return rax;
}
#else
#error "moos: unsupported arch"
#endif
}

static inline long moosk_write(long fd, const void *buf, size_t len) {
  return moosk_syscall4(MOOSK_SYS_WRITE, fd, (long)(uintptr_t)buf, (long)len,
                        0);
}

static inline long moosk_read(long fd, void *buf, size_t len) {
  return moosk_syscall4(MOOSK_SYS_READ, fd, (long)(uintptr_t)buf, (long)len, 0);
}

/* every string argument is (ptr, len): nothing here scans for a NUL */
static inline long moosk_open(moosk::strref path, long flags) {
  return moosk_syscall4(MOOSK_SYS_OPEN, (long)(uintptr_t)path.data(),
                        (long)path.size(), flags, 0);
}

static inline long moosk_close(long fd) {
  return moosk_syscall4(MOOSK_SYS_CLOSE, fd, 0, 0, 0);
}

static inline long moosk_mkdir(moosk::strref path) {
  return moosk_syscall4(MOOSK_SYS_MKDIR, (long)(uintptr_t)path.data(),
                        (long)path.size(), 0, 0);
}

/* unlink(2)-ish: remove a file's directory entry (a directory fails with
 * -MOOSK_EISDIR where the backend refuses it; there is no rmdir syscall
 * yet). */
static inline long moosk_unlink(moosk::strref path) {
  return moosk_syscall4(MOOSK_SYS_UNLINK, (long)(uintptr_t)path.data(),
                        (long)path.size(), 0, 0);
}

/* rename(2)-ish: move oldp to newp, replacing an existing dest where the
 * backend supports it (otherwise a streamed copy + unlink). */
static inline long moosk_rename(moosk::strref oldp, moosk::strref newp) {
  return moosk_syscall4(MOOSK_SYS_RENAME, (long)(uintptr_t)oldp.data(),
                        (long)oldp.size(), (long)(uintptr_t)newp.data(),
                        (long)newp.size());
}

static inline void *moosk_mmap(void *addr, size_t len, long prot, long flags) {
  return (void *)moosk_syscall4(MOOSK_SYS_MMAP, (long)(uintptr_t)addr,
                                (long)len, prot, flags);
}

/* munmap(2)-ish: release [addr, addr+len) of anonymous mmap (the region
 * MOOSK_SYS_MMAP hands out); both must be page-aligned. Unmaps every
 * mapped page in the range (unmapped pages are skipped) and frees the
 * physical pages. Returns 0 or a negative MOOSK_E*. */
static inline long moosk_munmap(void *addr, size_t len) {
  return moosk_syscall4(MOOSK_SYS_MUNMAP, (long)(uintptr_t)addr, (long)len, 0,
                        0);
}

static inline long moosk_chdir(moosk::strref path) {
  return moosk_syscall4(MOOSK_SYS_CHDIR, (long)(uintptr_t)path.data(),
                        (long)path.size(), 0, 0);
}

static inline long moosk_getcwd(char *buf, size_t len) {
  return moosk_syscall4(MOOSK_SYS_GETCWD, (long)(uintptr_t)buf, (long)len, 0,
                        0);
}

static inline long moosk_fstat(long fd, struct moosk_stat *st) {
  return moosk_syscall4(MOOSK_SYS_FSTAT, fd, (long)(uintptr_t)st, 0, 0);
}

static inline long moosk_stat(moosk::strref path, struct moosk_stat *st) {
  return moosk_syscall4(MOOSK_SYS_STAT, (long)(uintptr_t)path.data(),
                        (long)path.size(), (long)(uintptr_t)st, 0);
}

/* poll(2)-ish over an array of pollfd in user memory: for each entry the
 * kernel sets revents to the ready subset of events (plus POLLERR/POLLHUP/
 * POLLNVAL where applicable). Returns the number of entries with nonzero
 * revents, 0 on timeout, or a negative MOOSK_E*. timeout_ms < 0 waits
 * forever, 0 is nonblocking. Blocks on the fds' waitqs (no busy wait). */
static inline long moosk_poll(struct moosk_pollfd *fds, long nfds,
                              long timeout_ms) {
  return moosk_syscall4(MOOSK_SYS_POLL, (long)(uintptr_t)fds, nfds, timeout_ms,
                        0);
}

/* ppoll(2)-ish: like moosk_poll, but the timeout is a timespec (NULL =
 * wait forever; {0,0} = nonblocking). sigmask must be NULL: moosk has no
 * signal infrastructure yet, a non-NULL sigmask returns -MOOSK_ENOSYS. */
static inline long moosk_ppoll(struct moosk_pollfd *fds, long nfds,
                               const struct moosk_timespec *timeout,
                               const void *sigmask) {
  return moosk_syscall4(MOOSK_SYS_PPOLL, (long)(uintptr_t)fds, nfds,
                        (long)(uintptr_t)timeout, (long)(uintptr_t)sigmask);
}

/* monotonic ms since boot */
static inline long moosk_now_ms(void) {
  return moosk_syscall4(MOOSK_SYS_TIME, 0, 0, 0, 0);
}

/* runtime-tunable kernel config: get renders the current value into
 * val (returns its length, no NUL written), set parses/validates value
 * against the entry's type and range */
static inline long moosk_config_get(moosk::strref name, char *val, size_t cap) {
  return moosk_syscall4(MOOSK_SYS_CONFIG_GET, (long)(uintptr_t)name.data(),
                        (long)name.size(), (long)(uintptr_t)val, (long)cap);
}

static inline long moosk_config_set(moosk::strref name, moosk::strref value) {
  return moosk_syscall4(MOOSK_SYS_CONFIG_SET, (long)(uintptr_t)name.data(),
                        (long)name.size(), (long)(uintptr_t)value.data(),
                        (long)value.size());
}

/* per-task env-like key/value config (inherited from the parent task on
 * spawn). env_list writes [u16 key_len][u16 val_len][key][val] entries
 * into buf; returns the total byte count or a -MOOSK_E*. */
static inline long moosk_env_get(moosk::strref key, char *val, size_t cap) {
  return moosk_syscall4(MOOSK_SYS_ENV_GET, (long)(uintptr_t)key.data(),
                        (long)key.size(), (long)(uintptr_t)val, (long)cap);
}

static inline long moosk_env_set(moosk::strref key, moosk::strref value) {
  return moosk_syscall4(MOOSK_SYS_ENV_SET, (long)(uintptr_t)key.data(),
                        (long)key.size(), (long)(uintptr_t)value.data(),
                        (long)value.size());
}

static inline long moosk_env_list(char *buf, size_t cap) {
  return moosk_syscall4(MOOSK_SYS_ENV_LIST, (long)(uintptr_t)buf, (long)cap, 0,
                        0);
}

/* Spawn another user ELF as a child task (no separate fork/exec: the
 * loader builds the child's address space and argv in one go). argv is
 * the child's argv[] — a plain array of (ptr, len) pairs, NOT
 * NUL-terminated strings; argv[0] doubles as the task name. Returns the
 * child's task id (> 0) or a negative MOOSK_E* code. The child is a
 * zombie until waited: every spawn must be paired with exactly one
 * moosk_wait on the returned id. */
static inline long moosk_spawn(moosk::strref path, const moosk::strref *argv,
                               long argc) {
  return moosk_syscall4(MOOSK_SYS_SPAWN, (long)(uintptr_t)path.data(),
                        (long)path.size(), (long)(uintptr_t)argv, argc);
}

/* Block until the child spawned with this id exits; returns its exit
 * code, or a negative MOOSK_E* code (MOOSK_ENOENT for an unknown or
 * already-reaped id, MOOSK_EPERM for a task that is not our child). */
static inline long moosk_wait(long id) {
  return moosk_syscall4(MOOSK_SYS_WAIT, id, 0, 0, 0);
}

/* Futex: block on a 32-bit word in the caller's address space until its
 * value changes or it is woken. Returns 0 when woken, -MOOSK_EAGAIN when
 * *word != expected (checked atomically with the enqueue — no lost
 * wakeups), -MOOSK_ETIMEDOUT when timeout_ms (0 = forever) elapsed first,
 * -MOOSK_EFAULT for a bad pointer. The word is never written by the
 * kernel; userspace changes it before waking. */
static inline long moosk_futex_wait(volatile uint32_t *word, uint32_t expected,
                                    uint32_t timeout_ms) {
  return moosk_syscall4(MOOSK_SYS_FUTEX_WAIT, (long)(uintptr_t)word,
                        (long)expected, (long)timeout_ms, 0);
}

/* Wake up to n waiters (n < 0: all) blocked on the word; returns how many
 * were woken. */
static inline long moosk_futex_wake(volatile uint32_t *word, long n) {
  return moosk_syscall4(MOOSK_SYS_FUTEX_WAKE, (long)(uintptr_t)word, n, 0, 0);
}

/* Create a thread in the CURRENT address space: memory (and therefore
 * futex words) is shared with the caller. entry is void (*)(uint64_t)
 * — arg lands in the entry's a0. ustack_top is the top of a caller-
 * mmap'd user stack (the kernel 16-aligns it down). Returns the
 * thread's task id (> 0) or a negative MOOSK_E*; join with exactly one
 * moosk_wait. The thread does not own the address space (it is freed
 * when the last task sharing it exits). v1: fd table/cwd/env stay
 * per-task, only the memory is shared. */
static inline long moosk_thread_create(void *entry, uint64_t arg,
                                       void *ustack_top) {
  return moosk_syscall4(MOOSK_SYS_THREAD_CREATE, (long)(uintptr_t)entry,
                        (long)arg, (long)(uintptr_t)ustack_top, 0);
}

/* Capability mask of the calling task (MOOSK_CAP_* bits; inherited on
 * spawn/thread, kernel tasks hold all). */
static inline long moosk_cap_get(void) {
  return moosk_syscall4(MOOSK_SYS_CAP_GET, 0, 0, 0, 0);
}

/* Irreversibly drop the given capability bits; returns the new mask. */
static inline long moosk_cap_drop(uint64_t mask) {
  return moosk_syscall4(MOOSK_SYS_CAP_DROP, (long)mask, 0, 0, 0);
}

/* Create a pipe: writes out[0] = read fd, out[1] = write fd (ordinary
 * fds in the caller's table; blocking read/write, EOF when all write
 * ends are closed, -MOOSK_EPIPE when no read end is open). */
static inline long moosk_pipe(long out[2]) {
  return moosk_syscall4(MOOSK_SYS_PIPE, (long)(uintptr_t)out, 0, 0, 0);
}

/* SPAWN2 argument block (the syscall ABI carries only 4 words, so the
 * spawn extras ride in this user struct) */
struct moosk_spawn2_args {
  const moosk::strref *argv;
  long argc;
  long src0; /* caller fd to dup into the child as fd 3 (-1 = none) */
  long src1; /* caller fd to dup into the child as fd 4 (-1 = none) */
};

/* Like moosk_spawn, plus dup the caller's open fds args->src0/src1 into
 * the child's fd table as child fds 3 and 4 — the moosk pipe pattern:
 * the child talks to the parent over the pipe fds. Only shareable
 * files (pipes) qualify. */
static inline long moosk_spawn2(moosk::strref path,
                                const struct moosk_spawn2_args *args) {
  return moosk_syscall4(MOOSK_SYS_SPAWN2, (long)(uintptr_t)path.data(),
                        (long)path.size(), (long)(uintptr_t)args, 0);
}

/* ftruncate(2)-ish: set an open fd's size (shrink or grow); the fd offset
 * is left untouched. Returns 0 or a negative MOOSK_E* (EBADF on a bad fd,
 * EINVAL on a negative size or a directory, ENOSYS when the backend has no
 * truncate op). */
static inline long moosk_truncate(long fd, long size) {
  return moosk_syscall4(MOOSK_SYS_TRUNCATE, fd, size, 0, 0);
}

/* lseek(2)-ish: reposition the fd's read/write offset. Returns the new
 * offset (>= 0) or a negative MOOSK_E* (EBADF for a bad fd, EINVAL for a
 * bad whence or a negative resulting offset; SEEK_END needs a seekable
 * file, i.e. one with a working fstat). */
static inline long moosk_seek(long fd, long off, long whence) {
  return moosk_syscall4(MOOSK_SYS_SEEK, fd, off, whence, 0);
}

/* readdir(2)-ish: read one directory entry's name into name (cap bytes,
 * not NUL-terminated) at *cookie (in/out). Returns the name length,
 * 0 = end of directory, or a negative MOOSK_E*. */
static inline long moosk_readdir(long fd, uint64_t *cookie, char *name,
                                 size_t cap) {
  return moosk_syscall4(MOOSK_SYS_READDIR, fd, (long)(uintptr_t)cookie,
                        (long)(uintptr_t)name, (long)cap);
}

/* socket(2)-ish: domain MOOSK_AF_INET, type MOOSK_SOCK_STREAM, proto 0 or
 * MOOSK_IPPROTO_TCP. Returns a new fd (a socket with no connection yet)
 * or a negative MOOSK_E* (MOOSK_ENODEV without a virtio-net device). */
static inline long moosk_socket(long domain, long type, long proto) {
  return moosk_syscall4(MOOSK_SYS_SOCKET, domain, type, proto, 0);
}

/* bind(2)-ish: assign the socket a local addr/port (addr 0 = INADDR_ANY,
 * must be 0 or our own IPv4 addr). Returns 0 or a negative MOOSK_E*. */
static inline long moosk_bind(long fd, const struct moosk_sockaddr_in *addr) {
  return moosk_syscall4(MOOSK_SYS_BIND, fd, (long)(uintptr_t)addr, 0, 0);
}

/* listen(2)-ish: mark a bound socket listening. backlog is accepted but
 * ignored: the smoltcp listener takes exactly one connection. */
static inline long moosk_listen(long fd, long backlog) {
  return moosk_syscall4(MOOSK_SYS_LISTEN, fd, backlog, 0, 0);
}

/* accept(2)-ish: block until a connection arrives on the listening fd,
 * then return a NEW fd for it (peer_addr, when non-NULL, receives the
 * peer's address). The listening fd is consumed by the accept (the
 * engine's listener socket becomes the connection). */
static inline long moosk_accept(long fd, struct moosk_sockaddr_in *peer_addr) {
  return moosk_syscall4(MOOSK_SYS_ACCEPT, fd, (long)(uintptr_t)peer_addr, 0, 0);
}

/* connect(2)-ish: block until the socket is connected to addr (kernel-
 * side timeout) or fail. Returns 0 or a negative MOOSK_E*. */
static inline long moosk_connect(long fd,
                                 const struct moosk_sockaddr_in *addr) {
  return moosk_syscall4(MOOSK_SYS_CONNECT, fd, (long)(uintptr_t)addr, 0, 0);
}

/* send(2)/recv(2)-ish on a socket fd: flags must be 0. send returns the
 * byte count, recv the byte count (0 = the peer closed). */
static inline long moosk_send(long fd, const void *buf, size_t len,
                              long flags) {
  return moosk_syscall4(MOOSK_SYS_SEND, fd, (long)(uintptr_t)buf, (long)len,
                        flags);
}

static inline long moosk_recv(long fd, void *buf, size_t len, long flags) {
  return moosk_syscall4(MOOSK_SYS_RECV, fd, (long)(uintptr_t)buf, (long)len,
                        flags);
}

static inline void moosk_exit(long code) {
  moosk_syscall4(MOOSK_SYS_EXIT, code, 0, 0, 0);
  __builtin_unreachable();
}

#endif /* MOOSK_SYSCALL_H */
