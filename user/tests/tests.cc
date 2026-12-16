/* moosk userspace test driver: one binary, subcommand via argv[1].
 *   tests hello            - write to stdout, exit 0
 *   tests cat <path>...   - open + read + write loop
 *   tests mkdir <path>    - moosk_mkdir
 *   tests pwd             - moosk_getcwd
 *   tests stat <path>     - moosk_stat (size + dir bit)
 *   tests mm              - anonymous mmap + mmap-backed malloc
 *   tests poll            - poll/ppoll: POLLNVAL, stdin timeout, POLLOUT,
 *                           pipe read woken by a child writer, ppoll multi-fd
 *   tests printf          - %v length-prefixed string conversion
 *   tests spawn <path>... - moosk_spawn + moosk_wait on another user ELF
 *   tests mutex           - futex syscalls + moosk::Mutex/Condvar
 *   tests threads         - thread in the same aspace: mutex/futex/join
 *   tests tmpfs           - in-memory FS at /tmp: mkdir/write/stat/read
 *   tests caps            - capability mask: inherit, drop, EPERM gates
 *   tests pipe            - pipes + spawn2 fd dup: parent<->child I/O
 *   tests echoline        - read fd 3, write uppercased line to fd 4
 *   tests net <hip> <hport> <lip> <lport>
 *                         - socket syscalls: error legs, an in-guest
 *                           listen/accept leg (spawned net-dial child
 *                           connects over loopback), client leg to the
 *                           slirp host echo server hip:hport
 *   tests net-dial <ip> <port>
 *                         - connect + send ping-sock + recv pong (child)
 */
#include <moosk/sync.hh>
#include <moosk/syscall.hh>

#include "moosk.hh" /* moosk::string (%v test) */
#include "userlib.hh"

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
      if (n <= 0)
        break;
      moosk_write(1, buf, (size_t)n);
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
    moosk_printf("mkdir: failed: %d\n", rc);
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
    moosk_printf("stat: failed: %d\n", rc);
    return 1;
  }
  moosk_printf("stat: %v size %lu", argv[2].arg(), st.size);
  if (st.mode & MOOSK_S_IFDIR)
    moosk_puts(" (dir)");
  moosk_puts("\n");
  return 0;
}

static int t_mm(void) {
  char *p = (char *)moosk_mmap(NULL, 0x1000, MOOSK_PROT_READ | MOOSK_PROT_WRITE,
                               MOOSK_MAP_ANON);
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
  if (moosk_pipe(req) || moosk_pipe(resp)) {
    moosk_puts("poll: pipe2 create failed\n");
    return 1;
  }
  moosk::strref av[2] = {argv[0], moosk::strref("echoline")};
  struct moosk_spawn2_args sa = {av, 2, req[0], resp[1]};
  long id = moosk_spawn2(argv[0], &sa);
  if (id < 0) {
    moosk_printf("poll: spawn2 failed: %ld\n", id);
    return 1;
  }
  moosk_close(resp[1]);
  if (moosk_write(req[1], "ping\n", 5) != 5) {
    moosk_puts("poll: write failed\n");
    return 1;
  }
  moosk_close(req[1]);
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

/* spawn: run argv[2] as a child task, wait for its exit code by id.
 * The child inherits cwd/env/console; its stdout lands on the same
 * console between our "id" and "exit" lines. */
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

/* mutex/condvar over the futex syscalls. Single-threaded, so the
 * blocking paths are exercised via the timeout (a futex wait that is
 * never woken must come back ETIMEDOUT after ~timeout) and the
 * value-mismatch path (EAGAIN, no sleeping at all); wake-with-no-
 * waiters must return 0. The woken-by-another-thread path needs
 * threads (README) and is not covered here. */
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

/* threads: MOOSK_SYS_THREAD_CREATE shares the address space, so the
 * thread's writes are visible here and futex wake works across threads.
 * Deterministic: main holds the mutex BEFORE creating the thread, so
 * the thread's lock() must block on the futex until main's unlock. */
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
  char *stk = (char *)moosk_mmap(
      NULL, 0x10000, MOOSK_PROT_READ | MOOSK_PROT_WRITE, MOOSK_MAP_ANON);
  if ((long)stk <= 0) {
    moosk_puts("threads: mmap failed\n");
    return 1;
  }
  t_m.lock(); /* held before the create: the thread must block on it */
  long id = moosk_thread_create((void *)thread_fn, 0, stk + 0x10000);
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

/* tmpfs: /tmp is an in-memory VFS mount. mkdir + create + write + stat +
 * read-back round-trip. */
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
  moosk_puts("tmpfs: ok\n");
  return 0;
}

/* caps: per-task capability mask inherited from the shell (CAP_ALL=3).
 * spawn allowed -> drop CAP_SPAWN -> spawn EPERM -> drop CAP_THREAD ->
 * thread_create EPERM -> mask is 0 and the drop is irreversible. */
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
      moosk_thread_create((void *)t_hello, 0, (void *)0x60000000) !=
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

/* echoline: reads one line from fd 3, writes it uppercased to fd 4.
 * Spawned via spawn2 with pipe fds at child fds 3/4. */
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

/* pipe: moosk-style pipes — a parent task talks to a spawned child over
 * pipe fds. Parent writes "ping\n" into the write end, the child
 * (spawn2, child fd3 = req read end, fd4 = resp write end) answers
 * "PING\n", the parent reads it back, then sees EOF after the child
 * exits. Also: write with no readers -> MOOSK_EPIPE. */
