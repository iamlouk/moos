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

/// Make a possibly-relative path absolute against the caller's cwd
fn absolutize(p: &PathBuf) -> PathBuf {
    if p.is_absolute() {
        p.clone()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(p)
    }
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
    List { variant: PathBuf },
    /// Print the variant's target config as JSON (used by utils/dhallconf.py)
    Config { variant: PathBuf },
    /// Apply a dhall generator function to a dhall argument expression and
    /// print the resulting Text (generated files: config.def, moos.dts)
    Text { generator: PathBuf, arg: String },
    /// Symlink the root compile_commands.json to the variant's file
    Compdb { variant: PathBuf },
    /// Remove build/<id>/ (or all of build/ with --all)
    Clean {
        variant: Option<PathBuf>,
        #[arg(long)]
        all: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let root = cli.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let root = std::fs::canonicalize(&root).unwrap_or(root);
    // Resolve the variant path against the caller's cwd before switching to
    // the repo root: dhall `duild/fs/glob` patterns and relative paths in the
    // variant files are repo-root-relative, and DUILD_ROOT lets variant dhall
    // spell absolute paths (byte-identical compiler invocations).
    let cli = Cli {
        root: Some(root.clone()),
        cmd: match cli.cmd {
            Cmd::Render { variant } => Cmd::Render {
                variant: absolutize(&variant),
            },
            Cmd::Build { variant, targets } => Cmd::Build {
                variant: absolutize(&variant),
                targets,
            },
            Cmd::List { variant } => Cmd::List {
                variant: absolutize(&variant),
            },
            Cmd::Config { variant } => Cmd::Config {
                variant: absolutize(&variant),
            },
            Cmd::Text { generator, arg } => Cmd::Text {
                generator: absolutize(&generator),
                arg,
            },
            Cmd::Compdb { variant } => Cmd::Compdb {
                variant: absolutize(&variant),
            },
            other => other,
        },
    };
    std::env::set_current_dir(&root).expect("chdir to repo root");
    std::env::set_var("DUILD_ROOT", &root);
    let run = || -> Result<String, duild::Error> {
        match &cli.cmd {
            Cmd::Render { variant } => {
                let v = duild::render(&variant.to_string_lossy(), &root)?;
                Ok(format!(
                    "rendered build/{}/build.ninja ({} targets)",
                    v.id,
                    v.targets.len()
                ))
            }
            Cmd::Build { variant, targets } => {
                let v = duild::render(&variant.to_string_lossy(), &root)?;
                let dir = duild::build_dir(&root, &v);
                let mut cmd = std::process::Command::new("ninja");
                cmd.arg("-C").arg(&dir);
                for t in targets {
                    cmd.arg(t);
                }
                let status = cmd
                    .status()
                    .map_err(|e| duild::Error::Io(format!("ninja: {}", e)))?;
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
            Cmd::Config { variant } => duild::config_json(&variant.to_string_lossy()),
            Cmd::Text { generator, arg } => duild::text_of(&generator.to_string_lossy(), arg),
            Cmd::Compdb { variant } => duild::compdb(&variant.to_string_lossy(), &root),
            Cmd::Clean { variant, all } => {
                if *all {
                    let dir = root.join("build");
                    std::fs::remove_dir_all(&dir)
                        .map_err(|e| duild::Error::Io(format!("{}", e)))?;
                    Ok(format!("removed {}", dir.display()))
                } else {
                    let variant = variant.clone().ok_or_else(|| {
                        duild::Error::Graph("clean needs a variant file or --all".to_string())
                    })?;
                    let v = duild::load_variant(&variant.to_string_lossy())?;
                    let dir = duild::build_dir(&root, &v);
                    std::fs::remove_dir_all(&dir)
                        .map_err(|e| duild::Error::Io(format!("{}", e)))?;
                    Ok(format!("removed {}", dir.display()))
                }
            }
        }
    };
    match run() {
        Ok(msg) => {
            // `text` writes a generated file verbatim: no trailing newline
            if matches!(cli.cmd, Cmd::Text { .. }) {
                print!("{}", msg);
            } else {
                println!("{}", msg);
            }
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("duild: {}", e);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod lit {
    //! Drive the lit/FileCheck suite under tests/duild from `cargo test`
    //! (same pattern as dhallx/cli.rs: one #[test] driver per crate).
    use std::path::PathBuf;
    use std::process::Command;

    #[test]
    fn lit_filecheck_suite() {
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let lit_dir = manifest
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .join("tests")
            .join("duild");

        let llvm_dir = std::env::var("DHALL_LLVM_DIR")
            .map(PathBuf::from)
            .or_else(|_| {
                // DHALL_LLVM_BIN = <llvm-project>/build/rel+deb/bin
                std::env::var("DHALL_LLVM_BIN")
                    .ok()
                    .map(|b| {
                        PathBuf::from(b)
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .parent()
                            .unwrap()
                            .to_path_buf()
                    })
                    .ok_or(())
            })
            .unwrap_or_else(|_| {
                manifest
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("llvm-project")
            });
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
            .env(
                "DUILD_BIN",
                std::env::var("CARGO_BIN_EXE_duild").unwrap_or_else(|_| {
                    // unit tests in the bin target do not get CARGO_BIN_EXE_*,
                    // and `cargo test` does not build the bin itself: look for
                    // it next to the test executable (<target>/{debug,release})
                    let exe = std::env::current_exe().expect("current_exe");
                    // <target>/<profile>/deps/<test>-<hash> -> <target>
                    let target_dir = exe
                        .parent()
                        .and_then(|p| p.parent())
                        .and_then(|p| p.parent())
                        .expect("target dir");
                    ["debug", "release"]
                        .iter()
                        .map(|p| target_dir.join(p).join("duild"))
                        .find(|p| p.exists())
                        .unwrap_or_else(|| {
                            panic!(
                                "no duild binary under {} — run `cargo build --bin duild` first",
                                target_dir.display()
                            )
                        })
                        .to_string_lossy()
                        .into_owned()
                }),
            )
            .env("MOOS_LLVM_BIN", llvm_dir.join("build/rel+deb/bin"))
            .output()
            .expect("failed to spawn lit");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        print!("{}", stdout);
        eprint!("{}", stderr);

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
}
