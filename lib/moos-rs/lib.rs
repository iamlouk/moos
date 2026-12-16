//! moos-rs — Rust user-space support for moos(k): `no_std`+`alloc` bindings
//! to the moosk syscall interface (lib/moosk/moosk/syscall.hh) plus the
//! nostd runtime glue (feature `user`: `_start`, panic handler, free-list
//! global allocator over the moosk mmap/munmap syscalls) that turns a
//! `no_main` bin crate into a moosk user ELF.

#![cfg_attr(not(feature = "std"), no_std)]
// project style: acronyms fully capitalized, not clippy default
#![allow(clippy::upper_case_acronyms)]
extern crate alloc;

pub mod freelist;
#[cfg(feature = "user")]
pub mod rt;
pub mod syscall;

use core::fmt;

/// moosk syscall error codes (the negative MOOSK_E* returns of
/// lib/moosk/moosk/syscall.hh; linux-ish errno values).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Error {
    Perm,
    NoEnt,
    Io,
    NoExec,
    BadF,
    Again,
    NoMem,
    Access,
    Fault,
    TooBig,
    Exist,
    IsDir,
    NoDev,
    Inval,
    MFile,
    NameTooLong,
    Range,
    NoSpc,
    Rofs,
    Spipe,
    NoSys,
    NotEmpty,
    TimedOut,
    Pipe,
    AfNoSupport,
    NotSock,
    AddrNotAvail,
    NotConn,
    Unknown(i64),
}

/// One row per kernel error code: (magnitude, variant, name). The single
/// source for `from_raw`, `code` and `Display`.
const ERRNOS: &[(i64, Error, &str)] = &[
    (1, Error::Perm, "EPERM"),
    (2, Error::NoEnt, "ENOENT"),
    (5, Error::Io, "EIO"),
    (7, Error::TooBig, "E2BIG"),
    (8, Error::NoExec, "ENOEXEC"),
    (9, Error::BadF, "EBADF"),
    (11, Error::Again, "EAGAIN"),
    (12, Error::NoMem, "ENOMEM"),
    (13, Error::Access, "EACCES"),
    (14, Error::Fault, "EFAULT"),
    (17, Error::Exist, "EEXIST"),
    (19, Error::NoDev, "ENODEV"),
    (21, Error::IsDir, "EISDIR"),
    (22, Error::Inval, "EINVAL"),
    (24, Error::MFile, "EMFILE"),
    (28, Error::NoSpc, "ENOSPC"),
    (29, Error::Spipe, "ESPIPE"),
    (30, Error::Rofs, "EROFS"),
    (32, Error::Pipe, "EPIPE"),
    (34, Error::Range, "ERANGE"),
    (36, Error::NameTooLong, "ENAMETOOLONG"),
    (38, Error::NoSys, "ENOSYS"),
    (39, Error::NotEmpty, "ENOTEMPTY"),
    (88, Error::NotSock, "ENOTSOCK"),
    (97, Error::AfNoSupport, "EAFNOSUPPORT"),
    (99, Error::AddrNotAvail, "EADDRNOTAVAIL"),
    (107, Error::NotConn, "ENOTCONN"),
    (110, Error::TimedOut, "ETIMEDOUT"),
];

impl Error {
    /// Map a raw syscall return (< 0 = -MOOSK_E*) to an Error.
    pub fn from_raw(rc: i64) -> Self {
        ERRNOS
            .iter()
            .find(|(c, _, _)| *c == -rc)
            .map(|(_, e, _)| *e)
            .unwrap_or(Error::Unknown(-rc))
    }

    /// The raw negative return code for this error.
    pub fn code(self) -> i64 {
        match self {
            Error::Unknown(c) => -c,
            _ => -ERRNOS
                .iter()
                .find(|(_, e, _)| *e == self)
                .map(|(c, _, _)| *c)
                .expect("every variant has an ERRNOS row"),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Unknown(c) => write!(f, "E{}", c),
            _ => f.write_str(
                ERRNOS
                    .iter()
                    .find(|(_, e, _)| e == self)
                    .map(|(_, _, name)| *name)
                    .expect("every variant has an ERRNOS row"),
            ),
        }
    }
}

/// Write `s` to fd 1; returns 0, or the raw (negative) error code.
pub fn puts(s: &str) -> i64 {
    match syscall::write(1, s.as_bytes()) {
        Ok(_) => 0,
        Err(e) => e.code(),
    }
}

/// Lift a raw syscall return into a Result: >= 0 is the value, < 0 an Error.
pub(crate) fn lift(rc: i64) -> Result<i64, Error> {
    if rc < 0 {
        Err(Error::from_raw(rc))
    } else {
        Ok(rc)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_roundtrip() {
        for rc in [
            -1i64, -2, -5, -8, -9, -11, -12, -13, -14, -17, -21, -22, -28, -30, -32, -34, -36, -38,
            -39, -88, -97, -99, -107, -110, -999,
        ] {
            assert_eq!(ERRNOS.len(), 28, "one row per distinct code");
            let e = Error::from_raw(rc);
            assert_eq!(e.code(), rc, "roundtrip of {}", rc);
        }
        assert_eq!(Error::from_raw(-2), Error::NoEnt);
        assert_eq!(Error::from_raw(-36), Error::NameTooLong);
        assert_eq!(Error::from_raw(-29), Error::Spipe);
        assert_eq!(format!("{}", Error::Spipe), "ESPIPE");
        assert_eq!(format!("{}", Error::NameTooLong), "ENAMETOOLONG");
        assert_eq!(format!("{}", Error::TimedOut), "ETIMEDOUT");
        assert_eq!(format!("{}", Error::Unknown(999)), "E999");
    }

    #[test]
    fn lift_ok_and_err() {
        assert_eq!(lift(0), Ok(0));
        assert_eq!(lift(42), Ok(42));
        assert_eq!(lift(-2), Err(Error::NoEnt));
    }
}
