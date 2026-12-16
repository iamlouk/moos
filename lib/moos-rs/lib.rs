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

impl Error {
    /// Map a raw syscall return (< 0 = -MOOSK_E*) to an Error.
    pub fn from_raw(rc: i64) -> Self {
        match -rc {
            1 => Error::Perm,
            2 => Error::NoEnt,
            5 => Error::Io,
            8 => Error::NoExec,
            9 => Error::BadF,
            11 => Error::Again,
            12 => Error::NoMem,
            13 => Error::Access,
            14 => Error::Fault,
            7 => Error::TooBig,
            17 => Error::Exist,
            21 => Error::IsDir,
            19 => Error::NoDev,
            22 => Error::Inval,
            24 => Error::MFile,
            32 => Error::Pipe,
            28 => Error::NoSpc,
            30 => Error::Rofs,
            34 => Error::Range,
            36 => Error::NameTooLong,
            38 => Error::NoSys,
            39 => Error::NotEmpty,
            110 => Error::TimedOut,
            97 => Error::AfNoSupport,
            88 => Error::NotSock,
            99 => Error::AddrNotAvail,
            107 => Error::NotConn,
            other => Error::Unknown(other),
        }
    }

    /// The raw negative return code for this error.
    pub fn code(self) -> i64 {
        match self {
            Error::Perm => -1,
            Error::NoEnt => -2,
            Error::Io => -5,
            Error::TooBig => -7,
            Error::NoExec => -8,
            Error::BadF => -9,
            Error::Again => -11,
            Error::NoMem => -12,
            Error::Access => -13,
            Error::Fault => -14,
            Error::Exist => -17,
            Error::NoDev => -19,
            Error::IsDir => -21,
            Error::Inval => -22,
            Error::MFile => -24,
            Error::NoSpc => -28,
            Error::Rofs => -30,
            Error::Pipe => -32,
            Error::NameTooLong => -36,
            Error::Range => -34,
            Error::NoSys => -38,
            Error::NotEmpty => -39,
            Error::TimedOut => -110,
            Error::AfNoSupport => -97,
            Error::NotSock => -88,
            Error::AddrNotAvail => -99,
            Error::NotConn => -107,
            Error::Unknown(c) => -c,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Error::Perm => "EPERM",
            Error::NoEnt => "ENOENT",
            Error::Io => "EIO",
            Error::NoExec => "ENOEXEC",
            Error::BadF => "EBADF",
            Error::Again => "EAGAIN",
            Error::NoMem => "ENOMEM",
            Error::Access => "EACCES",
            Error::Fault => "EFAULT",
            Error::TooBig => "E2BIG",
            Error::Exist => "EEXIST",
            Error::IsDir => "EISDIR",
            Error::NoDev => "ENODEV",
            Error::Inval => "EINVAL",
            Error::MFile => "EMFILE",
            Error::NameTooLong => "ENAMETOOLONG",
            Error::Range => "ERANGE",
            Error::NoSpc => "ENOSPC",
            Error::Rofs => "EROFS",
            Error::NoSys => "ENOSYS",
            Error::NotEmpty => "ENOTEMPTY",
            Error::TimedOut => "ETIMEDOUT",
            Error::Pipe => "EPIPE",
            Error::AfNoSupport => "EAFNOSUPPORT",
            Error::NotSock => "ENOTSOCK",
            Error::AddrNotAvail => "EADDRNOTAVAIL",
            Error::NotConn => "ENOTCONN",
            Error::Unknown(c) => return write!(f, "E{}", c),
        };
        f.write_str(name)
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
            let e = Error::from_raw(rc);
            assert_eq!(e.code(), rc, "roundtrip of {}", rc);
        }
        assert_eq!(Error::from_raw(-2), Error::NoEnt);
        assert_eq!(Error::from_raw(-36), Error::NameTooLong);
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
