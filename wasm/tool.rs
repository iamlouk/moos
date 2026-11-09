//! moos-wasm — host CLI tool for the moos(k) wasm engine.
//!
//! R1 exposes version/help only; the `serve` line protocol (driven by
//! runwast.py) and the one-shot validate/dump/run modes land together with
//! the engine in later commits.

use std::process::ExitCode;

const USAGE: &str = "\
moos-wasm — moos(k) WebAssembly engine (host CLI tool)

USAGE:
    moos-wasm --version     print version
    moos-wasm --help        print this help
";

fn main() -> ExitCode {
    let arg = std::env::args().nth(1);
    match arg.as_deref() {
        Some("--version") | Some("-V") => {
            println!("moos-wasm {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help") | Some("-h") => {
            print!("{}", USAGE);
            ExitCode::SUCCESS
        }
        Some(other) => {
            eprintln!("moos-wasm: unknown argument '{}'\n{}", other, USAGE);
            ExitCode::FAILURE
        }
        None => {
            eprint!("{}", USAGE);
            ExitCode::FAILURE
        }
    }
}
