/* moosk userspace test driver: one binary, subcommand via argv[1].
 *   hello, cat <path>..., mkdir <path>, pwd, stat <path>, mm, printf, spawn
 *   <path>..., mutex, threads, tmpfs, caps, pipe
 *   poll     - poll/ppoll: POLLNVAL, timeout, POLLOUT, pipe wake, multi-fd
 *   config   - runtime knobs: defaults, ranges, unknown/read-only names
 *   env      - per-task env: inherit, long key/value, list, remove
 *   badptr   - every pointer-taking syscall is EFAULT outside the window
 *   echoline - read fd 3, write the uppercased line to fd 4 (spawn2 child)
 *   net <hip> <hport> <lip> <lport> - socket syscalls: error legs, in-guest
 *            loopback listen/accept, client leg to the slirp echo server
 *   net-dial <ip> <port>      - connect, send ping-sock, expect pong (child)
 *   fs-rw <dir>               - writable-VFS workout (FAT32, ext2 or 9p dir)
 *   fs-ro <dir>               - read-only VFS contract (ISO9660): all EROFS
 *   tasks, task-hop <id>      - deterministic pipe token chain + futex turns
 */
#include <moosk/sync.hh>
#include <moosk/syscall.hh>

#include "moosk.hh" /* moosk::string (%v test) */
#include "userlib.hh"

#define PAGE_BYTES 0x1000UL         /* mmap granularity */
#define THREAD_STACK_BYTES 0x4000UL /* per-thread user stack */

/* a page-aligned stack top inside the user window, taken from a live address:
 * the check under test must be what refuses the thread_create call */
static void *probe_stack_top(const void *anchor) {
  return (void *)((uintptr_t)anchor & ~(PAGE_BYTES - 1));
}

static int t_hello(void) {
  moosk_puts("Hello from user!\n");
  return 0;
}

static int t_cat(int argc, const moosk::strref *argv) {
  for (int i = 2; i < argc; i++) {
    long fd = moosk_open(argv[i], MOOSK_O_RDONLY);
    if (fd < 0) {
      moosk_puts("cat: open failed: ");
      moosk_puti(fd);
      moosk_puts("\n");
      return 1;
    }
    char buf[256];
    for (;;) {
      long n = moosk_read(fd, buf, sizeof(buf));
      if (n < 0) {
        moosk_printf("cat: read failed: %ld\n", n);
        return 1;
      }
      if (!n)
        break;
      if (moosk_write(1, buf, (size_t)n) != n) {
        moosk_puts("cat: write failed\n");
        return 1;
      }
    }
    moosk_close(fd);
  }
  return 0;
}

static int t_mkdir(int argc, const moosk::strref *argv) {
  if (argc < 3) {
    moosk_puts("mkdir: need a path\n");
    return 1;
  }
  long rc = moosk_mkdir(argv[2]);
  if (rc) {
    moosk_printf("mkdir: failed: %ld\n", rc);
    return 1;
  }
  moosk_puts("mkdir: ok\n");
  return 0;
}

static int t_pwd(void) {
  char cwd[128];
  long n = moosk_getcwd(cwd, sizeof(cwd));
  if (n < 0) {
    moosk_puts("pwd: getcwd failed\n");
    return 1;
  }
  moosk_printf("upwd: %v\n", moosk::strarg{cwd, (unsigned)n});
  return 0;
}

static int t_stat(int argc, const moosk::strref *argv) {
  if (argc < 3) {
    moosk_puts("stat: need a path\n");
    return 1;
  }
  struct moosk_stat st = {};
  long rc = moosk_stat(argv[2], &st);
  if (rc) {
    moosk_printf("stat: failed: %ld\n", rc);
    return 1;
  }
  moosk_printf("stat: %v size %lu", argv[2].arg(), st.size);
  if (st.mode & MOOSK_S_IFDIR)
    moosk_puts(" (dir)");
  moosk_puts("\n");
  return 0;
}

static int t_mm(void) {
  char *p = (char *)moosk_mmap(
      NULL, PAGE_BYTES, MOOSK_PROT_READ | MOOSK_PROT_WRITE, MOOSK_MAP_ANON);
  if ((long)p <= 0) {
    moosk_puts("mm: mmap failed\n");
    return 1;
  }
  memcpy(p, "mm: mmap ok\n", 12);
  moosk_puts(moosk::strref(p, 12));

  char *q = (char *)malloc(100); /* buddy arena -> moosk_mmap under the hood */
  if (!q) {
    moosk_puts("mm: malloc failed\n");
    return 1;
  }
  memcpy(q, "mm: malloc ok", 14);
  moosk_puts(moosk::strref(q, 14));
  moosk_puts("\n");
  free(q);
  return 0;
}

/* echoline child over two fresh pipes: req = parent->child, resp =
 * child->parent; the request is already written and our write ends closed
 * when this returns the child id (negative on failure) */
static long spawn_echoline(moosk::strref self, long req[2], long resp[2]) {
  static const char ping[] = "ping\n";
  if (moosk_pipe(req) || moosk_pipe(resp))
    return MOOSK_EMFILE;
  moosk::strref av[2] = {self, moosk::strref("echoline")};
  struct moosk_spawn2_args sa = {av, 2, req[0], resp[1]};
  long id = moosk_spawn2(self, &sa);
  if (id < 0)
    return id;
  moosk_close(resp[1]); /* parent's write end: EOF needs wrfds == 0 */
  if (moosk_write(req[1], ping, sizeof(ping) - 1) != (long)(sizeof(ping) - 1))
    return MOOSK_EIO;
  moosk_close(req[1]); /* our write end; the child still holds one */
  return id;
}

