/* kernel/fs/fs.cc — generic VFS shell commands (work on any mounted fs:
 * 9p, the Rust moos-fs crate via fs/rust.cc, ...): ls, cat, mkdir, write, rm.
 * Paths are resolved against the calling task's cwd (syscall.cc).
 */
#include <stddef.h>
#include <stdint.h>

#include "../config.hh"
#include "../console.hh"
#include "../printk.hh"
#include "../shell.hh"
#include "../syscall.hh"
#include "../util.hh"
#include "../vfs.hh"
namespace moos {
namespace {

/* shell-side I/O buffer caps */
#define SH_NAME_CAP cfg::fs_sh_name_cap /* one readdir entry name */
#define SH_IOBUF cfg::fs_sh_iobuf       /* cat chunk / write text buffer */

/* resolve a shell path against the task cwd into out and hand back the
 * resolution base every op below it uses; returns the length or -MOOSK_E* */
static long abs_path(moosk::string &out, moosk::strref name,
                     struct vfs_base *base) {
  task_vfs_base(base);
  return task_path(out, name);
}

SHELL_CMD("ls", "list a directory",
          [](struct console *con, int argc, const moosk::strref *argv) {
            moosk::string path;
            struct vfs_base base;
            long n = argc < 2 ? -1 : abs_path(path, argv[1], &base);
            if (n < 0) {
              path = "/"; /* no argument: list the cwd */
              task_vfs_base(&base);
            }
            moosk::strref absref = path.ref();

            struct vfs_file f;
            int rc = vfs_open_from(&base, absref,
                                   VFS_O_RDONLY | VFS_O_DIRECTORY, &f);
            if (rc) {
              pr_err("ls: open '%v': %d\n", absref.arg(), rc);
              return rc;
            }

            uint64_t cookie = 0;
            char name[SH_NAME_CAP];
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
            moosk::string path;
            struct vfs_base base;
            long n = abs_path(path, argv[1], &base);
            if (n < 0)
              return (int)n;
            moosk::strref absref = path.ref();

            struct vfs_file f;
            int rc = vfs_open_from(&base, absref, VFS_O_RDONLY, &f);
            if (rc) {
              pr_err("cat: open '%v': %d\n", absref.arg(), rc);
              return rc;
            }

            char buf[SH_IOBUF];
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
            moosk::string path;
            struct vfs_base base;
            long n = abs_path(path, argv[1], &base);
            if (n < 0)
              return (int)n;
            moosk::strref absref = path.ref();
            int rc = vfs_mkdir_from(&base, absref);
            if (rc)
              pr_err("mkdir: '%v': %d\n", absref.arg(), rc);
            return rc;
          });

/* write <path> <text...>: create-or-truncate semantics (a real truncate of
 * the opened file), the remaining args joined with single spaces */
SHELL_CMD("write", "write text to a file (truncating): write <path> <text...>",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 3) {
              pr_err("write: need a path and text\n");
              return -1;
            }
            moosk::string path;
            struct vfs_base base;
            long n = abs_path(path, argv[1], &base);
            if (n < 0)
              return (int)n;
            moosk::strref absref = path.ref();

            char text[SH_IOBUF];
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

            struct vfs_file f;
            int rc =
                vfs_open_from(&base, absref, VFS_O_WRONLY | VFS_O_CREAT, &f);
            if (rc) {
              pr_err("write: open '%v': %d\n", absref.arg(), rc);
              return rc;
            }
            rc = vfs_ftruncate(&f, 0);
            if (rc) {
              pr_err("write: truncate '%v': %d\n", absref.arg(), rc);
              vfs_close(&f);
              return rc;
            }
            long w = vfs_write(&f, text, used, 0);
            int crc = vfs_close(&f);
            if (w < 0) {
              pr_err("write: '%v': %ld\n", absref.arg(), w);
              return (int)w;
            }
            /* a short write (or a failed close) means the file does not hold
             * what was asked for: say so instead of reporting success */
            if (w != (long)used || crc) {
              pr_err("write: '%v': %ld of %zu bytes (close %d)\n", absref.arg(),
                     w, used, crc);
              return crc ? crc : MOOSK_EIO;
            }
            sh_printf(con, "write: %ld bytes to %v\n", w, absref.arg());
            return 0;
          });

/* truncate <path> <size>: the path form of the op (open, truncate, close) */
SHELL_CMD("truncate", "set a file's size: truncate <path> <size>",
          [](struct console *con, int argc, const moosk::strref *argv) {
            if (argc < 3) {
              pr_err("truncate: need a path and a size\n");
              return -1;
            }
            moosk::string path;
            struct vfs_base base;
            long n = abs_path(path, argv[1], &base);
            if (n < 0)
              return (int)n;
            uint32_t size;
            if (u32_parse(argv[2], &size)) {
              pr_err("truncate: bad size '%v'\n", argv[2].arg());
              return -1;
            }
            int rc = vfs_truncate_from(&base, path.ref(), size);
            if (rc)
              pr_err("truncate: '%v': %d\n", path.ref().arg(), rc);
            else
              sh_printf(con, "truncate: %v -> %u bytes\n", path.ref().arg(),
                        size);
            return rc;
          });

SHELL_CMD("mv", "rename a file: mv <old> <new>",
          [](struct console *, int argc, const moosk::strref *argv) {
            if (argc < 3) {
              pr_err("mv: need old and new path\n");
              return -1;
            }
            moosk::string oldp;
            moosk::string newp;
            struct vfs_base base;
            long n = abs_path(oldp, argv[1], &base);
            if (n < 0)
              return (int)n;
            n = abs_path(newp, argv[2], &base);
            if (n < 0)
              return (int)n;
            int rc = vfs_rename_from(&base, oldp.ref(), newp.ref());
            if (rc)
              pr_err("mv: '%v' -> '%v': %d\n", oldp.ref().arg(),
                     newp.ref().arg(), rc);
            return rc;
          });

SHELL_CMD("rm", "remove a file or empty directory",
          [](struct console *, int argc, const moosk::strref *argv) {
            if (argc < 2) {
              pr_err("rm: need a path\n");
              return -1;
            }
            moosk::string path;
            struct vfs_base base;
            long n = abs_path(path, argv[1], &base);
            if (n < 0)
              return (int)n;
            moosk::strref absref = path.ref();
            int rc = vfs_unlink_from(&base, absref);
            if (rc == MOOSK_EISDIR) /* a directory: rmdir if empty */
              rc = vfs_rmdir_from(&base, absref);
            if (rc)
              pr_err("rm: '%v': %d\n", absref.arg(), rc);
            return rc;
          });

} /* namespace */
} /* namespace moos */
