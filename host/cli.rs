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
    /// aarch64 moosk kernel ELF image to boot-load in-process (the same
    /// binary QEMU boots; differs only in the synthesized device tree)
    #[arg(long, default_value = "build/aarch64-qemu/moosk")]
    kernel: PathBuf,
    /// host directory served to the guest: through the direct hostfs
    /// device by default, or the virtio-9p device with --9p
    #[arg(long, default_value = ".")]
    share: PathBuf,
    /// number of emulated harts (one pthread per hart)
    #[arg(long, default_value = "4")]
    cpus: u32,
    /// run a single hart on the calling thread (no pthreads; timeslices
    /// still arrive via signals) — the single-threaded fallback
    #[arg(long)]
    no_threads: bool,
    /// use the emulated virtio-9p device (kernel's existing 9p driver) for
    /// file access instead of the default direct hostfs device
    #[arg(long = "9p", visible_alias = "p9")]
    p9: bool,
    /// guest bootargs (run as shell input, ';' separated, like QEMU -append)
    #[arg(long)]
    bootargs: Option<String>,
}

fn env_or(name: &str, def: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| def.to_string())
}

fn main() -> ExitCode {
    let mut cli = Cli::parse();
    // env fallbacks (used by tests/debuggers that cannot pass argv easily)
    if std::env::var("MOOS_HOST_KERNEL").is_ok() {
        cli.kernel = PathBuf::from(env_or("MOOS_HOST_KERNEL", ""));
    }
    if std::env::var("MOOS_HOST_SHARE").is_ok() {
        cli.share = PathBuf::from(env_or("MOOS_HOST_SHARE", ""));
    }
    if let Ok(v) = std::env::var("MOOS_HOST_CPUS") {
        cli.cpus = v.parse().unwrap_or(cli.cpus);
    }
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
    moos_host::boot(
        &kernel,
        &cli.share,
        cli.cpus,
        cli.no_threads,
        cli.p9,
        cli.bootargs.as_deref(),
    )
}