static int t_poll(int argc, const moosk::strref *argv) {
  (void)argc;
  (void)argv;
  /* bad fd: POLLNVAL in revents (linux-style), return counts it */
  struct moosk_pollfd fds[3] = {};
  fds[0].fd = 7;
  fds[0].events = MOOSK_POLLIN;
  long rc = moosk_poll(fds, 1, 0);
  if (rc != 1 || fds[0].revents != MOOSK_POLLNVAL) {
    moosk_printf("poll: nval: rc=%ld revents=%x\n", rc, fds[0].revents);
    return 1;
  }
  moosk_puts("poll: nval ok\n");
  /* non-blocking check on a drained stdin */
  fds[0].fd = 0;
  fds[0].events = MOOSK_POLLIN;
  fds[0].revents = 0;
  rc = moosk_poll(fds, 1, 0);
  if (rc != 0 || fds[0].revents != 0) {
    moosk_printf("poll: no-input: rc=%ld revents=%x\n", rc, fds[0].revents);
    return 1;
  }
  /* bounded timeout must actually sleep (not spin, not return early) */
  long t0 = moosk_now_ms();
  rc = moosk_poll(fds, 1, 50);
  long dt = moosk_now_ms() - t0;
  if (rc != 0 || dt < 45 || dt > 5000) {
    moosk_printf("poll: timeout: rc=%ld dt=%ld\n", rc, dt);
    return 1;
  }
  moosk_puts("poll: timeout ok\n");
  /* POLLOUT on a fresh pipe's write end: always writable */
  long p[2] = {-1, -1};
  if (moosk_pipe(p)) {
    moosk_puts("poll: pipe create failed\n");
    return 1;
  }
  fds[0].fd = p[1];
  fds[0].events = MOOSK_POLLOUT;
  fds[0].revents = 0;
  rc = moosk_poll(fds, 1, 0);
  if (rc != 1 || !(fds[0].revents & MOOSK_POLLOUT)) {
    moosk_printf("poll: pollout: rc=%ld revents=%x\n", rc, fds[0].revents);
    return 1;
  }
  moosk_puts("poll: pollout ok\n");
  moosk_close(p[0]);
  moosk_close(p[1]); /* fd table has 5 slots: free them for the next pipes */
  /* poll on a pipe with a writer task: spawn echoline, write a request,
   * then block in poll on the response pipe until the child answers */
  long req[2] = {-1, -1}, resp[2] = {-1, -1};
  long id = spawn_echoline(argv[0], req, resp);
  if (id < 0) {
    moosk_printf("poll: echoline spawn failed: %ld\n", id);
    return 1;
  }
  fds[0].fd = resp[0];
  fds[0].events = MOOSK_POLLIN;
  fds[0].revents = 0;
  t0 = moosk_now_ms();
  rc = moosk_poll(fds, 1, 5000); /* woken by the child's write */
  dt = moosk_now_ms() - t0;
  if (rc != 1 || !(fds[0].revents & MOOSK_POLLIN) || dt > 5000) {
    moosk_printf("poll: pipe-read: rc=%ld revents=%x dt=%ld\n", rc,
                 fds[0].revents, dt);
    return 1;
  }
  char buf[16] = {};
  long n = moosk_read(resp[0], buf, sizeof(buf));
  if (n != 5 || moosk::strref(buf, (unsigned)n) != "PING\n") {
    moosk_printf("poll: read: n=%ld\n", n);
    return 1;
  }
  moosk_puts("poll: pipe-read ok\n");
  /* ppoll over multiple fds at once: response pipe (now EOF after the
   * child exits), the request pipe read end (held open, no data) and
   * stdout — expect POLLIN|POLLHUP + POLLOUT, count 2 */
  if (moosk_wait(id) != 0) {
    moosk_puts("poll: child wait failed\n");
    return 1;
  }
  long q[2] = {-1, -1}; /* fresh pipe for the no-event fd below */
  if (moosk_pipe(q)) {
    moosk_puts("poll: pipe3 create failed\n");
    return 1;
  }
  struct moosk_pollfd pf[3] = {};
  pf[0].fd = resp[0]; /* all writers gone (child exited): POLLIN|POLLHUP */
  pf[0].events = MOOSK_POLLIN;
  pf[1].fd = q[0]; /* write end still open, no data: no event */
  pf[1].events = MOOSK_POLLIN;
  pf[2].fd = 1;
  pf[2].events = MOOSK_POLLOUT;
  struct moosk_timespec ts = {.tv_sec = 5, .tv_nsec = 0};
  rc = moosk_ppoll(pf, 3, &ts, NULL);
  if (rc != 2 || !(pf[0].revents & MOOSK_POLLIN) ||
      !(pf[0].revents & MOOSK_POLLHUP) || pf[1].revents != 0 ||
      !(pf[2].revents & MOOSK_POLLOUT)) {
    moosk_printf("ppoll: multi: rc=%ld rev=%x,%x,%x\n", rc, pf[0].revents,
                 pf[1].revents, pf[2].revents);
    return 1;
  }
  moosk_puts("ppoll: multi ok\n");
  /* ppoll timeout expiry on an fd with no event: empty pipe read end */
  struct moosk_timespec ts50 = {.tv_sec = 0, .tv_nsec = 50 * 1000 * 1000};
  pf[0].fd = q[0];
  pf[0].events = MOOSK_POLLIN;
  pf[0].revents = 0;
  t0 = moosk_now_ms();
  rc = moosk_ppoll(pf, 1, &ts50, NULL);
  dt = moosk_now_ms() - t0;
  if (rc != 0 || dt < 45 || dt > 5000) {
    moosk_printf("ppoll: timeout: rc=%ld dt=%ld\n", rc, dt);
    return 1;
  }
  moosk_puts("ppoll: timeout ok\n");
  /* ppoll with a sigmask: no signal infra in moosk yet -> ENOSYS */
  rc = moosk_ppoll(pf, 1, &ts50, (const void *)1);
  if (rc != MOOSK_ENOSYS) {
    moosk_printf("ppoll: sigmask: rc=%ld (want %d)\n", rc, MOOSK_ENOSYS);
    return 1;
  }
  moosk_puts("ppoll: sigmask ENOSYS ok\n");
  moosk_close(req[0]);
  moosk_close(resp[0]);
  moosk_close(q[0]);
  moosk_close(q[1]);
  moosk_puts("poll: ok\n");
  return 0;
}

/* spawn: run argv[2] as a child task, wait for its exit code by id. */
static int t_spawn(int argc, const moosk::strref *argv) {
  if (argc < 3) {
    moosk_puts("spawn: need a path\n");
    return 1;
  }
  long id = moosk_spawn(argv[2], argv + 2, argc - 2);
  if (id < 0) {
    moosk_printf("spawn: failed: %ld\n", id);
    return 1;
  }
  moosk_printf("spawn: id=%ld\n", id);
  long code = moosk_wait(id);
  moosk_printf("spawn: exit=%ld\n", code);
  /* an id that was never handed out must come back as MOOSK_ENOENT */
  if (moosk_wait(424242) != MOOSK_ENOENT) {
    moosk_puts("spawn: bogus id accepted\n");
    return 1;
  }
  moosk_puts("spawn: ok\n");
  return code < 0 ? 1 : 0;
}

/* mutex/condvar over futexes, single-threaded: the blocking paths are the
 * timeout (ETIMEDOUT) and the value mismatch (EAGAIN). */
static int t_mutex(void) {
  moosk::Mutex m;
  m.lock();
  if (m.try_lock()) { /* held by us: try_lock must fail */
    moosk_puts("mutex: try_lock on held mutex succeeded\n");
    return 1;
  }
  m.unlock();
  if (!m.try_lock()) {
    moosk_puts("mutex: try_lock on free mutex failed\n");
    return 1;
  }
  m.unlock();

  volatile uint32_t word = 7;
  /* wrong expected value: EAGAIN without blocking */
  if (moosk_futex_wait(&word, 8, 0) != MOOSK_EAGAIN) {
    moosk_puts("mutex: wrong-expected wait did not return EAGAIN\n");
    return 1;
  }
  /* never woken, timeout 50ms: must sleep and come back ETIMEDOUT */
  long t0 = moosk_now_ms();
  long rc = moosk_futex_wait(&word, 7, 50);
  long dt = moosk_now_ms() - t0;
  if (rc != MOOSK_ETIMEDOUT || dt < 45 || dt > 5000) {
    moosk_printf("mutex: timeout wait: rc=%ld dt=%ld (want %d)\n", rc, dt,
                 MOOSK_ETIMEDOUT);
    return 1;
  }
  /* wake with no waiters: 0 */
  if (moosk_futex_wake(&word, 1) != 0 || moosk_futex_wake(&word, -1) != 0) {
    moosk_puts("mutex: wake with no waiters != 0\n");
    return 1;
  }
  /* condvar notify with no waiters is a no-op */
  moosk::Condvar cv;
  cv.notify_one();
  cv.notify_all();
  moosk_puts("mutex: ok\n");
  return 0;
}

/* threads share the address space; main holds the mutex before the create,
 * so the thread's lock() must block on the futex until the unlock. */
static moosk::Mutex t_m;
static volatile uint32_t t_ev, t_shared;

static void thread_fn(uint64_t arg) {
  (void)arg;
  t_m.lock(); /* blocks until main's unlock wakes the futex */
  __atomic_store_n(&t_shared, 1, __ATOMIC_RELEASE);
  t_m.unlock();
  __atomic_store_n(&t_ev, 1, __ATOMIC_RELEASE);
  moosk_futex_wake(&t_ev, -1);
  moosk_exit(7); /* thread exit code, collected by the join */
}

static int t_threads(void) {
  char *stk =
      (char *)moosk_mmap(NULL, THREAD_STACK_BYTES,
                         MOOSK_PROT_READ | MOOSK_PROT_WRITE, MOOSK_MAP_ANON);
  if ((long)stk <= 0) {
    moosk_puts("threads: mmap failed\n");
    return 1;
  }
  t_m.lock(); /* held before the create: the thread must block on it */
  long id = moosk_thread_create((void *)thread_fn, 0, stk + THREAD_STACK_BYTES);
  if (id < 0) {
    moosk_printf("threads: create failed: %ld\n", id);
    return 1;
  }
  t_m.unlock(); /* wakes the thread; it acquires, sets shared + ev */
  long t0 = moosk_now_ms();
  long rc = moosk_futex_wait(&t_ev, 0, 2000); /* EAGAIN once ev == 1 */
  long dt = moosk_now_ms() - t0;
  if (rc != MOOSK_EAGAIN || dt > 1500) {
    moosk_printf("threads: cross-thread wake: rc=%ld dt=%ld (want %d, fast)\n",
                 rc, dt, MOOSK_EAGAIN);
    return 1;
  }
  if (__atomic_load_n(&t_shared, __ATOMIC_ACQUIRE) != 1) {
    moosk_puts("threads: shared memory not visible\n");
    return 1;
  }
  long code = moosk_wait(id); /* join */
  if (code != 7) {
    moosk_printf("threads: join: %ld (want 7)\n", code);
    return 1;
  }
  moosk_puts("threads: ok\n");
  return 0;
}

