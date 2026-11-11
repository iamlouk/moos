/* virtio-blk (device id 2) as a moos block_dev — see vblk.cc */
#ifndef VIRTIO_VBLK_H
#define VIRTIO_VBLK_H

namespace moos {
namespace hal {
namespace virtio_blk {

int vblk_init(void); /* 0 if a virtio-blk device was found + registered */

} /* namespace virtio_blk */
} /* namespace hal */
} /* namespace moos */

#endif /* VIRTIO_VBLK_H */