static int t_pipe(int argc, const moosk::strref *argv) {
  (void)argc;
  /* two pipes, POSIX-style: req = parent->child, resp = child->parent */
  long req[2] = {-1, -1}, resp[2] = {-1, -1};
  if (moosk_pipe(req) || moosk_pipe(resp)) {
    moosk_puts("pipe: create failed\n");
    return 1;
  }
  moosk::strref av[2] = {argv[0], moosk::strref("echoline")};
  /* child fd3 = req read end, fd4 = resp write end */
  struct moosk_spawn2_args sa = {av, 2, req[0], resp[1]};
  long id = moosk_spawn2(argv[0], &sa);
  if (id < 0) {
    moosk_printf("pipe: spawn2 failed: %ld\n", id);
    return 1;
  }
  moosk_close(resp[1]); /* parent's write end: EOF needs wrfds == 0 */
  if (moosk_write(req[1], "ping\n", 5) != 5) {
    moosk_puts("pipe: write failed\n");
    return 1;
  }
  moosk_close(req[1]); /* our write end; the child still holds one */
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

/* net-dial <ip> <port>: connect to ip:port (the parent's listener, over
 * the in-guest loopback), send ping-sock, expect pong-sock back */
static int t_net_dial(int argc, const moosk::strref *argv) {
  uint32_t ip;
  long port = 0;
  if (argc < 4 || !parse_ipv4(argv[2], &ip))
    return 1;
  for (unsigned i = 0; i < argv[3].size(); i++)
    port = port * 10 + (argv[3].data()[i] - '0');
  long fd = moosk_socket(MOOSK_AF_INET, MOOSK_SOCK_STREAM, MOOSK_IPPROTO_TCP);
  if (fd < 0) {
    moosk_printf("net-dial: socket: %ld\n", fd);
    return 1;
  }
  struct moosk_sockaddr_in addr = {
      .sin_family = MOOSK_AF_INET, .sin_port = (uint16_t)port, .sin_addr = ip};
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

/* net <host-ip> <host-port> <loop-ip> <loop-port>: the socket syscalls.
 * Error legs first (cheap, no traffic), then the listen/accept leg over
 * the in-guest loopback (a spawned net-dial child connects to loop-ip),
 * then the client leg against the slirp host echo server. */
static int t_net(int argc, const moosk::strref *argv) {
  if (argc < 6) {
    moosk_puts("net: need <host-ip> <host-port> <loop-ip> <loop-port>\n");
    return 1;
  }
  uint32_t hip, lip;
  if (!parse_ipv4(argv[2], &hip) || !parse_ipv4(argv[4], &lip)) {
    moosk_puts("net: bad ip\n");
    return 1;
  }
  long hport = 0, lport = 0;
  for (unsigned i = 0; i < argv[3].size(); i++)
    hport = hport * 10 + (argv[3].data()[i] - '0');
  for (unsigned i = 0; i < argv[5].size(); i++)
    lport = lport * 10 + (argv[5].data()[i] - '0');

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
      .sin_family = MOOSK_AF_INET, .sin_port = (uint16_t)lport, .sin_addr = 0};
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
  struct moosk_sockaddr_in haddr = {.sin_family = MOOSK_AF_INET,
                                    .sin_port = (uint16_t)hport,
                                    .sin_addr = hip};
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

/* badptr: pointers outside the user VA window must come back as
 * MOOSK_EFAULT from every pointer-taking syscall — the kernel map is
 * shared into task spaces, so without the check a kernel VA would be
 * read/written directly */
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
       moosk_thread_create((void *)low, 0, (void *)0x60000000)},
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

/* %v emits exactly len bytes, so a moosk::string (which is not
 * NUL-terminated) can be printed without a copy. */
static int t_printf(void) {
  moosk::string s("hello world");
  moosk_printf("printf: full=[%v] slice=[%v] empty=[%v]\n", s.arg(),
               s.slice(6).arg(), moosk::string().arg());
  return 0;
}

extern "C" int main(int argc, const moosk::strref *argv) {
  if (argc < 2) {
    moosk_puts("tests: need a subcommand "
               "(hello|cat|mkdir|pwd|stat|mm|poll|config|env|badptr|printf|"
               "spawn|mutex|threads|tmpfs|caps|pipe|net|net-dial)\n");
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

/* longer than the old fixed 32/96 byte env buffers */
static constexpr moosk::strref env_long_key =
    "MOOSK_TEST_LONG_KEY_ABCDEFGHIJKLMNOP";
static constexpr moosk::strref env_long_val =
    "012345678901234567890123456789012345678901234567890123456789"
    "012345678901234567890123456789012345678901234567890123456789";

/* walk the [u16 key_len][u16 val_len][key][val] entries moosk_env_list
 * writes and report whether key maps to val */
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

/* env: per-task key/value config. MOOSK_TEST_ENV must have been set in
 * the shell before spawning us (inheritance check); LOCAL is set here. */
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
  /* no key/value length cap: both are far past the old 32/96 byte
   * buffers, so this only fits because they are owning strings */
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
  /* removal from a user task: a NULL/zero-length value means "remove".
   * This used to return EFAULT because the value's range check ran first
   * and uvirt_check rejects NULL, so only the shell could remove a key. */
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
