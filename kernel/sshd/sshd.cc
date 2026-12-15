/* kernel/sshd/sshd.cc — moosk port glue for the vendored dropbear SSH server
 * (deps/dropbear, built via kernel/duild.dhall from a patched build-dir copy;
 * libc surface in shim.cc). Single-session model: the `sshd` shell command
 * listens on a TCP port through the landed moos TCP stack (moos_net_*), waits
 * for one connection, and runs one dropbear session (svr_session) in a
 * dedicated task over that socket. No fork/pty: exec channels run one
 * fixed in-kernel command (moosk_spawn_command below, wired in via
 * dropbear-moosk.patch). Auth: password "moos" for user "moos" (shim
 * getpwnam/crypt), ed25519 host key embedded below. */
#include <stdbool.h>
#include <stdint.h>

#include "config.hh"

#if MOOSK_CFG_DRIVERS_NET

#include "netrs.h" /* moos_net_* */

#include "console.hh"
#include "drivers/virtio/vnet.hh"
#include "hal.hh"
#include "moosk/moosk.hh"
#include "net.hh"
#include "printk.hh"
#include "sched.hh"
#include "shell.hh"
#include "time.hh"
#include "util.hh"

/* ---- dropbear entry points (deps/dropbear/src, C linkage) ---- */
extern "C" {
void svr_getopts(int argc, char **argv); /* defaults only, argc=1 */
void crypto_init(void); /* ltc prng + ltc_mp = ltm_desc (svr-main does this) */
void load_all_hostkeys(void); /* reads ED25519_PRIV_FILENAME via shim */
void seedrandom(void);        /* getrandom() -> virtio-rng */
void svr_session(int sock, int childpipe); /* one full SSH session, blocks */

/* shim.cc */
int moos_sshd_shim_attach_tcp(int handle);
int pipe(int fds[2]);
long write(int fd, const void *buf, unsigned long count);
int close(int fd);
}

/* ---- embedded ed25519 host key (openssh private key format, test-only) ----
 * generated with: ssh-keygen -t ed25519 -N '' -C moosk-sshd-test-host-key */
/* dropbear binary private-key format (string "ssh-ed25519", int 64,
 * 32-byte seed, 32-byte pubkey) — converted from an openssh-format key with
 * ssh-keygen; test-only host key */
extern "C" const unsigned char moos_sshd_hostkey_ed25519[] = {
    0x00, 0x00, 0x00, 0x0b, 0x73, 0x73, 0x68, 0x2d, 0x65, 0x64, 0x32, 0x35,
    0x35, 0x31, 0x39, 0x00, 0x00, 0x00, 0x40, 0x39, 0x6a, 0x7e, 0xeb, 0x67,
    0x48, 0x64, 0xf9, 0x89, 0x24, 0xdf, 0x90, 0xbf, 0xd6, 0xc2, 0x86, 0x20,
    0x36, 0x7c, 0xac, 0x23, 0xf3, 0x5a, 0x34, 0x84, 0x0d, 0x20, 0xfa, 0x46,
    0x1d, 0xd9, 0x56, 0x5d, 0x97, 0x93, 0x1a, 0xeb, 0x78, 0x44, 0x79, 0xd0,
    0x14, 0x5b, 0x9a, 0x7a, 0xee, 0xe5, 0xdc, 0xe8, 0x48, 0xd4, 0x1d, 0x7f,
    0x8f, 0x69, 0x67, 0x66, 0x0d, 0x45, 0x4b, 0x6f, 0xfd, 0x19, 0x7b};
extern "C" const unsigned moos_sshd_hostkey_ed25519_len =
    sizeof(moos_sshd_hostkey_ed25519);