/* tmpfs: /tmp is an in-memory mount; mkdir, create, write, stat, read back. */
static int t_tmpfs(void) {
  long rc = moosk_mkdir("/tmp/d");
  if (rc && rc != MOOSK_EEXIST) {
    moosk_printf("tmpfs: mkdir: %ld\n", rc);
    return 1;
  }
  long fd = moosk_open(moosk::strref("/tmp/d/f"), MOOSK_O_CREAT | MOOSK_O_RDWR);
  if (fd < 0) {
    moosk_printf("tmpfs: open: %ld\n", fd);
    return 1;
  }
  const char msg[] = "hello tmpfs";
  if (moosk_write(fd, msg, sizeof(msg) - 1) != (long)(sizeof(msg) - 1)) {
    moosk_puts("tmpfs: write failed\n");
    return 1;
  }
  moosk_close(fd);
  struct moosk_stat st = {};
  if (moosk_stat(moosk::strref("/tmp/d/f"), &st) ||
      st.size != sizeof(msg) - 1) {
    moosk_printf("tmpfs: stat: rc-size %lu (want %lu)\n", st.size,
                 sizeof(msg) - 1);
    return 1;
  }
  fd = moosk_open(moosk::strref("/tmp/d/f"), MOOSK_O_RDONLY);
  if (fd < 0) {
    moosk_printf("tmpfs: reopen: %ld\n", fd);
    return 1;
  }
  char buf[32] = {};
  long n = moosk_read(fd, buf, sizeof(buf));
  moosk_close(fd);
  if (n != (long)(sizeof(msg) - 1) ||
      moosk::strref(buf, (unsigned)n) != moosk::strref(msg, sizeof(msg) - 1)) {
    moosk_printf("tmpfs: read: n=%ld\n", n);
    return 1;
  }
  /* the 9p share must NOT see the tmpfs file: longest-prefix mount wins */
  if (moosk_stat(moosk::strref("/tmp/d/f2"), &st) == 0 ||
      moosk_open(moosk::strref("/nope"), MOOSK_O_RDONLY) != MOOSK_ENOENT) {
    moosk_puts("tmpfs: mount resolution wrong\n");
    return 1;
  }
  /* a segment below a regular file must not resolve to the file */
  if (moosk_stat(moosk::strref("/tmp/d/f/x"), &st) != MOOSK_ENOENT) {
    moosk_puts("tmpfs: path below a file resolved\n");
    return 1;
  }
  /* truncate: shrink, then grow with a zero-filled gap */
  fd = moosk_open(moosk::strref("/tmp/d/f"), MOOSK_O_RDWR);
  if (fd < 0) {
    moosk_printf("tmpfs: reopen-rw: %ld\n", fd);
    return 1;
  }
  if (moosk_truncate(fd, 5) || moosk_fstat(fd, &st) || st.size != 5 ||
      moosk_truncate(fd, 9) || moosk_seek(fd, 0, MOOSK_SEEK_SET) != 0) {
    moosk_printf("tmpfs: truncate: size %lu\n", st.size);
    return 1;
  }
  n = moosk_read(fd, buf, sizeof(buf));
  moosk_close(fd);
  if (n != 9 || moosk::strref(buf, 5) != moosk::strref("hello", 5) || buf[5] ||
      buf[6] || buf[7] || buf[8]) {
    moosk_printf("tmpfs: truncate read: n=%ld\n", n);
    return 1;
  }
  moosk_printf("tmpfs: truncate kept 5 of %ld bytes\n", n);
  /* an offset past the representable file size is a checked error, never a
   * silent truncation of the size or an allocation failure in the kernel */
  fd = moosk_open(moosk::strref("/tmp/d/f"), MOOSK_O_RDWR);
  if (fd < 0) {
    moosk_printf("tmpfs: reopen-big: %ld\n", fd);
    return 1;
  }
  long big = moosk_seek(fd, 0x100000000L, MOOSK_SEEK_SET);
  long wrc = big < 0 ? big : moosk_write(fd, "x", 1);
  moosk_close(fd);
  if (wrc != MOOSK_ENOSPC) {
    moosk_printf("tmpfs: huge offset: %ld\n", wrc);
    return 1;
  }
  moosk_puts("tmpfs: huge offset ENOSPC ok\n");
  moosk_puts("tmpfs: ok\n");
  return 0;
}

/* caps: the inherited mask allows spawn and thread_create; each dropped bit
 * denies its syscall with EPERM and the drop is irreversible. */
static int t_caps(int argc, const moosk::strref *argv) {
  (void)argc;
  long caps = moosk_cap_get();
  if (caps != MOOSK_CAP_ALL) {
    moosk_printf("caps: get=%ld (want %lu)\n", caps, MOOSK_CAP_ALL);
    return 1;
  }
  moosk_printf("caps: get=%ld\n", caps);
  /* spawn is allowed while we hold CAP_SPAWN */
  moosk::strref av[2] = {argv[0], moosk::strref("hello")};
  long id = moosk_spawn(argv[0], av, 2);
  if (id < 0) {
    moosk_printf("caps: spawn failed: %ld\n", id);
    return 1;
  }
  moosk_printf("caps: spawn id=%ld\n", id);
  moosk_printf("caps: wait=%ld\n", moosk_wait(id));
  /* irreversible drop: spawn must now fail with EPERM */
  if (moosk_cap_drop(MOOSK_CAP_SPAWN) !=
          (long)(MOOSK_CAP_ALL & ~MOOSK_CAP_SPAWN) ||
      moosk_spawn(argv[0], av, 2) != MOOSK_EPERM) {
    moosk_puts("caps: spawn not denied after drop\n");
    return 1;
  }
  moosk_puts("caps: spawn-denied=-1\n");
  if (moosk_cap_drop(MOOSK_CAP_THREAD) != 0 ||
      moosk_thread_create((void *)t_hello, 0, probe_stack_top(&caps)) !=
          MOOSK_EPERM) {
    moosk_puts("caps: thread not denied after drop\n");
    return 1;
  }
  moosk_puts("caps: thread-denied=-1\n");
  if (moosk_cap_get() != 0) {
    moosk_puts("caps: drop not irreversible\n");
    return 1;
  }
  moosk_puts("caps: ok\n");
  return 0;
}

/* echoline: uppercase one line from fd 3 to fd 4 (the spawn2 pipe child). */
static int t_echoline(void) {
  char line[64];
  int n = 0;
  for (;;) {
    char c = 0;
    if (moosk_read(3, &c, 1) != 1)
      break; /* EOF */
    if (c == '\n')
      break;
    if (n < (int)sizeof(line) - 1)
      line[n++] = c;
  }
  for (int i = 0; i < n; i++)
    if (line[i] >= 'a' && line[i] <= 'z')
      line[i] = (char)(line[i] - 'a' + 'A');
  line[n++] = '\n';
  if (moosk_write(4, line, (size_t)n) != n)
    return 1;
  return 0;
}

/* pipe: parent and spawn2 child exchange one line over two pipes (child fd3
 * = req read end, fd4 = resp write end); also write with no readers -> EPIPE.
 */
static int t_pipe(int argc, const moosk::strref *argv) {
  (void)argc;
  long req[2] = {-1, -1}, resp[2] = {-1, -1};
  long id = spawn_echoline(argv[0], req, resp);
  if (id < 0) {
    moosk_printf("pipe: echoline spawn failed: %ld\n", id);
    return 1;
  }
  char buf[16] = {};
  long n = moosk_read(resp[0], buf, sizeof(buf)); /* blocks for child */
  if (n != 5 || moosk::strref(buf, (unsigned)n) != "PING\n") {
    moosk_printf("pipe: read: n=%ld\n", n);
    return 1;
  }
  /* child exits -> its resp write end closes -> parent sees EOF */
  if (moosk_wait(id) != 0 || moosk_read(resp[0], buf, sizeof(buf)) != 0) {
    moosk_puts("pipe: no EOF after child exit\n");
    return 1;
  }
  moosk_close(req[0]);
  moosk_close(resp[0]);
  /* write with no read end open -> EPIPE */
  long p2[2] = {-1, -1};
  if (moosk_pipe(p2) || moosk_close(p2[0]) ||
      moosk_write(p2[1], "x", 1) != MOOSK_EPIPE) {
    moosk_puts("pipe: no EPIPE\n");
    return 1;
  }
  moosk_close(p2[1]);
  /* a pipe is a byte stream: no offset to seek, and ftruncate is not
   * applicable (POSIX says EINVAL, ESPIPE is lseek's error) */
  long p3[2] = {-1, -1};
  if (moosk_pipe(p3)) {
    moosk_puts("pipe: third pipe failed\n");
    return 1;
  }
  long sk = moosk_seek(p3[0], 0, MOOSK_SEEK_SET);
  long ske = moosk_seek(p3[1], 0, MOOSK_SEEK_END);
  long tr = moosk_truncate(p3[0], 0);
  moosk_close(p3[0]);
  moosk_close(p3[1]);
  if (sk != MOOSK_ESPIPE || ske != MOOSK_ESPIPE || tr != MOOSK_EINVAL) {
    moosk_printf("pipe: seek=%ld seek-end=%ld truncate=%ld\n", sk, ske, tr);
    return 1;
  }
  moosk_puts("pipe: ok\n");
  return 0;
}

