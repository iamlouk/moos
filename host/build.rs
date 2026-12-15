//! build.rs — compile the hosted moosk core (host/glue + the host-compilable
//! kernel/lib subset) with the host C++ compiler into a static archive the
//! moos-host binary links. This is the "magic host target's machine wrappers":
//! host/glue is on the include path, so kernel/config.hh picks up
//! glue/config.def and kernel/hal.hh picks up glue/arch/hal_arch.hh.

use std::env;
use std::path::PathBuf;
use std::process::Command;

fn main() {
    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").unwrap());
    let out = PathBuf::from(env::var("OUT_DIR").unwrap());
    let cxx = env::var("MOOS_HOST_CXX").unwrap_or_else(|_| "clang++".into());
    let ar = env::var("MOOS_HOST_AR").unwrap_or_else(|_| "ar".into());

    let glue = manifest.join("glue");
    let kernel = manifest.join("../kernel");
    let libmoosk = manifest.join("../lib/moosk");

    let sources = [
        // the host machine wrappers
        "glue/host-machine.cc",
        "glue/host-sched.cc",
        "glue/host-console.cc",
        "glue/host-core.cc",
        // lib/moosk hosted build
        "../lib/moosk/string.cc",
        "../lib/moosk/printf.cc",
        "../lib/moosk/alloc.cc",
        "../lib/moosk/new.cc",
        // the moosk kernel core subset the runner hosts
        "../kernel/dtb.cc",
        "../kernel/printk.cc",
        "../kernel/console.cc",
        "../kernel/vfs.cc",
        "../kernel/fs/fs.cc",
        "../kernel/fs/tmpfs.cc",
        "../kernel/fs/pipe.cc",
        "../kernel/elf.cc",
        "../kernel/syscall.cc",
        "../kernel/util.cc",
    ];

    let flags = [
        "-std=c++23",
        "-O2",
        "-g",
        "-DMOOSK_HOSTED",
        "-fno-exceptions",
        "-fno-rtti",
        "-fno-threadsafe-statics",
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Wno-unused-parameter",
    ];
    let includes = [
        glue.to_str().unwrap().to_string(),
        glue.join("arch").to_str().unwrap().to_string(),
        kernel.to_str().unwrap().to_string(),
        libmoosk.to_str().unwrap().to_string(),
        manifest.join("../lib").to_str().unwrap().to_string(),
    ];

    // header changes must recompile the glue too: watch the include dirs
    // (cargo watches a directory recursively)
    for dir in ["glue", "../kernel", "../lib/moosk", "../lib"] {
        println!("cargo:rerun-if-changed={}", manifest.join(dir).display());
    }

    let mut objs = Vec::new();
    for src in sources {
        let src_path = manifest.join(src);
        println!("cargo:rerun-if-changed={}", src_path.display());
        let obj = out.join(format!("{}.o", src.replace('/', "_")));
        let mut cmd = Command::new(&cxx);
        cmd.args(flags);
        for inc in &includes {
            cmd.arg("-I").arg(inc);
        }
        cmd.arg("-c").arg(&src_path).arg("-o").arg(&obj);
        let status = cmd
            .status()
            .unwrap_or_else(|e| panic!("failed to run {}: {}", cxx, e));
        if !status.success() {
            panic!("compiling {} failed", src_path.display());
        }
        objs.push(obj);
    }

    let lib = out.join("libmoos_host_core.a");
    println!("cargo:rerun-if-changed={}", lib.display());
    let status = Command::new(&ar)
        .arg("rcs")
        .arg(&lib)
        .args(&objs)
        .status()
        .unwrap_or_else(|e| panic!("failed to run {}: {}", ar, e));
    assert!(status.success(), "archiving the hosted core failed");

    println!("cargo:rustc-link-search=native={}", out.display());
    println!("cargo:rustc-link-lib=static=moos_host_core");
    // glue uses host libc/libc++ facilities (mmap, poll, dirent, ...)
    println!("cargo:rustc-link-lib=dylib=c++");
}