namespace moos {
namespace sshd {

#define SSHD_DEF_PORT 2222
#define SSHD_ACCEPT_TIMEOUT_MS 120000

static bool initialised;
static int session_fd;     /* shim fd of the accepted socket */
static int session_handle; /* moos_net tcp handle */

static void sshd_init_once(void) {
  if (initialised)
    return;
  char arg0[] = "dropbear";
  char *argv[] = {arg0, nullptr};
  svr_getopts(1,
              argv); /* default svr_opts (ports unused: we listen ourselves) */
  crypto_init();
  seedrandom();
  load_all_hostkeys(); /* shim open() serves the embedded key */
  initialised = true;
}

/* sched_lock with the irq discipline (member order rule, see net.cc) */
struct irq_restore {
  unsigned long ie;
  ~irq_restore() { hal::hal_irq_restore(ie); }
};
struct net_guard {
  irq_restore irq;
  moosk::guard<moosk::spinlock> g;
  net_guard() : irq{hal::hal_irq_save()}, g(&sched_lock) {}
};

struct accept_ctx {
  int handle;
};

/* Runs under sched_lock (wait pred): pump the engine + flush tx directly via
 * net_pump_locked — never the sched_wake family here, sched_lock is not
 * recursive and the pred would self-deadlock the hart. */
static bool accept_pred(void *vctx) {
  struct accept_ctx *c = (struct accept_ctx *)vctx;
  net::net_pump_locked();
  int st = moos_net_tcp_state(c->handle);
  return st == NET_TCP_ESTABLISHED || st == NET_TCP_CLOSED || st < 0;
}

static void session_task(struct task *t) {
  (void)t;
  int fd = session_fd;
  int handle = session_handle;
  sh_printf(sched_con(), "sshd: session start (tcp handle %d)\n", handle);
  svr_session(fd, -1); /* runs until the client disconnects; dropbear's
                           exit() ends this task via the shim */
  sh_printf(sched_con(), "sshd: session returned\n");
}

SHELL_CMD("sshd",
          "sshd [port] — listen on a TCP port (moos net stack) and serve one "
          "dropbear SSH session: password auth user 'moos' / password 'moos', "
          "exec channels run a fixed command",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (!net::net_up()) {
              sh_printf(con, "moosk: sshd: no virtio-net device\n");
              return 0;
            }
            uint32_t port = SSHD_DEF_PORT;
            if (argc >= 2 &&
                (u32_parse(argv[1], &port) || !port || port > 0xffff)) {
              sh_printf(con, "moosk: sshd: bad port\n");
              return 0;
            }
            sshd_init_once();
            int h;
            {
              net_guard ng;
              h = moos_net_tcp_listen((uint16_t)port, false);
              moos_net_poll();
            }
            if (h < 0) {
              sh_printf(con, "moosk: sshd: listen failed (no socket)\n");
              return 0;
            }
            sh_printf(con, "sshd: listening on port %u\n", port);
            struct accept_ctx c = {};
            c.handle = h;
            bool got = hal::virtio_net::vnet_rx_wait(accept_pred, &c,
                                                     SSHD_ACCEPT_TIMEOUT_MS);
            int st;
            {
              net_guard ng;
              st = moos_net_tcp_state(h);
            }
            if (!got || st != NET_TCP_ESTABLISHED) {
              sh_printf(con, "sshd: no connection (state %d)\n", st);
              net_guard ng;
              moos_net_tcp_close(h);
              return 0;
            }
            sh_printf(con, "sshd: connection accepted (tcp handle %d)\n", h);
            session_handle = h;
            session_fd = moos_sshd_shim_attach_tcp(h);
            if (session_fd < 0) {
              sh_printf(con, "moosk: sshd: no shim fd\n");
              net_guard ng;
              moos_net_tcp_close(h);
              return 0;
            }
            struct task *t = task_create_held("ssh-sess", session_task);
            if (!t) {
              sh_printf(con, "moosk: sshd: task create failed\n");
              net_guard ng;
              moos_net_tcp_close(h);
              return 0;
            }
            long code = sched_wait_task(t);
            {
              net_guard ng;
              moos_net_tcp_close(h);
              moos_net_poll();
            }
            sh_printf(con, "sshd: session closed (exit %ld)\n", code);
            return 0;
          });

} /* namespace sshd */
} /* namespace moos */

/* ---- the no-fork exec hook (called from patched svr-chansession.c) ---- */
extern "C" int moosk_spawn_command(int *ret_writefd, int *ret_readfd,
                                   int *ret_errfd, int *ret_pid,
                                   const char *cmd) {
  /* channel pipes: in = client stdin (we never read it), out = command
   * stdout (pre-filled with the fixed command's output, then EOF) */
  int in[2], out[2];
  if (pipe(in) != 0 || pipe(out) != 0)
    return 1; /* DROPBEAR_FAILURE */
  char msg[256];
  unsigned n = 0;
  const char *pfx = "moosk sshd exec '";
  while (pfx[n] && n < sizeof(msg) - 1) {
    msg[n] = pfx[n];
    n++;
  }
  for (unsigned i = 0; cmd && cmd[i] && n < sizeof(msg) - 16; i++)
    msg[n++] = cmd[i];
  const char *sfx = "': moosk-sshd-ok\n";
  for (unsigned i = 0; sfx[i] && n < sizeof(msg) - 1; i++)
    msg[n++] = sfx[i];
  msg[n] = 0;
  if (write(out[1], msg, n) < 0) {
    close(in[0]);
    close(in[1]);
    close(out[0]);
    close(out[1]);
    return 1;
  }
  close(out[1]); /* EOF after the fixed output */
  *ret_writefd = in[1];
  *ret_readfd = out[0];
  *ret_errfd = -1;
  *ret_pid = 4242; /* fake child pid (addchildpid records it) */
  return 0;        /* DROPBEAR_SUCCESS */
}

#endif /* MOOSK_CFG_DRIVERS_NET */
