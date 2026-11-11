/* Block device layer: ops-table abstraction so FS drivers (e.g. the Rust
 * lib/fat32 crate via its kernel bridge) sit on top of ANY block device —
 * virtio-blk today, ramdisk/other transports later. Registry + shell cmd.
 * (Long-term home: kernel/drivers/block/block.hh — drafted here in scratch/.) */
#ifndef MOOSK_BLOCK_H
#define MOOSK_BLOCK_H

#include <stdint.h>

namespace moos {
namespace hal {

#define BLOCK_MAX_DEVS 8

/* buf holds nsec * sector_size bytes at absolute sector lba; 0 on success */
struct block_dev {
  const char *name;
  uint32_t sector_size;
  uint64_t num_sectors;
  int (*read_sectors)(struct block_dev *d, uint64_t lba, void *buf, uint32_t nsec);
  int (*write_sectors)(struct block_dev *d, uint64_t lba, const void *buf, uint32_t nsec);
  int (*flush)(struct block_dev *d);
  void *priv;
};

int block_register(struct block_dev *d);           /* 0 ok, -1 full/dup */
struct block_dev *block_find(const char *name);     /* NULL if absent */
struct block_dev *block_first(void);                /* any registered dev */

} /* namespace hal */
} /* namespace moos */

#endif /* MOOSK_BLOCK_H */
