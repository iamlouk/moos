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

/* resolve argv[i] against the task cwd; returns the length or -MOOSK_E* */
static long abs_path(char *out, size_t cap, moosk::strref name) {
  return task_path(out, cap, name);
}

SHELL_CMD("ls", "list a directory",
          [](struct console *con, int argc, const moosk::strref *argv) {
            char path[VFS_PATH];
            long n = argc < 2 ? -1 : abs_path(path, sizeof(path), argv[1]);
            if (n < 0) {
              memcpy(path, "/", 2);
              n = 1;
            }
            moosk::strref absref(path, (unsigned)n);

            struct vfs_file f;
            int rc = vfs_open(absref, VFS_O_RDONLY | VFS_O_DIRECTORY, &f);
            if (rc) {
              pr_err("ls: open '%v': %d\n", absref.arg(), rc);
              return rc;
            }

            uint64_t cookie = 0;
            char name[256];
            for (;;) {
              long len = vfs_readdir(&f, &cookie, name, sizeof(name));
              if (len <= 0) {
                rc = (int)len;
                break;
              }
              sh_printf(con, "%v\n", moosk::strarg{name, (unsigned)len});
            }
            vfs_close(&f);
            return rc < 0 ? rc : 0;
          });

SHELL_CMD("cat", "print a file",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              pr_err("cat: need a path\n");
              return -1;
            }
            char path[VFS_PATH];
            long n = abs_path(path, sizeof(path), argv[1]);
            if (n < 0)
              return (int)n;
            moosk::strref absref(path, (unsigned)n);

            struct vfs_file f;
            int rc = vfs_open(absref, VFS_O_RDONLY, &f);
            if (rc) {
              pr_err("cat: open '%v': %d\n", absref.arg(), rc);
              return rc;
            }

            char buf[512];
            uint64_t off = 0;
            for (;;) {
              long r = vfs_read(&f, buf, sizeof(buf), off);
              if (r < 0) {
                pr_err("cat: read: %ld\n", r);
                rc = (int)r;
                break;
              }
              if (!r)
                break;
              { /* whole chunk: a print region, see console.hh */
                moosk::guard<sleep_lock> g(&con->tx);
                for (long i = 0; i < r; i++)
                  con_putc(con, buf[i]);
              }
              off += (uint64_t)r;
            }
            vfs_close(&f);
            return rc;
          });

SHELL_CMD("mkdir", "make a directory",
          [](struct console *, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              pr_err("mkdir: need a path\n");
              return -1;
            }
            char path[VFS_PATH];
            long n = abs_path(path, sizeof(path), argv[1]);
            if (n < 0)
              return (int)n;
            moosk::strref absref(path, (unsigned)n);
            int rc = vfs_mkdir(absref);
            if (rc)
              pr_err("mkdir: '%v': %d\n", absref.arg(), rc);
            return rc;
          });

/* write <path> <text...>: create-or-truncate semantics (unlink first, then
 * create), the remaining args joined with single spaces */
SHELL_CMD("write", "write text to a file (truncating): write <path> <text...>",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 3) {
              pr_err("write: need a path and text\n");
              return -1;
            }
            char path[VFS_PATH];
            long n = abs_path(path, sizeof(path), argv[1]);
            if (n < 0)
              return (int)n;
            moosk::strref absref(path, (unsigned)n);

            char text[512];
            size_t used = 0;
            for (int i = 2; i < argc && used + 1 < sizeof(text); i++) {
              if (i > 2 && used < sizeof(text) - 1)
                text[used++] = ' ';
              size_t l = argv[i].size();
              if (l > sizeof(text) - 1 - used)
                l = sizeof(text) - 1 - used;
              memcpy(text + used, argv[i].data(), l);
              used += l;
            }

            vfs_unlink(absref); /* ignore errors: truncate semantics */
            struct vfs_file f;
            int rc = vfs_open(absref, VFS_O_WRONLY | VFS_O_CREAT, &f);
            if (rc) {
              pr_err("write: open '%v': %d\n", absref.arg(), rc);
              return rc;
            }
            long w = vfs_write(&f, text, used, 0);
            vfs_close(&f);
            if (w < 0) {
              pr_err("write: '%v': %ld\n", absref.arg(), w);
              return (int)w;
            }
            sh_printf(con, "write: %ld bytes to %v\n", w, absref.arg());
            return 0;
          });

SHELL_CMD("rm", "remove a file or empty directory",
          [](struct console *, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              pr_err("rm: need a path\n");
              return -1;
            }
            char path[VFS_PATH];
            long n = abs_path(path, sizeof(path), argv[1]);
            if (n < 0)
              return (int)n;
            moosk::strref absref(path, (unsigned)n);
            int rc = vfs_unlink(absref);
            if (rc)
              pr_err("rm: '%v': %d\n", absref.arg(), rc);
            return rc;
          });

} /* namespace */
} /* namespace moos */