/* dotted-quad parse (host byte order), like the kernel's net_parse_ipv4 */
static bool parse_ipv4(moosk::strref s, uint32_t *out) {
  uint32_t ip = 0;
  for (int part = 0; part < 4; part++) {
    uint32_t v = 0;
    unsigned i = 0;
    while (i < s.size() && s.data()[i] >= '0' && s.data()[i] <= '9') {
      if (i >= 3)
        return false;
      v = v * 10 + (uint32_t)(s.data()[i] - '0');
      i++;
    }
    if (!i || v > 255)
      return false;
    ip = (ip << 8) | v;
    if (part < 3) {
      if (i >= s.size() || s.data()[i] != '.')
        return false;
      s = moosk::strref(s.data() + i + 1, s.size() - i - 1);
    } else if (i != s.size()) {
      return false;
    }
  }
  *out = ip;
  return true;
}

/* decimal port 1..65535 (host byte order); false on any non-digit or overflow
 */
static bool parse_port(moosk::strref s, uint16_t *out) {
  uint32_t v = 0;
  if (!s.size())
    return false;
  for (unsigned i = 0; i < s.size(); i++) {
    if (s.data()[i] < '0' || s.data()[i] > '9')
      return false;
    v = v * 10 + (uint32_t)(s.data()[i] - '0');
    if (v > 0xffff)
      return false;
  }
  if (!v)
    return false;
  *out = (uint16_t)v;
  return true;
}

/* net-dial <ip> <port>: connect to the parent's loopback listener, send
 * ping-sock, expect pong-sock back. */
static int t_net_dial(int argc, const moosk::strref *argv) {
  uint32_t ip;
  uint16_t port = 0;
  if (argc < 4 || !parse_ipv4(argv[2], &ip) || !parse_port(argv[3], &port)) {
    moosk_puts("net-dial: bad address\n");
    return 1;
  }
  long fd = moosk_socket(MOOSK_AF_INET, MOOSK_SOCK_STREAM, MOOSK_IPPROTO_TCP);
  if (fd < 0) {
    moosk_printf("net-dial: socket: %ld\n", fd);
    return 1;
  }
  struct moosk_sockaddr_in addr = {
      .sin_family = MOOSK_AF_INET, .sin_port = port, .sin_addr = ip};
  long rc = moosk_connect(fd, &addr);
  if (rc) {
    moosk_printf("net-dial: connect: %ld\n", rc);
    return 1;
  }
  if (moosk_send(fd, "ping-sock", 9, 0) != 9) {
    moosk_puts("net-dial: send failed\n");
    return 1;
  }
  char buf[64] = {};
  long n = moosk_recv(fd, buf, sizeof(buf), 0);
  if (n != 9 || moosk::strref(buf, (unsigned)n) != "pong-sock") {
    moosk_printf("net-dial: recv: n=%ld\n", n);
    return 1;
  }
  moosk_close(fd);
  moosk_puts("net-dial: ok\n");
  return 0;
}

/* net <host-ip> <host-port> <loop-ip> <loop-port>: error legs, then the
 * in-guest loopback listen/accept leg, then a slirp host echo client leg. */
static int t_net(int argc, const moosk::strref *argv) {
  if (argc < 6) {
    moosk_puts("net: need <host-ip> <host-port> <loop-ip> <loop-port>\n");
    return 1;
  }
  uint32_t hip = 0, lip = 0;
  uint16_t hport = 0, lport = 0;
  if (!parse_ipv4(argv[2], &hip) || !parse_port(argv[3], &hport) ||
      !parse_ipv4(argv[4], &lip) || !parse_port(argv[5], &lport)) {
    moosk_puts("net: bad address\n");
    return 1;
  }

  /* error legs: bad args, unconnected socket, flags, bad/closed fds */
  char buf[64];
  if (moosk_socket(999, MOOSK_SOCK_STREAM, 0) != MOOSK_EINVAL ||
      moosk_socket(MOOSK_AF_INET, 999, 0) != MOOSK_EINVAL) {
    moosk_puts("net: bad socket args accepted\n");
    return 1;
  }
  long fd = moosk_socket(MOOSK_AF_INET, MOOSK_SOCK_STREAM, 0);
  if (fd < 0) {
    moosk_printf("net: socket: %ld\n", fd);
    return 1;
  }
  if (moosk_recv(fd, buf, 1, 0) != MOOSK_ENOTCONN ||
      moosk_send(fd, "x", 1, 0) != MOOSK_ENOTCONN ||
      moosk_send(fd, "x", 1, 1) != MOOSK_EINVAL ||
      moosk_recv(99, buf, 1, 0) != MOOSK_EBADF) {
    moosk_puts("net: err legs wrong\n");
    return 1;
  }
  struct moosk_sockaddr_in badfam = {
      .sin_family = 999, .sin_port = 1, .sin_addr = 0};
  if (moosk_bind(fd, &badfam) != MOOSK_EAFNOSUPPORT) {
    moosk_puts("net: bad family bind accepted\n");
    return 1;
  }
  struct moosk_sockaddr_in zeroport = {
      .sin_family = MOOSK_AF_INET, .sin_port = 0, .sin_addr = 0};
  if (moosk_bind(fd, &zeroport) != MOOSK_EINVAL) {
    moosk_puts("net: port 0 bind accepted\n");
    return 1;
  }
  /* a socket is a stream too: seek is ESPIPE, ftruncate is EINVAL */
  long sk = moosk_seek(fd, 0, MOOSK_SEEK_SET);
  long tr = moosk_truncate(fd, 0);
  if (sk != MOOSK_ESPIPE || tr != MOOSK_EINVAL) {
    moosk_printf("net: seek=%ld truncate=%ld\n", sk, tr);
    return 1;
  }
  moosk_close(fd);
  if (moosk_recv(fd, buf, 1, 0) != MOOSK_EBADF) {
    moosk_puts("net: closed fd not EBADF\n");
    return 1;
  }
  moosk_puts("net: err ok\n");

  /* loopback leg: listen, spawn the dialer child, accept, exchange one
   * message each way — entirely in-guest, deterministic */
  long ls = moosk_socket(MOOSK_AF_INET, MOOSK_SOCK_STREAM, 0);
  struct moosk_sockaddr_in laddr = {
      .sin_family = MOOSK_AF_INET, .sin_port = lport, .sin_addr = 0};
  if (ls < 0 || moosk_bind(ls, &laddr) || moosk_listen(ls, 1)) {
    moosk_puts("net: listen setup failed\n");
    return 1;
  }
  moosk_puts("net: listen ok\n");
  moosk::strref av[4] = {argv[0], moosk::strref("net-dial"), argv[4], argv[5]};
  long id = moosk_spawn(argv[0], av, 4);
  if (id < 0) {
    moosk_printf("net: spawn: %ld\n", id);
    return 1;
  }
  struct moosk_sockaddr_in peer = {};
  long afd = moosk_accept(ls, &peer);
  if (afd < 0) {
    moosk_printf("net: accept: %ld\n", afd);
    return 1;
  }
  /* one printf: a multi-part line can interleave with the child's output */
  moosk_printf("net: accept fd=%ld peer=%u.%u.%u.%u:%u\n", afd,
               (peer.sin_addr >> 24) & 0xff, (peer.sin_addr >> 16) & 0xff,
               (peer.sin_addr >> 8) & 0xff, peer.sin_addr & 0xff,
               peer.sin_port);
  long n = moosk_recv(afd, buf, sizeof(buf), 0);
  if (n != 9 || moosk::strref(buf, (unsigned)n) != "ping-sock") {
    moosk_printf("net: loop recv: n=%ld\n", n);
    return 1;
  }
  moosk_printf("net: loop recv %ld: %v\n", n, moosk::strarg{buf, (unsigned)n});
  if (moosk_send(afd, "pong-sock", 9, 0) != 9) {
    moosk_puts("net: loop send failed\n");
    return 1;
  }
  if (moosk_wait(id) != 0) {
    moosk_puts("net: dial child failed\n");
    return 1;
  }
  moosk_close(afd);
  moosk_close(ls);
  moosk_puts("net: loop ok\n");

  /* client leg: connect to the slirp host echo server, send + recv echo */
  long cs = moosk_socket(MOOSK_AF_INET, MOOSK_SOCK_STREAM, 0);
  struct moosk_sockaddr_in haddr = {
      .sin_family = MOOSK_AF_INET, .sin_port = hport, .sin_addr = hip};
  if (cs < 0 || moosk_connect(cs, &haddr)) {
    moosk_puts("net: connect failed\n");
    return 1;
  }
  moosk_puts("net: connect ok\n");
  struct moosk_pollfd pfd = {
      .fd = (int32_t)cs, .events = MOOSK_POLLOUT, .revents = 0};
  long prc = moosk_poll(&pfd, 1, 0);
  if (prc != 1 || !(pfd.revents & MOOSK_POLLOUT)) {
    moosk_printf("net: poll-out: rc=%ld revents=%x\n", prc, pfd.revents);
    return 1;
  }
  moosk_puts("net: poll-out ok\n");
  if (moosk_send(cs, "hello-sock", 10, 0) != 10) {
    moosk_puts("net: client send failed\n");
    return 1;
  }
  n = moosk_recv(cs, buf, sizeof(buf), 0);
  if (n != 10 || moosk::strref(buf, (unsigned)n) != "hello-sock") {
    moosk_printf("net: client recv: n=%ld\n", n);
    return 1;
  }
  moosk_printf("net: client recv %ld: %v\n", n,
               moosk::strarg{buf, (unsigned)n});
  moosk_close(cs);
  moosk_puts("net: client ok\n");
  moosk_puts("net: ok\n");
  return 0;
}

