/* hostfs — the host runner's direct file-system backend (kernel side): a tiny
 * paravirt MMIO device at the dtb node's base ("moos,hostfs") that posts one
 * request struct in guest RAM and rings a doorbell; the runner performs the
 * POSIX call on the shared host dir. DTB- and config-gated (drivers.hostfs),
 * so QEMU boots the same kernel binary with the virtio-9p path. */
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
