//! hello-rs — the example moosk Rust user ELF (user/hello-rs, built by the
//! user/ duild glob). Prints a greeting, then spawns another user binary
//! (argv[1], remaining args as its argv) via SPAWN and collects its exit code
//! via WAIT, proving the Rust syscall bindings end to end:
//!   run /bin/<arch>/hello-rs /bin/<arch>/tests hello
#![no_std]
#![no_main]

extern crate alloc;

use alloc::format;
use moos_rs::syscall::{self, StrRef};

fn puts(s: &str) -> i64 {
    match syscall::write(1, s.as_bytes()) {
        Ok(_) => 0,
        Err(e) => e.code(),
    }
}

#[no_mangle]
extern "C" fn moos_rs_main(argc: i64, argv: *const StrRef) -> i64 {
    let args = unsafe { core::slice::from_raw_parts(argv, argc as usize) };
    let rc = puts("hello-rs: hello from Rust user-space\n");
    if rc != 0 {
        return rc;
    }
    if args.len() < 2 {
        puts("hello-rs: usage: hello-rs <child-elf> [args...]\n");
        return 1;
    }
    let path = match core::str::from_utf8(unsafe { args[1].as_slice() }) {
        Ok(s) => s,
        Err(_) => return 1,
    };
    match syscall::spawn(path, &args[1..]) {
        Ok(id) => {
            puts(&format!("hello-rs: spawn: id={}\n", id));
            match syscall::wait(id) {
                Ok(code) => {
                    puts(&format!("hello-rs: wait: exit={}\n", code));
                    if code == 0 {
                        0
                    } else {
                        code
                    }
                }
                Err(e) => {
                    puts(&format!("hello-rs: wait failed: {}\n", e));
                    e.code()
                }
            }
        }
        Err(e) => {
            puts(&format!("hello-rs: spawn failed: {}\n", e));
            e.code()
        }
    }
}
