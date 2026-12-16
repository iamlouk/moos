/* Block device registry + `block` shell command. */
#include "block.hh"

#include "../../console.hh"
#include "../../printk.hh"
#include "../../shell.hh"
#include "../../util.hh"
#include "moosk/string.hh"

namespace moos {
namespace hal {

static struct block_dev *devs[BLOCK_MAX_DEVS];
static unsigned ndevs;

int block_register(struct block_dev *d) {
  if (ndevs >= BLOCK_MAX_DEVS || block_find(d->name))
    return -1;
  devs[ndevs++] = d;
  return 0;
}

struct block_dev *block_find(moosk::strref name) {
  for (unsigned i = 0; i < ndevs; i++)
    if (devs[i]->name == name)
      return devs[i];
  return nullptr;
}

struct block_dev *block_first(void) { return ndevs ? devs[0] : nullptr; }

/* lba+nsec must lie inside the device; compared against num_sectors, never
 * added to lba (an overflowing request would pass a wrapped check) */
static bool in_range(struct block_dev *d, uint64_t lba, uint32_t nsec) {
  return nsec <= d->num_sectors && lba <= d->num_sectors - nsec;
}

static bool check_req(struct block_dev *d, uint64_t lba, const void *buf,
                      uint32_t nsec, const char *what) {
  if (!nsec)
    return false;
  if (buf && in_range(d, lba, nsec))
    return true;
  pr_err("block: %v: %s of %u sectors at %lu is outside the device "
         "(%lu sectors)\n",
         d->name.arg(), what, nsec, (unsigned long)lba,
         (unsigned long)d->num_sectors);
  return false;
}

int block_read(struct block_dev *d, uint64_t lba, void *buf, uint32_t nsec) {
  if (!check_req(d, lba, buf, nsec, "read"))
    return -1;
  return d->read_sectors(d, lba, buf, nsec);
}

int block_write(struct block_dev *d, uint64_t lba, const void *buf,
                uint32_t nsec) {
  if (!check_req(d, lba, buf, nsec, "write"))
    return -1;
  return d->write_sectors(d, lba, buf, nsec);
}

SHELL_CMD("block", "list registered block devices",
          [](struct console *con, int, const moosk::strref *) {
            if (!ndevs) {
              sh_printf(con, "moosk: block: no block devices\n");
              return 0;
            }
            for (unsigned i = 0; i < ndevs; i++)
              sh_printf(
                  con, "moosk: block %v: %u B sectors, %lu sectors (%lu MiB)\n",
                  devs[i]->name.arg(), devs[i]->sector_size,
                  (unsigned long)devs[i]->num_sectors,
                  (unsigned long)(devs[i]->num_sectors * devs[i]->sector_size /
                                  1024 / 1024));
            return 0;
          });

} /* namespace hal */
} /* namespace moos */
