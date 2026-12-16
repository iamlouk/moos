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

#include "hostfs-proto.hh"
#include "moosk.hh"
#include "vfs.hh"

namespace moos {

/* mount the hostfs backend at / when the dtb carries a "moos,hostfs" node
 * (shell_boot_task calls this, like fs9p_auto_mount) */
void fs_hostfs_auto_mount(const struct dtb_node *root);

extern const struct vfs_ops hostfs_ops;

} /* namespace moos */

#endif /* HOSTFS_HH */
