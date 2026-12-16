/* hostfs-proto.hh — the hostfs paravirt device protocol, shared between the
 * kernel-side driver (hostfs.cc, compiled into the moosk kernel) and the
 * host runner (the moos-host process, which executes the POSIX side).
 * No kernel headers here: both sides include this standalone. */
#ifndef HOSTFS_PROTO_HH
#define HOSTFS_PROTO_HH

#include <stdint.h>

/* register offsets (device base = the dtb "moos,hostfs" node's reg[0]) */
enum : uintptr_t {
  HFS_REQ = 0x00,      /* W: guest physical address of the request struct */
  HFS_DOORBELL = 0x08, /* W: run the posted request */
  HFS_STATUS = 0x10,   /* R: HFS_IDLE / HFS_DONE */
  HFS_RET0 = 0x18,     /* R: result low */
  HFS_RET1 = 0x20,     /* R: result high */
};
#define HFS_IDLE 0u
#define HFS_DONE 1u
/* host path buffer: share dir + "/" + mount-relative path + NUL */
#define HFS_PATH_MAX 4096u

/* request op codes (hostfs_req::op) */
enum : uint64_t {
  HFS_OP_STAT = 1,   /* a0=path a1=len             -> ret0=size|err ret1=mode */
  HFS_OP_OPEN = 2,   /* a0=path a1=len a2=flags    -> ret0=fd|err */
  HFS_OP_CREATE = 3, /* a0=path a1=len a2=flags    -> ret0=fd|err */
  HFS_OP_READ = 4,   /* a0=fd a1=buf a2=len a3=off -> ret0=n|err */
  HFS_OP_WRITE = 5,  /* a0=fd a1=buf a2=len a3=off -> ret0=n|err */
  HFS_OP_CLOSE = 6,  /* a0=fd                     -> ret0=0|err */
  HFS_OP_MKDIR = 7,  /* a0=path a1=len             -> ret0=0|err */
  HFS_OP_UNLINK = 8, /* a0=path a1=len             -> ret0=0|err */
  HFS_OP_RMDIR = 9,  /* a0=path a1=len             -> ret0=0|err */
  HFS_OP_READDIR = 10, /* a0=fd a1=cookie* a2=name a3=cap -> ret0=namelen|err,
                        *cookie updated in place */
  HFS_OP_FSTAT = 11, /* a0=fd                     -> ret0=size|err ret1=mode */
  HFS_OP_DUP = 12,   /* a0=fd                     -> ret0=newfd|err */
  HFS_OP_RENAME =
      13, /* a0=oldpath a1=oldlen a2=newpath a3=newlen -> ret0=0|err */
  HFS_OP_TRUNCATE = 14, /* a0=fd a1=size            -> ret0=0|err */
};

/* one request; posted at HFS_REQ, executed on the HFS_DOORBELL write.
 * All pointer args are guest physical addresses (the kernel runs in-process
 * in the host runner, so they are host addresses). Negative ret0 values are
 * -MOOSK_E* codes. */
struct hostfs_req {
  uint64_t op;
  uint64_t ret0;
  uint64_t ret1;
  uint64_t a0, a1, a2, a3, a4, a5;
};

/* open flags carried in HFS_OP_OPEN/CREATE a2: mirror of kernel/vfs.hh
 * VFS_O_* (kept dependency-free here) */
#define HFS_VFS_O_RDONLY 0x00u
#define HFS_VFS_O_WRONLY 0x01u
#define HFS_VFS_O_RDWR 0x02u
#define HFS_VFS_O_CREAT 0x40u
#define HFS_VFS_O_DIRECTORY 0x10000u

/* vfs_stat mode bits (mirror of kernel/vfs.hh VFS_S_*) */
#define HFS_VFS_S_IFDIR 0040000u
#define HFS_VFS_S_IFREG 0100000u

#endif /* HOSTFS_PROTO_HH */
