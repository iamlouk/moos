/* host-core.cc — extern "C" entry points bridging the Rust runner and the
 * hosted moosk core (kernel/ + lib/moosk compiled for the host). */
#include <stdint.h>
#include <string.h>

#include "console.hh"
#include "dtb.hh"
#include "earlycon.hh"
#include "elf.hh"
#include "fs/tmpfs.hh"
#include "host-core.hh"
#include "host-glue.hh"
#include "platform.hh"
#include "printk.hh"
#include "sched.hh"
#include "syscall.hh"
#include "vfs.hh"

namespace moos {
struct task *host_init_task(void);
}

extern "C" {

int moos_host_boot(const void *dtb, size_t dtb_len) {
  (void)dtb_len;
  const moos::dtb_node *root = moos::dtb_parse(dtb);
  if (!root)
    return -1;
  moos::earlycon_init(root);
  moos::platform_init(root);
  moos::host_console_init(0, 1, 2);
  moos::host_init_task();
  moos::sched_set_con(moos::console_boot());
  moos::fs_tmpfs_mount("/tmp");
  moos::printk("moosk: hosted core up (host runner, dtb at %p)\n", dtb);
  moos::printk("moosk: model: %v, ram: %u MiB\n", moos::platform_model.arg(),
               (unsigned)(moos::platform_ram_size >> 20));
  return 0;
}

long moos_host_syscall(long nr, long a0, long a1, long a2, long a3) {
  return moos::sys_call(nr, a0, a1, a2, a3);
}

void moos_host_set_run_task(moos_host_run_task_fn fn, void *arg) {
  moos::host_set_run_task(fn, arg);
}

void moos_host_call_guest(uintptr_t entry, uintptr_t sp) {
#if defined(__aarch64__)
  __asm__ volatile("mov sp, %0\n"
                   "br %1"
                   :
                   : "r"(sp), "r"(entry)
                   : "memory");
#elif defined(__x86_64__)
  __asm__ volatile("mov %0, %%rsp\n"
                   "jmp *%1"
                   :
                   : "r"(sp), "r"(entry)
                   : "memory");
#else
#error "moos-host: unsupported host arch"
#endif
  __builtin_unreachable();
}

long moos_host_run_elf(const char *path, size_t path_len, int argc,
                       const char *const *argv, const size_t *argv_lens) {
  moosk::strref pathref(path, (unsigned)path_len);
  moosk::strref args[32];
  if (argc > 32)
    return -MOOSK_E2BIG;
  for (int i = 0; i < argc; i++)
    args[i] = moosk::strref(argv[i], (unsigned)argv_lens[i]);
  moos::task *t = NULL;
  int rc = moos::elf_run(pathref, argc, args, &t, NULL, NULL);
  if (rc)
    return rc;
  return moos::host_wait_task(t->id);
}

int moos_host_mount_hostfs(const char *host_dir, size_t host_dir_len,
                           const char *mnt, size_t mnt_len) {
  return moos::host_mount_hostfs(moosk::strref(host_dir, (unsigned)host_dir_len),
                                 moosk::strref(mnt, (unsigned)mnt_len));
}

int moos_host_mount_tmpfs(const char *mnt, size_t mnt_len) {
  return moos::fs_tmpfs_mount(moosk::strref(mnt, (unsigned)mnt_len));
}

} /* extern "C" */
