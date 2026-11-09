//! moos-wasm — host CLI tool for the moos(k) wasm engine.
//!
//! R1 exposes version/help only; the `serve` line protocol (driven by
//! runwast.py) and the one-shot validate/dump/run modes land together with
//! the engine in later commits.

use std::process::ExitCode;

const USAGE: &str = "\
moos-wasm — moos(k) WebAssembly engine (host CLI tool)

USAGE:
    moos-wasm --version          print version
    moos-wasm --help             print this help
    moos-wasm dump FILE.wasm     decode and print a module summary
    moos-wasm validate FILE.wasm decode + validate (exit 0 = valid)
    moos-wasm serve [--backend interp|jit]   resident line protocol (runwast.py)
";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("--version") | Some("-V") => {
            println!("moos-wasm {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("--help") | Some("-h") => {
            print!("{}", USAGE);
            ExitCode::SUCCESS
        }
        Some("dump") => match args.get(1) {
            Some(path) => match std::fs::read(path) {
                Ok(bytes) => match moos_wasm::binary::decode(&bytes) {
                    Ok(m) => {
                        print!("{}", m.dump());
                        ExitCode::SUCCESS
                    }
                    Err(e) => {
                        eprintln!("{}", e);
                        ExitCode::FAILURE
                    }
                },
                Err(e) => {
                    eprintln!("moos-wasm: cannot read {}: {}", path, e);
                    ExitCode::FAILURE
                }
            },
            None => {
                eprintln!("moos-wasm: dump needs a FILE\n{}", USAGE);
                ExitCode::FAILURE
            }
        },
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