static int t_config(void);
static int t_env(void);

/* badptr: every pointer-taking syscall must EFAULT outside the user VA
 * window (the kernel map is shared into task spaces). */
static int t_badptr(void) {
  char buf[64];
  struct moosk_stat st = {};
  const char *low = (const char *)0x1000; /* below the user window */
  const char *high = (const char *)-4096; /* above it (wraps) */
  struct {
    const char *what;
    long rc;
  } bad[] = {
      {"write-low", moosk_write(1, low, 4)},
      {"write-high", moosk_write(1, high, 4)},
      {"read", moosk_read(3, (char *)low, 4)},
      {"open", moosk_open(moosk::strref(low, 4), MOOSK_O_RDONLY)},
      {"mkdir", moosk_mkdir(moosk::strref(high, 4))},
      {"unlink", moosk_unlink(moosk::strref(low, 4))},
      {"rename", moosk_rename(moosk::strref(low, 4), moosk::strref(high, 4))},
      {"chdir", moosk_chdir(moosk::strref(low, 4))},
      {"getcwd", moosk_getcwd((char *)low, sizeof(buf))},
      {"stat", moosk_stat(moosk::strref(low, 4), &st)},
      {"fstat-bad", moosk_fstat(3, (struct moosk_stat *)low)},
      {"env-get", moosk_env_get(moosk::strref(low, 4), buf, sizeof(buf))},
      {"env-set", moosk_env_set(moosk::strref(low, 4), "x")},
      {"env-list", moosk_env_list((char *)high, 8)},
      {"config-get", moosk_config_get(moosk::strref(low, 4), buf, sizeof(buf))},
      {"config-set", moosk_config_set(moosk::strref(low, 4), "1")},
      {"futex-wait", moosk_futex_wait((volatile uint32_t *)low, 0, 0)},
      {"futex-wake", moosk_futex_wake((volatile uint32_t *)high, 1)},
      {"thread-create",
       moosk_thread_create((void *)low, 0, probe_stack_top(&st))},
      {"pipe", moosk_pipe((long *)low)},
      {"bind-bad", moosk_bind(3, (const struct moosk_sockaddr_in *)low)},
      {"connect-bad", moosk_connect(3, (const struct moosk_sockaddr_in *)low)},
      {"accept-bad", moosk_accept(3, (struct moosk_sockaddr_in *)high)},
      {"send-bad", moosk_send(3, low, 4, 0)},
      {"recv-bad", moosk_recv(3, (char *)high, 4, 0)},
  };
  for (unsigned i = 0; i < sizeof(bad) / sizeof(bad[0]); i++) {
    if (bad[i].rc != MOOSK_EFAULT) {
      moosk_printf("badptr: %s: rc=%ld (want %d)\n", bad[i].what, bad[i].rc,
                   MOOSK_EFAULT);
      return 1;
    }
  }
  moosk_puts("badptr: ok\n");
  return 0;
}

/* %v emits exactly len bytes, so a moosk::string prints with no copy. */
static int t_printf(void) {
  moosk::string s("hello world");
  moosk_printf("printf: full=[%v] slice=[%v] empty=[%v]\n", s.arg(),
               s.slice(6).arg(), moosk::string().arg());
  return 0;
}

/* listing scratch: names are sorted, so the transcript never depends on the
 * backend's readdir order */
#define LS_MAX 8
#define LS_NAME_CAP 32

static int step_fail(const char *what, long rc) {
  moosk_printf("step failed: %s: %ld\n", what, rc);
  return 1;
}

/* open + read a whole file into buf; returns the byte count or a negative
 * errno (the fd is closed either way) */
static long slurp(moosk::strref path, char *buf, size_t cap) {
  long fd = moosk_open(path, MOOSK_O_RDONLY);
  if (fd < 0)
    return fd;
  long n = moosk_read(fd, buf, cap);
  moosk_close(fd);
  return n;
}

/* join a path piece onto base with one '/'; the strref points into out */
static moosk::strref path_join(moosk::string &out, moosk::strref base,
                               moosk::strref name) {
  out.clear();
  out.push(base);
  out.push('/');
  out.push(name);
  return out.ref();
}

/* read every entry name into names[], sorted by insertion sort; returns the
 * count or a negative errno */
static long dir_names(moosk::strref dir, char names[LS_MAX][LS_NAME_CAP]) {
  long fd = moosk_open(dir, MOOSK_O_RDONLY | MOOSK_O_DIRECTORY);
  if (fd < 0)
    return fd;
  uint64_t cookie = 0;
  long n = 0;
  for (;;) {
    if (n >= LS_MAX) { /* the fixture dirs are small: loud, never silent */
      moosk_close(fd);
      return MOOSK_ENOSPC;
    }
    long len = moosk_readdir(fd, &cookie, names[n], LS_NAME_CAP - 1);
    if (len < 0) {
      moosk_close(fd);
      return len;
    }
    if (!len)
      break;
    names[n][len] = '\0';
    for (long i = n; i > 0 && strcmp(names[i - 1], names[i]) > 0; i--) {
      char tmp[LS_NAME_CAP];
      memcpy(tmp, names[i], LS_NAME_CAP);
      memcpy(names[i], names[i - 1], LS_NAME_CAP);
      memcpy(names[i - 1], tmp, LS_NAME_CAP);
    }
    n++;
  }
  moosk_close(fd);
  return n;
}

/* one line per listing: "<label> [a b c]" */
static void print_names(moosk::strref label, char names[LS_MAX][LS_NAME_CAP],
                        long n) {
  moosk::string line(label);
  line.push(" [");
  for (long i = 0; i < n; i++) {
    if (i)
      line.push(' ');
    line.push(names[i], (unsigned)strlen(names[i]));
  }
  line.push(']');
  moosk_printf("%v\n", line.arg());
}

/* fs-rw <dir>: the writable-VFS contract (create, write, seek/fstat, readdir,
 * rename, unlink, truncate) with 8.3-safe names so every backend agrees. */
