/* Block device layer: ops-table abstraction so FS drivers (e.g. the Rust
 * moos-fs crate via its kernel bridge) sit on top of ANY block device —
 * virtio-blk today, ramdisk/other transports later. Registry + shell cmd. */
#ifndef MOOSK_BLOCK_H
#define MOOSK_BLOCK_H

#include <stdint.h>

#include "moosk/moosk.hh"

namespace moos {
namespace hal {

#define BLOCK_MAX_DEVS 8

/* buf holds nsec * sector_size bytes at absolute sector lba; 0 on success */
struct block_dev {
  moosk::strref name;
  uint32_t sector_size;
  uint64_t num_sectors;
  int (*read_sectors)(struct block_dev *d, uint64_t lba, void *buf,
                      uint32_t nsec);
  int (*write_sectors)(struct block_dev *d, uint64_t lba, const void *buf,
                       uint32_t nsec);
  int (*flush)(struct block_dev *d);
  void *priv;
};

int block_register(struct block_dev *d);          /* 0 ok, -1 full/dup */
struct block_dev *block_find(moosk::strref name); /* NULL if absent */
struct block_dev *block_first(void);              /* any registered dev */

/* bounds-checked wrappers: a request that leaves the device (or a NULL
 * buffer) is rejected here with a named message instead of reaching the
 * driver. 0 on success, -1 on a bad request or a device error. */
int block_read(struct block_dev *d, uint64_t lba, void *buf, uint32_t nsec);
int block_write(struct block_dev *d, uint64_t lba, const void *buf,
                uint32_t nsec);

} /* namespace hal */
} /* namespace moos */

#endif /* MOOSK_BLOCK_H */
