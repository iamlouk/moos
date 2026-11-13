//! `duild` CLI: render / build / list / clean for dhall-driven build graphs.

use std::path::PathBuf;
use std::process::ExitCode;

use clap::{Parser, Subcommand};

/// duild (dhall build): renders per-variant build.ninja from dhall
#[derive(Parser)]
#[command(name = "duild", version, about)]
struct Cli {
    /// Repository root (defaults to the current directory)
    #[arg(long, global = true)]
    root: Option<PathBuf>,

    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Evaluate a variant dhall file and write build/<id>/build.ninja +
    /// compile_commands.json (only when content changed)
    Render {
        /// Path to the variant dhall file
        variant: PathBuf,
    },
    /// Render, then run ninja in build/<id>/ (optionally specific targets)
    Build {
        variant: PathBuf,
        targets: Vec<String>,
    },
    /// List the variant's targets
    List {
        variant: PathBuf,
    },
    /// Remove build/<id>/ (or all of build/ with --all)
    Clean {
        variant: Option<PathBuf>,
        #[arg(long)]
        all: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let root = cli.root.unwrap_or_else(|| PathBuf::from("."));
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    let run = || -> Result<String, duild::Error> {
        match &cli.cmd {
        Cmd::Render { variant } => {
            let v = duild::render(&variant.to_string_lossy(), &root)?;
            Ok(format!("rendered build/{}/build.ninja ({} targets)", v.id, v.targets.len()))
        }
        Cmd::Build { variant, targets } => {
            let v = duild::render(&variant.to_string_lossy(), &root)?;
            let dir = duild::build_dir(&root, &v);
            let mut cmd = std::process::Command::new("ninja");
            cmd.arg("-C").arg(&dir);
            for t in targets {
                cmd.arg(t);
            }
            let status = cmd.status().map_err(|e| duild::Error::Io(format!("ninja: {}", e)))?;
            if !status.success() {
                std::process::exit(status.code().unwrap_or(1));
            }
            Ok(format!("built build/{}", v.id))
        }
        Cmd::List { variant } => {
            let v = duild::load_variant(&variant.to_string_lossy())?;
            let mut out = format!("variant {} ({} targets):\n", v.id, v.targets.len());
            for t in &v.targets {
                let kind = if t.phony() { "phony" } else { "rule" };
                out.push_str(&format!(
                    "  {:<8} {:<20} outputs={:?}\n",
                    kind, t.name, t.outputs
                ));
            }
            Ok(out)
        }
        Cmd::Clean { variant, all } => {
            if *all {
                let dir = root.join("build");
                std::fs::remove_dir_all(&dir).map_err(|e| duild::Error::Io(format!("{}", e)))?;
                Ok(format!("removed {}", dir.display()))
            } else {
                let variant = variant.clone().ok_or_else(|| {
                    duild::Error::Graph("clean needs a variant file or --all".to_string())
                })?;
                let v = duild::load_variant(&variant.to_string_lossy())?;
                let dir = duild::build_dir(&root, &v);
                std::fs::remove_dir_all(&dir).map_err(|e| duild::Error::Io(format!("{}", e)))?;
                Ok(format!("removed {}", dir.display()))
            }
        }
        }
    };
    match run() {
        Ok(msg) => {
            println!("{}", msg);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("duild: {}", e);
            ExitCode::FAILURE
        }
    }
}
