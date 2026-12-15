#![allow(clippy::upper_case_acronyms)]
//! `moos-host` CLI: boot-load the arm64 bare-metal moosk kernel in-process on
//! an arm64 host. This is the only mode of the runner.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use moos_host::Error;

/// moos(k) host runner — boot-load the arm64 moosk kernel in-process
#[derive(Parser)]
#[command(name = "moos-host", version, about)]
struct Cli {
    /// arm64 moosk kernel ELF image to boot-load in-process
    #[arg(long, default_value = "build/aarch64-host/moosk")]
    kernel: PathBuf,
    /// host directory served to the guest through the emulated virtio-9p
    /// device (mounted by the guest as its "share")
    #[arg(long, default_value = ".")]
    share: PathBuf,
    /// number of emulated harts (one pthread per hart)
    #[arg(long, default_value = "4")]
    cpus: u32,
    /// run a single hart on the calling thread (no pthreads; timeslices
    /// still arrive via signals) — the single-threaded fallback
    #[arg(long)]
    no_threads: bool,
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
    let kernel = std::fs::read(&cli.kernel)
        .map_err(|e| Error::Host(format!("{}: {}", cli.kernel.display(), e)))?;
    moos_host::boot(&cli.kernel, &kernel, &cli.share, cli.cpus, cli.no_threads)
}
