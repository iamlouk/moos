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
    /// Boot the hosted moosk core in-process and run its builtin self-check
    Boot,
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
        Cmd::Boot => moos_host::boot_selfcheck(),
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
                Some(GuestKind::Elf) => {
                    // hosted core: boot moosk-as-OS in-process, mount the
                    // CWD as the guest share, run the ELF through the
                    // hosted syscall/VFS layer
                    moos_host::hosted::boot(None)?;
                    moos_host::hosted::register_run_task();
                    let cwd =
                        std::env::current_dir().map_err(|e| Error::Host(format!("cwd: {}", e)))?;
                    moos_host::hosted::mount_hostfs(cwd.to_str().unwrap(), "/share")?;
                    let guest_path = guest.display().to_string();
                    let moosk_path = format!("/share/{}", guest_path.trim_start_matches('/'));
                    match std::fs::read(&guest)
                        .map_err(|e| Error::Host(format!("{}: {}", guest_path, e)))
                        .and_then(|elf| moos_host::hosted::run_elf(&moosk_path, &elf, &full_args))
                    {
                        Ok(code) => Err(Error::Exit(code as u32)),
                        Err(e) => Err(e),
                    }
                }
                None => Err(Error::Host(format!(
                    "{}: not a moosk guest (no WASM/ELF magic)",
                    guest.display()
                ))),
            }
        }
    }
}