static int t_fs_rw(int argc, const moosk::strref *argv) {
  if (argc < 3) {
    moosk_puts("fs-rw: need a directory\n");
    return 1;
  }
  const moosk::strref base = argv[2];
  static const char payload[] = "hello fs";
  constexpr long payload_len = (long)(sizeof(payload) - 1);
  moosk::string dir, file, moved;
  struct moosk_stat st = {};
  char buf[32] = {};

  long rc = moosk_mkdir(path_join(dir, base, "D"));
  if (rc)
    return step_fail("mkdir", rc);
  moosk_puts("fs: mkdir ok\n");

  long fd = moosk_open(path_join(file, dir.ref(), "F.TXT"),
                       MOOSK_O_CREAT | MOOSK_O_RDWR);
  if (fd < 0)
    return step_fail("create", fd);
  if (moosk_write(fd, payload, (size_t)payload_len) != payload_len)
    return step_fail("write", -1);
  if (moosk_fstat(fd, &st) || st.size != (uint64_t)payload_len)
    return step_fail("fstat", (long)st.size);
  moosk_printf("fs: fstat size %lu\n", st.size);

  if (moosk_seek(fd, 0, MOOSK_SEEK_SET) != 0)
    return step_fail("seek-set", -1);
  long n = moosk_read(fd, buf, sizeof(buf));
  if (n != payload_len || moosk::strref(buf, (unsigned)n) != payload)
    return step_fail("read-back", n);
  moosk_printf("fs: read [%v]\n", moosk::strarg{buf, (unsigned)n});

  /* append past the old EOF: SEEK_END needs a working fstat */
  if (moosk_seek(fd, 0, MOOSK_SEEK_END) != payload_len)
    return step_fail("seek-end", -1);
  if (moosk_write(fd, "!", 1) != 1)
    return step_fail("append", -1);
  moosk_close(fd);

  if (moosk_stat(file.ref(), &st) || st.size != (uint64_t)payload_len + 1 ||
      (st.mode & MOOSK_S_IFDIR))
    return step_fail("stat", (long)st.size);
  moosk_printf("fs: stat size %lu\n", st.size);

  n = slurp(file.ref(), buf, sizeof(buf));
  if (n != payload_len + 1)
    return step_fail("reread", n);
  moosk_printf("fs: reread [%v]\n", moosk::strarg{buf, (unsigned)n});

  char names[LS_MAX][LS_NAME_CAP];
  long cnt = dir_names(dir.ref(), names);
  if (cnt != 1)
    return step_fail("readdir", cnt);
  print_names("fs: ls", names, cnt);

  moosk::strref movedref = path_join(moved, dir.ref(), "G.TXT");
  if (moosk_rename(file.ref(), movedref))
    return step_fail("rename", -1);
  moosk_puts("fs: rename ok\n");
  if (moosk_stat(file.ref(), &st) != MOOSK_ENOENT)
    return step_fail("old name survived rename", 0);
  n = slurp(movedref, buf, sizeof(buf));
  if (n != payload_len + 1)
    return step_fail("renamed content", n);
  moosk_printf("fs: moved [%v]\n", moosk::strarg{buf, (unsigned)n});

  long urc = moosk_unlink(movedref);
  if (urc)
    return step_fail("unlink", urc);
  if (moosk_unlink(movedref) != MOOSK_ENOENT ||
      moosk_open(movedref, MOOSK_O_RDONLY) != MOOSK_ENOENT)
    return step_fail("unlinked name still resolves", 0);
  moosk_puts("fs: unlink ok\n");

  fd = moosk_open(path_join(file, dir.ref(), "S.TXT"),
                  MOOSK_O_CREAT | MOOSK_O_WRONLY);
  if (fd < 0)
    return step_fail("create-sub", fd);
  if (moosk_write(fd, "sub", 3) != 3)
    return step_fail("write-sub", -1);
  moosk_close(fd);
  cnt = dir_names(dir.ref(), names);
  if (cnt != 1)
    return step_fail("readdir-sub", cnt);
  print_names("fs: ls-d", names, cnt);

  /* truncate: shrink, grow (the new bytes must read as zeros) and a mid-file
   * cut, all through the fd (the path form goes through moos_fs_truncate in
   * the shell instead) */
  moosk::string tr;
  fd = moosk_open(path_join(tr, dir.ref(), "T.TXT"),
                  MOOSK_O_CREAT | MOOSK_O_RDWR);
  if (fd < 0)
    return step_fail("create-trunc", fd);
  if (moosk_write(fd, "hello fs!", 9) != 9)
    return step_fail("write-trunc", -1);
  if (moosk_truncate(fd, 5))
    return step_fail("truncate-shrink", -1);
  if (moosk_fstat(fd, &st) || st.size != 5)
    return step_fail("truncate-shrink-size", (long)st.size);
  moosk_printf("fs: truncate shrank to %lu\n", st.size);
  /* truncate leaves the offset alone: rewind and read the head back */
  if (moosk_seek(fd, 0, MOOSK_SEEK_SET) != 0)
    return step_fail("seek-after-truncate", -1);
  n = moosk_read(fd, buf, sizeof(buf));
  if (n != 5)
    return step_fail("read-after-shrink", n);
  moosk_printf("fs: truncated [%v]\n", moosk::strarg{buf, (unsigned)n});
  if (moosk_truncate(fd, 12))
    return step_fail("truncate-grow", -1);
  if (moosk_seek(fd, 0, MOOSK_SEEK_SET) != 0)
    return step_fail("seek-after-grow", -1);
  n = moosk_read(fd, buf, sizeof(buf));
  if (n != 12)
    return step_fail("read-after-grow", n);
  for (long i = 5; i < 12; i++)
    if (buf[i])
      return step_fail("truncate-grow gap not zero", i);
  moosk_printf("fs: grew to %ld\n", n);
  if (moosk_truncate(fd, 3))
    return step_fail("truncate-mid", -1);
  if (moosk_truncate(fd, -1) != MOOSK_EINVAL) /* rejected before the fd */
    return step_fail("truncate negative size", -1);
  moosk_close(fd);
  if (moosk_stat(tr.ref(), &st) || st.size != 3)
    return step_fail("stat-after-mid-truncate", (long)st.size);
  n = slurp(tr.ref(), buf, sizeof(buf));
  if (n != 3)
    return step_fail("reread-after-mid-truncate", n);
  moosk_printf("fs: mid cut [%v]\n", moosk::strarg{buf, (unsigned)n});
  /* error legs: a dead fd and a directory */
  if (moosk_truncate(999, 0) != MOOSK_EBADF)
    return step_fail("truncate bad fd", -1);
  long dfd = moosk_open(dir.ref(), MOOSK_O_RDONLY | MOOSK_O_DIRECTORY);
  if (dfd < 0)
    return step_fail("open-dir-trunc", dfd);
  long drc = moosk_truncate(dfd, 0);
  moosk_close(dfd);
  if (drc != MOOSK_EISDIR)
    return step_fail("truncate dir", drc);
  moosk_puts("fs: truncate errors ok\n");
  /* open modes are per fd: writing or truncating a read-only fd and reading
   * a write-only one fail instead of reaching the backend */
  fd = moosk_open(tr.ref(), MOOSK_O_RDONLY);
  if (fd < 0)
    return step_fail("open-ro", fd);
  if (moosk_write(fd, "x", 1) != MOOSK_EBADF)
    return step_fail("write on a read-only fd", -1);
  if (moosk_truncate(fd, 0) != MOOSK_EINVAL)
    return step_fail("truncate on a read-only fd", -1);
  if (moosk_read(fd, buf, sizeof(buf)) != 3)
    return step_fail("read on a read-only fd", -1);
  moosk_close(fd);
  fd = moosk_open(tr.ref(), MOOSK_O_WRONLY);
  if (fd < 0)
    return step_fail("open-wo", fd);
  if (moosk_read(fd, buf, sizeof(buf)) != MOOSK_EBADF)
    return step_fail("read on a write-only fd", -1);
  if (moosk_write(fd, "Z", 1) != 1) /* now "Zel": 1-byte overwrite */
    return step_fail("write on a write-only fd", -1);
  moosk_close(fd);
  /* 3 (RDWR|WRONLY) is not an access mode: rejected at open */
  if (moosk_open(tr.ref(), MOOSK_O_RDWR | MOOSK_O_WRONLY) != MOOSK_EINVAL)
    return step_fail("open with access mode 3", -1);
  moosk_puts("fs: open modes ok\n");
  if (moosk_unlink(tr.ref()))
    return step_fail("unlink-trunc", -1);

  moosk_puts("fs: ok\n");
  return 0;
}

/* fs-ro <dir>: the read-only-VFS contract (ISO9660 fixture layout): reads,
 * stat and readdir work, every write op is EROFS. */
