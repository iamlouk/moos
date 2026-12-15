/* hostfs — the host runner's direct file-system backend (kernel side).
 * A tiny paravirt MMIO device at the dtb node's base ("moos,hostfs"): the
 * kernel posts one request struct (hostfs_req, in guest RAM — the host
 * runner runs the kernel in-process, so guest physical addresses are host
 * addresses) and rings a doorbell; the runner performs the POSIX call on
 * the shared host dir and writes the results back. DTB-gated and
 * config-gated (drivers.hostfs): only active when running in host
 * userspace; QEMU boots the same kernel binary with the virtio-9p path. */
#ifndef HOSTFS_HH
#define HOSTFS_HH

#include <stdint.h>

#include "moosk.hh"
#include "vfs.hh"

namespace moos {

/* hostfs device register offsets (device base from the dtb node's reg) */
enum : uintptr_t {
  HFS_REQ = 0x00,      /* W: host physical address of the request struct */
  HFS_DOORBELL = 0x08, /* W: run the posted request */
  HFS_STATUS = 0x10,  /* R: HFS_IDLE / HFS_DONE */
  HFS_RET0 = 0x18,     /* R: result low */
  HFS_RET1 = 0x20,     /* R: result high */
};
#define HFS_IDLE 0u
#define HFS_DONE 1u

/* request op codes (hostfs_req::op) */
enum : uint64_t {
  HFS_OP_STAT = 1,   /* a0=path a1=len            -> ret0=size|err ret1=mode */
  HFS_OP_OPEN = 2,   /* a0=path a1=len a2=flags    -> ret0=fd|err */
  HFS_OP_CREATE = 3, /* a0=path a1=len a2=flags    -> ret0=fd|err */
  HFS_OP_READ = 4,   /* a0=fd a1=buf a2=len a3=off -> ret0=n|err */
  HFS_OP_WRITE = 5,  /* a0=fd a1=buf a2=len a3=off -> ret0=n|err */
  HFS_OP_CLOSE = 6,  /* a0=fd                     -> ret0=0|err */
  HFS_OP_MKDIR = 7,  /* a0=path a1=len             -> ret0=0|err */
  HFS_OP_UNLINK = 8, /* a0=path a1=len             -> ret0=0|err */
  HFS_OP_RMDIR = 9,  /* a0=path a1=len             -> ret0=0|err */
  HFS_OP_READDIR = 10, /* a0=fd a1=cookie* a2=name a3=cap -> ret0=namelen|err,
                           *cookie updated in place */
  HFS_OP_FSTAT = 11, /* a0=fd                     -> ret0=size|err ret1=mode */
  HFS_OP_DUP = 12,   /* a0=fd                     -> ret0=newfd|err */
};

/* one request; posted at HFS_REQ, executed on the HFS_DOORBELL write.
 * Negative ret0 values are -MOOSK_E* codes. */
struct hostfs_req {
  uint64_t op;
  uint64_t ret0;
  uint64_t ret1;
  uint64_t a0, a1, a2, a3, a4, a5;
};

/* mount the hostfs backend at / when the dtb carries a "moos,hostfs" node
 * (shell_boot_task calls this, like fs9p_auto_mount) */
void fs_hostfs_auto_mount(const struct dtb_node *root);

extern const struct vfs_ops hostfs_ops;

} /* namespace moos */

#endif /* HOSTFS_HH */
