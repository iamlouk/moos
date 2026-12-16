/* moosk.h — shared kernel-wide types + error codes.
 * Kernel-internal code uses these instead of magic constants; the
 * values are linux-ish negative errno (moos has no errno globals). */
#ifndef MOOSK_H
#define MOOSK_H

// FIXME: fold this header into lib/moosk/moosk.hh (error codes as an
// enum there); the MOOSK_E* macros must stay while the C syscall
// interface still uses them
//
// NOTE: `-Ilib/moosk` makes `#include "moosk/moosk.hh"` land HERE, not on
// the stdlib (lib/moosk/moosk.hh). Pull the stdlib in so both spellings
// give you moosk::strref & friends; relying on include order was a trap.

#include "../moosk.hh"

#include <stdint.h>

/* fixed-width helper types (use these over uintN_t in new code) */
typedef uint8_t u8;
typedef uint16_t u16;
typedef uint32_t u32;
typedef uint64_t u64;
typedef int8_t s8;
typedef int16_t s16;
typedef int32_t s32;
typedef int64_t s64;

/* moosk error codes (negative, linux-ish; returned directly) */
#define MOOSK_OK 0
#define MOOSK_EPERM (-1)
#define MOOSK_ENOENT (-2)
#define MOOSK_EIO (-5)
#define MOOSK_ENOEXEC (-8)
#define MOOSK_EBADF (-9)
#define MOOSK_EAGAIN (-11)
#define MOOSK_ENOMEM (-12)
#define MOOSK_EACCES (-13)
#define MOOSK_EFAULT (-14)
#define MOOSK_E2BIG (-7)
#define MOOSK_EEXIST (-17)
#define MOOSK_EISDIR (-21)
#define MOOSK_ENODEV (-19)
#define MOOSK_EINVAL (-22)
#define MOOSK_EMFILE (-24)
#define MOOSK_ERANGE (-34)       /* a value/buffer is out of range */
#define MOOSK_ENAMETOOLONG (-36) /* a name/label does not fit */
#define MOOSK_ENOSPC (-28)
#define MOOSK_EROFS (-30)
#define MOOSK_ESPIPE (-29) /* the object has no byte offset (pipe, socket) */
#define MOOSK_ENOSYS (-38)
#define MOOSK_ENOTEMPTY (-39)
#define MOOSK_ENODATA (-61)  /* nothing usable there (e.g. no filesystem) */
#define MOOSK_EUCLEAN (-117) /* on-disk metadata is corrupt (linux EUCLEAN) */
#define MOOSK_ETIMEDOUT (-110)
#define MOOSK_EPIPE (-32)
#define MOOSK_EAFNOSUPPORT (-97)
#define MOOSK_ENOTSOCK (-88)
#define MOOSK_EADDRNOTAVAIL (-99)
#define MOOSK_ENOTCONN (-107)

/* Capability bits: per-task mask, inherited on spawn/thread_create;
 * kernel tasks hold MOOSK_CAP_ALL. Irreversibly droppable via
 * MOOSK_SYS_CAP_DROP. Checked by the sensitive syscalls. */
#define MOOSK_CAP_SPAWN (1UL << 0)  /* may MOOSK_SYS_SPAWN child tasks */
#define MOOSK_CAP_THREAD (1UL << 1) /* may MOOSK_SYS_THREAD_CREATE */
#define MOOSK_CAP_ALL 0x3UL

#endif /* MOOSK_H */