static int t_fs_ro(int argc, const moosk::strref *argv) {
  if (argc < 3) {
    moosk_puts("fs-ro: need a directory\n");
    return 1;
  }
  const moosk::strref base = argv[2];
  moosk::string file, sub, leaf, fresh;
  struct moosk_stat st = {};
  char buf[64] = {};

  long fd = moosk_open(path_join(file, base, "HELLO.TXT"), MOOSK_O_RDONLY);
  if (fd < 0)
    return step_fail("open", fd);
  if (moosk_fstat(fd, &st) || !st.size || (st.mode & MOOSK_S_IFDIR))
    return step_fail("fstat", (long)st.size);
  moosk_printf("fs-ro: fstat size %lu\n", st.size);
  long n = moosk_read(fd, buf, sizeof(buf));
  if (n <= 0)
    return step_fail("read", n);
  moosk_printf("fs-ro: read [%v]\n", moosk::strarg{buf, (unsigned)n});
  /* positioned read: seek into the middle and read the tail */
  if (moosk_seek(fd, 7, MOOSK_SEEK_SET) != 7)
    return step_fail("seek", -1);
  n = moosk_read(fd, buf, sizeof(buf));
  moosk_close(fd);
  if (n <= 0)
    return step_fail("tail", n);
  moosk_printf("fs-ro: tail [%v]\n", moosk::strarg{buf, (unsigned)n});

  char names[LS_MAX][LS_NAME_CAP];
  long cnt = dir_names(base, names);
  if (cnt != 2)
    return step_fail("readdir", cnt);
  print_names("fs-ro: ls", names, cnt);
  cnt = dir_names(path_join(sub, base, "DOCS"), names);
  if (cnt != 1)
    return step_fail("readdir-sub", cnt);
  print_names("fs-ro: ls-docs", names, cnt);
  fd = moosk_open(path_join(leaf, sub.ref(), "A.TXT"), MOOSK_O_RDONLY);
  if (fd < 0)
    return step_fail("open-docs", fd);
  n = moosk_read(fd, buf, sizeof(buf));
  moosk_close(fd);
  moosk_printf("fs-ro: docs [%v]\n", moosk::strarg{buf, (unsigned)n});

  moosk::strref freshref = path_join(fresh, base, "X.TXT");
  if (moosk_open(freshref, MOOSK_O_CREAT | MOOSK_O_WRONLY) != MOOSK_EROFS ||
      moosk_mkdir(freshref) != MOOSK_EROFS ||
      moosk_unlink(file.ref()) != MOOSK_EROFS ||
      moosk_rename(file.ref(), freshref) != MOOSK_EROFS)
    return step_fail("read-only fs accepted a write op", 0);
  /* a read-only fd has no write access (EINVAL) and a writable one on a
   * read-only fs gets the fs error (EROFS) from both write and truncate */
  fd = moosk_open(file.ref(), MOOSK_O_RDONLY);
  if (fd < 0)
    return step_fail("reopen", fd);
  long trc = moosk_truncate(fd, 0);
  moosk_close(fd);
  if (trc != MOOSK_EINVAL)
    return step_fail("truncate on a read-only fd", trc);
  fd = moosk_open(file.ref(), MOOSK_O_RDWR);
  if (fd < 0)
    return step_fail("reopen-rw", fd);
  trc = moosk_truncate(fd, 0);
  long wrc = moosk_write(fd, "x", 1);
  moosk_close(fd);
  if (wrc != MOOSK_EROFS)
    return step_fail("write on a read-only fs", wrc);
  if (trc != MOOSK_EROFS)
    return step_fail("truncate on a read-only fs", trc);
  moosk_puts("fs-ro: write ops EROFS ok\n");
  moosk_puts("fs-ro: ok\n");
  return 0;
}

/* scheduler workout, no wall-clock sleep: a pipe token chain orders tasks
 * and a futex ticket handoff orders threads. */

#define HOP_TASKS 3  /* spawned tasks in the pipe token chain */
#define HOP_ROUNDS 3 /* token rounds through the whole chain */
#define TICKET_THREADS 3

static volatile uint32_t ticket; /* whose turn it is in the handoff */
static moosk::Mutex counter_lock;
static volatile uint32_t counter;

/* one link of the token chain: fd 3 = token in, fd 4 = token out, 'Q' ends
 * it and still passes on, so the parent sees it out of the last link */
static int t_task_hop(int argc, const moosk::strref *argv) {
  if (argc < 3) {
    moosk_puts("task-hop: need an id\n");
    return 1;
  }
  for (;;) {
    char c = 0;
    if (moosk_read(3, &c, 1) != 1)
      return 1; /* EOF: a link closer to us died */
    if (c != 'Q')
      moosk_printf("tasks: hop %v\n", argv[2].arg());
    if (moosk_write(4, &c, 1) != 1)
      return 1;
    if (c == 'Q')
      return 0;
  }
}

/* the token chain parent -> task0 -> ... -> taskN-1 -> parent; the fd table
 * has five slots, so each link closes its copy once spawn2 has dup'd it. */
static int task_chain(const moosk::strref *self) {
  static const moosk::strref hop_ids[HOP_TASKS] = {"0", "1", "2"};
  long task[HOP_TASKS];
  long seed[2];
  if (moosk_pipe(seed))
    return step_fail("chain seed pipe", -1);
  long in = seed[0]; /* read end of the link into the next task */
  for (int i = 0; i < HOP_TASKS; i++) {
    long out[2];
    if (moosk_pipe(out))
      return step_fail("chain pipe", -1);
    moosk::strref av[3] = {*self, moosk::strref("task-hop"), hop_ids[i]};
    struct moosk_spawn2_args sa = {av, 3, in, out[1]};
    long id = moosk_spawn2(*self, &sa);
    if (id < 0)
      return step_fail("chain spawn", id);
    task[i] = id;
    moosk_close(in); /* the child holds its own copy now */
    moosk_close(out[1]);
    in = out[0];
  }
  /* one token in flight at a time: a round is over when the token comes
   * back out of the last link, so the printed order IS the chain order */
  for (int r = 0; r < HOP_ROUNDS; r++) {
    if (moosk_write(seed[1], "H", 1) != 1)
      return step_fail("chain token", -1);
    char c = 0;
    long n = moosk_read(in, &c, 1);
    if (n != 1 || c != 'H')
      return step_fail("chain round", n);
  }
  if (moosk_write(seed[1], "Q", 1) != 1)
    return step_fail("chain stop", -1);
  moosk_close(seed[1]);
  char c = 0;
  long n = moosk_read(in, &c, 1);
  if (n != 1 || c != 'Q')
    return step_fail("chain tail", n);
  moosk_close(in);
  for (int i = 0; i < HOP_TASKS; i++)
    if (moosk_wait(task[i]) != 0)
      return step_fail("chain join", -1);
  moosk_puts("tasks: chain done\n");
  return 0;
}

/* thread i runs only while `ticket` == i, fixing the order the scheduler
 * cannot */
static void ticket_thread(uint64_t id) {
  for (;;) {
    uint32_t cur = __atomic_load_n(&ticket, __ATOMIC_ACQUIRE);
    if (cur == (uint32_t)id)
      break;
    moosk_futex_wait(&ticket, cur, 0); /* EAGAIN once the value moved */
  }
  moosk_printf("tasks: turn %lu\n", (unsigned long)id);
  counter_lock.lock();
  counter = counter + 1;
  counter_lock.unlock();
  __atomic_store_n(&ticket, (uint32_t)id + 1, __ATOMIC_RELEASE);
  moosk_futex_wake(&ticket, -1);
  moosk_exit(0);
}

static int t_tasks(int argc, const moosk::strref *argv) {
  (void)argc;
  int rc = task_chain(&argv[0]);
  if (rc)
    return rc;
  char *stacks =
      (char *)moosk_mmap(NULL, TICKET_THREADS * THREAD_STACK_BYTES,
                         MOOSK_PROT_READ | MOOSK_PROT_WRITE, MOOSK_MAP_ANON);
  if ((long)stacks <= 0)
    return step_fail("mmap stacks", (long)stacks);
  long thread[TICKET_THREADS];
  for (long i = 0; i < TICKET_THREADS; i++) {
    char *top = stacks + (i + 1) * THREAD_STACK_BYTES;
    thread[i] = moosk_thread_create((void *)ticket_thread, (uint64_t)i, top);
    if (thread[i] < 0)
      return step_fail("thread create", thread[i]);
  }
  for (long i = 0; i < TICKET_THREADS; i++)
    if (moosk_wait(thread[i]) != 0)
      return step_fail("thread join", -1);
  moosk_printf("tasks: futex handoff done counter=%lu\n",
               (unsigned long)counter);
  if (counter != TICKET_THREADS)
    return step_fail("mutex counter", (long)counter);
  moosk_puts("tasks: ok\n");
  return 0;
}

