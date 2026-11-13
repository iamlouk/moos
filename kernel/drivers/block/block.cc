/* Block device registry + `block` shell command. */
#include "block.hh"

#include "../../console.hh"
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

struct block_dev *block_first(void) {
  return ndevs ? devs[0] : nullptr;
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
