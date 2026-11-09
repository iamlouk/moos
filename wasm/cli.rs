//! `moos-wasm` command-line interface: the host-side tool driving the
//! engine (decode/validate one-shots + the resident `serve` line protocol
//! used by runwast.py). Errors go to stderr with a non-zero exit code.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// moos(k) WebAssembly engine — host CLI tool
#[derive(Parser)]
#[command(name = "moos-wasm", version, about)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Decode a .wasm file and print a module summary
    Dump {
        /// wasm module file
        file: PathBuf,
    },
    /// Decode + validate a .wasm file (exit 0 = valid)
    Validate {
        /// wasm module file
        file: PathBuf,
    },
    /// Resident line protocol on stdio, driven by runwast.py
    /// (`load ID FILE`, `invoke ID FIELD ARGS`, `validate FILE`, ...)
    Serve {
        /// execution backend
        #[arg(long, default_value = "interp")]
        backend: Backend,
    },
}

#[derive(Clone, Copy, Debug, Default, clap::ValueEnum)]
enum Backend {
    #[default]
    Interp,
    JIT,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    match run(&cli) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{}", e);
            ExitCode::FAILURE
        }
    }
}

fn run(cli: &Cli) -> Result<(), moos_wasm::Error> {
    match &cli.cmd {
        Cmd::Dump { file } => {
            let bytes = read(file)?;
            let m = moos_wasm::binary::decode(&bytes)?;
            print!("{}", m.dump());
            Ok(())
        }
        Cmd::Validate { file } => {
            let bytes = read(file)?;
            let m = moos_wasm::binary::decode(&bytes)?;
            moos_wasm::validate::validate(&m)?;
            println!("ok");
            Ok(())
        }
        Cmd::Serve { .. } => Err(moos_wasm::Error::Host(
            "serve is not implemented yet".into(),
        )),
    }
}

fn read(file: &PathBuf) -> Result<Vec<u8>, moos_wasm::Error> {
    std::fs::read(file).map_err(|e| {
        moos_wasm::Error::Host(format!("{}: {}", file.display(), e))
    })
}
