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

/* one command-line path argument resolved against the task cwd, plus the
 * resolution base every op below it uses. rc < 0 is the error to return. */
struct arg_path {
  moosk::string path;
  struct vfs_base base;
  int rc = 0;
  arg_path(int argc, const moosk::strref *argv, int want, const char *usage) {
    if (argc < want) {
      pr_err("%s\n", usage);
      rc = -1;
      return;
    }
    task_vfs_base(&base);
    long n = task_path(path, argv[1]);
    if (n < 0)
      rc = (int)n;
  }
  moosk::strref ref() const { return path.ref(); }
};

/* the destination of a two-path command, resolved against the same base */
static int dest_path(moosk::string &out, const struct vfs_base &base,
                     moosk::strref name) {
  long n = vfs_path_join(out, base.path, name);
  return n < 0 ? (int)n : 0;
}

SHELL_CMD("ls", "list a directory",
          [](struct console *con, int argc, const moosk::strref *argv) {
            moosk::string path;
            struct vfs_base base;
            task_vfs_base(&base);
            long n = task_path(path, argc < 2 ? moosk::strref("/") : argv[1]);
            if (n < 0)
              return (int)n;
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
            arg_path p(argc, argv, 2, "cat: need a path");
            if (p.rc)
              return p.rc;
            moosk::strref absref = p.ref();

            struct vfs_file f;
            int rc = vfs_open_from(&p.base, absref, VFS_O_RDONLY, &f);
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
            arg_path p(argc, argv, 2, "mkdir: need a path");
            if (p.rc)
              return p.rc;
            moosk::strref absref = p.ref();
            int rc = vfs_mkdir_from(&p.base, absref);
            if (rc)
              pr_err("mkdir: '%v': %d\n", absref.arg(), rc);
            return rc;
          });

/* write <path> <text...>: create-or-truncate semantics (a real truncate of
 * the opened file), the remaining args joined with single spaces */
SHELL_CMD("write", "write text to a file (truncating): write <path> <text...>",
          [](struct console *con, int argc, const moosk::strref *argv) {
            arg_path p(argc, argv, 3, "write: need a path and text");
            if (p.rc)
              return p.rc;
            moosk::strref absref = p.ref();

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
                vfs_open_from(&p.base, absref, VFS_O_WRONLY | VFS_O_CREAT, &f);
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
            arg_path p(argc, argv, 3, "truncate: need a path and a size");
            if (p.rc)
              return p.rc;
            uint32_t size;
            if (u32_parse(argv[2], &size)) {
              pr_err("truncate: bad size '%v'\n", argv[2].arg());
              return -1;
            }
            int rc = vfs_truncate_from(&p.base, p.ref(), size);
            if (rc)
              pr_err("truncate: '%v': %d\n", p.ref().arg(), rc);
            else
              sh_printf(con, "truncate: %v -> %u bytes\n", p.ref().arg(), size);
            return rc;
          });

SHELL_CMD("mv", "rename a file: mv <old> <new>",
          [](struct console *, int argc, const moosk::strref *argv) {
            arg_path oldp(argc, argv, 3, "mv: need old and new path");
            if (oldp.rc)
              return oldp.rc;
            moosk::string newp;
            int rc = dest_path(newp, oldp.base, argv[2]);
            if (rc)
              return rc;
            rc = vfs_rename_from(&oldp.base, oldp.ref(), newp.ref());
            if (rc)
              pr_err("mv: '%v' -> '%v': %d\n", oldp.ref().arg(),
                     newp.ref().arg(), rc);
            return rc;
          });

SHELL_CMD("rm", "remove a file or empty directory",
          [](struct console *, int argc, const moosk::strref *argv) {
            arg_path p(argc, argv, 2, "rm: need a path");
            if (p.rc)
              return p.rc;
            moosk::strref absref = p.ref();
            int rc = vfs_unlink_from(&p.base, absref);
            if (rc == MOOSK_EISDIR) /* a directory: rmdir if empty */
              rc = vfs_rmdir_from(&p.base, absref);
            if (rc)
              pr_err("rm: '%v': %d\n", absref.arg(), rc);
            return rc;
          });

} /* namespace */
} /* namespace moos */
