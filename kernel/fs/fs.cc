/* kernel/fs/fs.cc — generic VFS shell commands (work on any mounted fs:
 * 9p, the Rust moos-fs crate via fs/rust.cc, ...): ls, cat, mkdir, write, rm.
 * Paths are resolved against the calling task's cwd (syscall.cc).
 */
#include <stddef.h>
#include <stdint.h>

#include "../console.hh"
#include "../printk.hh"
#include "../shell.hh"
#include "../syscall.hh"
#include "../vfs.hh"
namespace moos {
namespace {

static int cmd_ls(struct console *con, int argc, const char *const *argv) {
  char path[VFS_PATH];
  if (argc < 2 || task_path(path, sizeof(path), argv[1]))
    memcpy(path, "/", 2);

  struct vfs_file f;
  int rc = vfs_open(path, VFS_O_RDONLY | VFS_O_DIRECTORY, &f);
  if (rc) {
    pr_err("ls: open '%s': %d\n", path, rc);
    return rc;
  }

  uint64_t cookie = 0;
  char name[256];
  for (;;) {
    rc = vfs_readdir(&f, &cookie, name, sizeof(name));
    if (rc <= 0)
      break;
    sh_printf(con, "%s\n", name);
  }
  vfs_close(&f);
  return rc < 0 ? rc : 0;
}
SHELL_CMD("ls", "list a directory", cmd_ls);

static int cmd_cat(struct console *con, int argc, const char *const *argv) {
  if (argc < 2) {
    pr_err("cat: need a path\n");
    return -1;
  }
  char path[VFS_PATH];
  int rc = task_path(path, sizeof(path), argv[1]);
  if (rc)
    return rc;

  struct vfs_file f;
  rc = vfs_open(path, VFS_O_RDONLY, &f);
  if (rc) {
    pr_err("cat: open '%s': %d\n", path, rc);
    return rc;
  }

  char buf[512];
  uint64_t off = 0;
  for (;;) {
    long n = vfs_read(&f, buf, sizeof(buf), off);
    if (n < 0) {
      pr_err("cat: read: %ld\n", n);
      rc = (int)n;
      break;
    }
    if (!n)
      break;
    { /* whole chunk: a print region, see console.hh */
      moosk::guard<sleep_lock> g(&con->tx);
      for (long i = 0; i < n; i++)
        con_putc(con, buf[i]);
    }
    off += (uint64_t)n;
  }
  vfs_close(&f);
  return rc;
}
SHELL_CMD("cat", "print a file", cmd_cat);

static int cmd_mkdir(struct console *con, int argc, const char *const *argv) {
  (void)con;
  if (argc < 2) {
    pr_err("mkdir: need a path\n");
    return -1;
  }
  char path[VFS_PATH];
  int rc = task_path(path, sizeof(path), argv[1]);
  if (rc)
    return rc;
  rc = vfs_mkdir(path);
  if (rc)
    pr_err("mkdir: '%s': %d\n", path, rc);
  return rc;
}
SHELL_CMD("mkdir", "make a directory", cmd_mkdir);

/* write <path> <text...>: create-or-truncate semantics (unlink first, then
 * create), the remaining args joined with single spaces */
static int cmd_write(struct console *con, int argc, const char *const *argv) {
  if (argc < 3) {
    pr_err("write: need a path and text\n");
    return -1;
  }
  char path[VFS_PATH];
  int rc = task_path(path, sizeof(path), argv[1]);
  if (rc)
    return rc;

  char text[512];
  size_t n = 0;
  for (int i = 2; i < argc && n + 1 < sizeof(text); i++) {
    size_t l = strnlen(argv[i], sizeof(text) - n);
    if (i > 2 && n < sizeof(text) - 1)
      text[n++] = ' ';
    if (l > sizeof(text) - 1 - n)
      l = sizeof(text) - 1 - n;
    memcpy(text + n, argv[i], l);
    n += l;
  }
  text[n] = 0;

  vfs_unlink(path); /* ignore errors: truncate semantics */
  struct vfs_file f;
  rc = vfs_open(path, VFS_O_WRONLY | VFS_O_CREAT, &f);
  if (rc) {
    pr_err("write: open '%s': %d\n", path, rc);
    return rc;
  }
  long w = vfs_write(&f, text, n, 0);
  vfs_close(&f);
  if (w < 0) {
    pr_err("write: '%s': %ld\n", path, w);
    return (int)w;
  }
  sh_printf(con, "write: %ld bytes to %s\n", w, path);
  return 0;
}
SHELL_CMD("write", "write text to a file (truncating): write <path> <text...>", cmd_write);

static int cmd_rm(struct console *con, int argc, const char *const *argv) {
  (void)con;
  if (argc < 2) {
    pr_err("rm: need a path\n");
    return -1;
  }
  char path[VFS_PATH];
  int rc = task_path(path, sizeof(path), argv[1]);
  if (rc)
    return rc;
  rc = vfs_unlink(path);
  if (rc)
    pr_err("rm: '%s': %d\n", path, rc);
  return rc;
}
SHELL_CMD("rm", "remove a file or empty directory", cmd_rm);

} /* namespace */
} /* namespace moos */