extern "C" int main(int argc, const moosk::strref *argv) {
  if (argc < 2) {
    moosk_puts("tests: need a subcommand "
               "(hello|cat|mkdir|pwd|stat|mm|poll|config|env|badptr|printf|"
               "spawn|mutex|threads|tmpfs|caps|pipe|net|net-dial|fs-rw|fs-ro|"
               "tasks|task-hop)\n");
    return 1;
  }
  if (argv[1] == "hello")
    return t_hello();
  if (argv[1] == "cat")
    return t_cat(argc, argv);
  if (argv[1] == "mkdir")
    return t_mkdir(argc, argv);
  if (argv[1] == "pwd")
    return t_pwd();
  if (argv[1] == "stat")
    return t_stat(argc, argv);
  if (argv[1] == "mm")
    return t_mm();
  if (argv[1] == "poll")
    return t_poll(argc, argv);
  if (argv[1] == "config")
    return t_config();
  if (argv[1] == "env")
    return t_env();
  if (argv[1] == "badptr")
    return t_badptr();
  if (argv[1] == "printf")
    return t_printf();
  if (argv[1] == "spawn")
    return t_spawn(argc, argv);
  if (argv[1] == "mutex")
    return t_mutex();
  if (argv[1] == "threads")
    return t_threads();
  if (argv[1] == "tmpfs")
    return t_tmpfs();
  if (argv[1] == "caps")
    return t_caps(argc, argv);
  if (argv[1] == "pipe")
    return t_pipe(argc, argv);
  if (argv[1] == "echoline")
    return t_echoline();
  if (argv[1] == "net")
    return t_net(argc, argv);
  if (argv[1] == "net-dial")
    return t_net_dial(argc, argv);
  if (argv[1] == "fs-rw")
    return t_fs_rw(argc, argv);
  if (argv[1] == "fs-ro")
    return t_fs_ro(argc, argv);
  if (argv[1] == "tasks")
    return t_tasks(argc, argv);
  if (argv[1] == "task-hop")
    return t_task_hop(argc, argv);
  moosk_puts("tests: unknown subcommand\n");
  return 1;
}

/* get `name` into buf, 0 when it holds `want` */
static int config_expect(moosk::strref name, moosk::strref want) {
  char buf[32] = {}; /* the syscall fills it; the analyzer cannot see that */
  long n = moosk_config_get(name, buf, sizeof(buf));
  if (n < 0 || moosk::strref(buf, (unsigned)n) != want) {
    moosk_printf("config: %v: expected %v, got %v (rc %ld)\n", name.arg(),
                 want.arg(), moosk::strref(buf, n > 0 ? (unsigned)n : 0).arg(),
                 n);
    return 1;
  }
  return 0;
}

/* set `name` and require `rc` */
static int config_set_rc(moosk::strref name, moosk::strref value, long rc) {
  long got = moosk_config_set(name, value);
  if (got != rc) {
    moosk_printf("config: set %v=%v: expected rc %ld, got %ld\n", name.arg(),
                 value.arg(), rc, got);
    return 1;
  }
  return 0;
}

static int t_config(void) {
  /* every runtime knob is gettable; the defaults come from the dhall config */
  if (config_expect("sched.tick_ms", "10") ||
      config_expect("sched.stall_ms", "5000") ||
      config_expect("net.tcp_keepalive_ms", "0") ||
      config_expect("net.tcp_timeout_ms", "0") ||
      config_expect("net.tcp_wait_ms", "5000"))
    return 1;

  /* out of range, unknown names and read-only knobs must fail cleanly: a
   * CONFIG_SET may never wedge the kernel (no 0 ms tick, no 0 ms wait) */
  if (config_set_rc("sched.tick_ms", "0", MOOSK_ERANGE) ||
      config_set_rc("sched.tick_ms", "999", MOOSK_ERANGE) ||
      config_set_rc("sched.stall_ms", "600001", MOOSK_ERANGE) ||
      config_set_rc("net.tcp_wait_ms", "9", MOOSK_ERANGE) ||
      config_set_rc("net.tcp_keepalive_ms", "3600001", MOOSK_ERANGE) ||
      config_set_rc("net.arp_ms", "60001", MOOSK_ERANGE) ||
      config_set_rc("nope.nada", "1", MOOSK_ENOENT) ||
      /* compile-time limits are read-only */
      config_set_rc("fs.pipe_size", "1", MOOSK_EPERM))
    return 1;

  /* a set is visible from the next get, in the kernel and across tasks */
  if (config_set_rc("sched.tick_ms", "5", 0) ||
      config_expect("sched.tick_ms", "5") ||
      config_set_rc("sched.tick_ms", "10", 0) ||
      config_set_rc("net.tcp_keepalive_ms", "30000", 0) ||
      config_expect("net.tcp_keepalive_ms", "30000") ||
      config_set_rc("net.tcp_keepalive_ms", "0", 0) ||
      config_set_rc("sched.stall_ms", "0", 0) ||
      config_set_rc("sched.stall_ms", "5000", 0))
    return 1;
  moosk_puts("config: ok\n");
  return 0;
}

/* a key and a value with no fixed length cap */
static constexpr moosk::strref env_long_key =
    "MOOSK_TEST_LONG_KEY_ABCDEFGHIJKLMNOP";
static constexpr moosk::strref env_long_val =
    "012345678901234567890123456789012345678901234567890123456789"
    "012345678901234567890123456789012345678901234567890123456789";

/* walk the [u16 key_len][u16 val_len][key][val] entries of moosk_env_list */
static bool env_list_has(const char *list, size_t len, moosk::strref key,
                         moosk::strref val) {
  size_t off = 0;
  while (off + 4 <= len) {
    unsigned klen =
        (unsigned char)list[off] | ((unsigned char)list[off + 1] << 8);
    unsigned vlen =
        (unsigned char)list[off + 2] | ((unsigned char)list[off + 3] << 8);
    off += 4;
    if (off + klen + vlen > len)
      return false;
    if (moosk::strref(list + off, klen) == key &&
        moosk::strref(list + off + klen, vlen) == val)
      return true;
    off += klen + vlen;
  }
  return false;
}

/* env: per-task key/value config; MOOSK_TEST_ENV must be inherited from the
 * shell, LOCAL is set here. */
static int t_env(void) {
  char val[256] = {};
  long rc = moosk_env_get("MOOSK_TEST_ENV", val, sizeof(val));
  if (rc < 0 || moosk::strref(val, (unsigned)rc) != "inherited-ok") {
    moosk_printf("env: inherit failed rc=%ld\n", rc);
    return 1;
  }
  if (moosk_env_set("LOCAL", "42") ||
      moosk_env_get("LOCAL", val, sizeof(val)) != 2 ||
      moosk::strref(val, 2) != "42" ||
      moosk_env_get("NOPE", val, sizeof(val)) != MOOSK_ENOENT) {
    moosk_puts("env: set/get failed\n");
    return 1;
  }
  /* no key/value length cap: both are owning strings */
  if (moosk_env_set(env_long_key, env_long_val) ||
      moosk_env_get(env_long_key, val, sizeof(val)) !=
          (long)env_long_val.size() ||
      moosk::strref(val, env_long_val.size()) != env_long_val) {
    moosk_puts("env: long key/value failed\n");
    return 1;
  }
  char list[1024];
  rc = moosk_env_list(list, sizeof(list));
  /* entries are [u16 key_len][u16 val_len][key][val], no NULs anywhere */
  if (rc <= 0 ||
      !env_list_has(list, (size_t)rc, "MOOSK_TEST_ENV", "inherited-ok") ||
      !env_list_has(list, (size_t)rc, "LOCAL", "42") ||
      !env_list_has(list, (size_t)rc, env_long_key, env_long_val)) {
    moosk_printf("env: list failed rc=%ld\n", rc);
    return 1;
  }
  /* a NULL/zero-length value removes the key (also from a user task) */
  if (moosk_env_set("LOCAL", moosk::strref()) ||
      moosk_env_get("LOCAL", val, sizeof(val)) != MOOSK_ENOENT) {
    moosk_puts("env: remove failed\n");
    return 1;
  }
  /* removing an absent key is ENOENT, not a silent success */
  if (moosk_env_set("LOCAL", moosk::strref()) != MOOSK_ENOENT) {
    moosk_puts("env: remove of absent key failed\n");
    return 1;
  }
  moosk_puts("env: ok\n");
  return 0;
}
