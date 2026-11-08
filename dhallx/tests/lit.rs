//! Drive the lit/FileCheck suite under `tests/lit` from `cargo test`.
//!
//! Locates lit in the sibling LLVM checkout (`../../llvm-project`, overridable
//! with the `DHALL_LLVM_DIR` env var) and runs it against `tests/lit`,
//! pointing `%dhall` at the binary cargo built for this package
//! (`CARGO_BIN_EXE_dhall`).

use std::path::PathBuf;
use std::process::Command;

#[test]
fn lit_filecheck_suite() {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let lit_dir = manifest.join("tests/lit");

    let llvm_dir = std::env::var("DHALL_LLVM_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| manifest.parent().unwrap().parent().unwrap().join("llvm-project"));

    let lit_py = llvm_dir.join("llvm/utils/lit/lit.py");
    assert!(
        lit_py.exists(),
        "lit not found at {} (set DHALL_LLVM_DIR to the LLVM checkout)",
        lit_py.display()
    );

    let output = Command::new("python3")
        .arg(&lit_py)
        .arg("-v")
        .arg(&lit_dir)
        .env("DHALL_BIN", env!("CARGO_BIN_EXE_dhall"))
        .env(
            "DHALL_LLVM_BIN",
            llvm_dir.join("build/rel+deb/bin"),
        )
        .output()
        .expect("failed to spawn lit");

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    print!("{}", stdout);
    eprint!("{}", stderr);

    // Both real failures and XPASS (XFAIL-marked tests that pass) fail the
    // suite: the generator marks XFAIL only after running the emitted test
    // through FileCheck, so an XPASS means generator and lit disagree.
    // A "Failed  : N" summary line is only printed when N > 0; absence = 0.
    let parse_count = |prefix: &str| {
        stdout
            .lines()
            .find_map(|l| {
                let rest = l.trim().strip_prefix(prefix)?.trim_start();
                let rest = rest.strip_prefix(':')?;
                rest.split_whitespace().next()?.parse::<u64>().ok()
            })
            .unwrap_or(0)
    };
    let failed = parse_count("Failed");
    let xpass = parse_count("Unexpectedly Passed");
    let discovered = stdout
        .lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix("Total Discovered Tests:")
                .and_then(|rest| rest.trim().parse::<u64>().ok())
        })
        .unwrap_or(0);

    assert!(discovered > 0, "lit discovered no tests");
    assert_eq!(failed, 0, "lit suite has {} failing test(s)", failed);
    assert_eq!(xpass, 0, "lit suite has {} XPASS test(s)", xpass);
}
