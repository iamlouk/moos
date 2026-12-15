#![allow(clippy::upper_case_acronyms)]
//! `moos-host` CLI: run a moosk guest binary (WASM module or moosk user ELF)
//! in-process on the host.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

use moos_host::{Backend, Error, GuestKind};

/// moos(k) host runner — run moosk guests in-process on the host
#[derive(Parser)]
#[command(name = "moos-host", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Load and run a moosk guest binary (WASM module or moosk user ELF);
    /// the process exit code is the guest's exit code
    Run {
        /// guest binary (.wasm or ELF)
        guest: PathBuf,
        /// guest argv (passed through WASI `args` for WASM guests)
        args: Vec<String>,
        /// WASM execution backend
        #[arg(long, default_value = "interp")]
        backend: Backend,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(Error::Exit(code)) => ExitCode::from(code as u8),
        Err(e) => {
            eprintln!("{}", e);
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), Error> {
    match &cli.cmd {
        Cmd::Run {
            guest,
            args,
            backend,
        } => {
            let bytes = moos_host::read_guest(guest)?;
            // moosk convention: guest argv[0] is the guest path itself
            let mut full_args = vec![guest.display().to_string()];
            full_args.extend(args.iter().cloned());
            match moos_host::guest_kind(&bytes) {
                Some(GuestKind::Wasm) => moos_host::run_wasm(&bytes, &full_args, *backend),
                Some(GuestKind::Elf) => Err(Error::Host(format!(
                    "{}: moosk ELF guests are not wired up yet (hosted-core stage)",
                    guest.display()
                ))),
                None => Err(Error::Host(format!(
                    "{}: not a moosk guest (no WASM/ELF magic)",
                    guest.display()
                ))),
            }
        }
    }
}
