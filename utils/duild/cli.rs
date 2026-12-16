//! `duild` CLI: render / build / list / clean for dhall-driven build graphs.

use std::path::{Path, PathBuf};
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

fn cwd() -> Result<PathBuf, duild::Error> {
    std::env::current_dir().map_err(|e| duild::Error::Io(format!("current directory: {}", e)))
}

/// Make a possibly-relative path absolute against the caller's cwd
fn absolutize(p: &Path) -> Result<PathBuf, duild::Error> {
    if p.is_absolute() {
        Ok(p.to_path_buf())
    } else {
        Ok(cwd()?.join(p))
    }
}

/// `clean` on a directory that is already gone is a no-op, not an error
fn remove_dir(dir: &Path) -> Result<(), duild::Error> {
    match std::fs::remove_dir_all(dir) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(duild::Error::Io(format!("{}: {}", dir.display(), e))),
    }
}

/// Write a ninja depfile for `deps` (absolute paths) at `path`, with the
/// dependencies spelled relative to the depfile's directory. Ninja runs from
/// the build dir and the depfile lives there, so the paths stay valid when the
/// whole repo is moved. The Makefile target is the edge OUTPUT — the depfile
/// path minus its `.d` suffix (ninja discards a depfile that does not mention
/// the output, which would leave the edge permanently dirty).
fn write_depfile(path: &Path, deps: &[String], root: &Path) -> Result<(), duild::Error> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let target = name.strip_suffix(".d").ok_or_else(|| {
        duild::Error::Graph(format!(
            "depfile `{}` must end in `.d`: ninja derives the edge output from the \
             depfile name minus that suffix",
            path.display()
        ))
    })?;
    let mut out = String::new();
    out.push_str(target);
    out.push(':');
    for d in deps {
        let abs = root.join(d);
        // a dependency that is not there regenerates forever and never gets
        // rebuilt: ninja cannot track a missing input
        if !abs.exists() {
            return Err(duild::Error::Io(format!(
                "depfile {}: entry {} does not exist",
                path.display(),
                abs.display()
            )));
        }
        let rel = pathdiff(dir, &abs);
        out.push(' ');
        out.push_str(&rel.to_string_lossy().replace(' ', "\\ "));
    }
    out.push('\n');
    std::fs::write(path, out).map_err(|e| duild::Error::Io(format!("{}: {}", path.display(), e)))
}

/// `path` expressed relative to `base`, both absolute and already normalized
fn pathdiff(base: &Path, path: &Path) -> PathBuf {
    let mut b = base.components().peekable();
    let mut p = path.components().peekable();
    while b.peek().is_some() && b.peek() == p.peek() {
        b.next();
        p.next();
    }
    let mut out = PathBuf::new();
    for _ in b {
        out.push("..");
    }
    for c in p {
        out.push(c);
    }
    out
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
    /// print the resulting Text (generated files: config.def, moos.dts).
    /// With `--depfile`, also write a ninja depfile naming every dhall file the
    /// generator and its argument imported, so the target needs no
    /// hand-maintained `inputs` list.
    Text {
        generator: PathBuf,
        arg: String,
        #[arg(long)]
        depfile: Option<PathBuf>,
    },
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
    // `text` writes a generated file verbatim: no trailing newline
    let verbatim = matches!(cli.cmd, Cmd::Text { .. });
    match run(cli) {
        Ok(msg) => {
            if verbatim {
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

fn run(cli: Cli) -> Result<String, duild::Error> {
    let root = match &cli.root {
        Some(r) => absolutize(r)?,
        None => cwd()?,
    };
    let root = std::fs::canonicalize(&root)
        .map_err(|e| duild::Error::Io(format!("--root {}: {}", root.display(), e)))?;
    // Resolve the variant path against the caller's cwd before switching to
    // the repo root: dhall `duild/fs/glob` patterns and relative paths in the
    // variant files are repo-root-relative. `text` is the exception — its
    // generator is repo-relative, so it is left alone and resolved after the
    // chdir.
    let cmd = match cli.cmd {
        Cmd::Render { variant } => Cmd::Render {
            variant: absolutize(&variant)?,
        },
        Cmd::Build { variant, targets } => Cmd::Build {
            variant: absolutize(&variant)?,
            targets,
        },
        Cmd::List { variant } => Cmd::List {
            variant: absolutize(&variant)?,
        },
        Cmd::Config { variant } => Cmd::Config {
            variant: absolutize(&variant)?,
        },
        Cmd::Compdb { variant } => Cmd::Compdb {
            variant: absolutize(&variant)?,
        },
        // the depfile is written after the chdir, so pin it to the caller's cwd
        Cmd::Text {
            generator,
            arg,
            depfile,
        } => Cmd::Text {
            generator,
            arg,
            depfile: match depfile {
                Some(p) => Some(absolutize(&p)?),
                None => None,
            },
        },
        other => other,
    };
    std::env::set_current_dir(&root)
        .map_err(|e| duild::Error::Io(format!("chdir to {}: {}", root.display(), e)))?;
    match &cmd {
        Cmd::Render { variant } => {
            let v = duild::render(&variant.to_string_lossy(), &root)?;
            Ok(format!(
                "rendered {}/{}/build.ninja ({} targets)",
                duild::BUILD_DIR,
                v.id,
                v.targets.len()
            ))
        }
        Cmd::Build { variant, targets } => {
            let v = duild::render(&variant.to_string_lossy(), &root)?;
            // ninja would say "unknown target `nope`" with no hint that the id
            // or the variant is the thing that is wrong
            for t in targets {
                if !v.targets.iter().any(|known| &known.name == t) {
                    return Err(duild::Error::Graph(format!(
                        "variant `{}` has no target `{}` (`duild list {}` shows them)",
                        v.id,
                        t,
                        variant.display()
                    )));
                }
            }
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
            Ok(format!("built {}/{}", duild::BUILD_DIR, v.id))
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
        Cmd::Text {
            generator,
            arg,
            depfile,
        } => {
            let (text, deps) = duild::text_of_with_deps(&generator.to_string_lossy(), arg)?;
            if let Some(path) = depfile {
                write_depfile(path, &deps, &root)?;
            }
            Ok(text)
        }
        Cmd::Compdb { variant } => duild::compdb(&variant.to_string_lossy(), &root),
        Cmd::Clean { variant, all } => {
            if *all {
                if variant.is_some() {
                    return Err(duild::Error::Graph(
                        "clean --all removes every variant; drop the variant argument".to_string(),
                    ));
                }
                let dir = root.join(duild::BUILD_DIR);
                remove_dir(&dir)?;
                Ok(format!("removed {}", dir.display()))
            } else {
                let variant = variant.clone().ok_or_else(|| {
                    duild::Error::Graph("clean needs a variant file or --all".to_string())
                })?;
                let v = duild::load_variant(&variant.to_string_lossy())?;
                let dir = duild::build_dir(&root, &v);
                remove_dir(&dir)?;
                Ok(format!("removed {}", dir.display()))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    //! `write_depfile` is the one place duild writes a ninja depfile, and both
    //! of its invariants are silent-failure shaped.
    use super::*;
    use std::fs;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("duild-dep-{}-{}", name, std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("build")).unwrap();
        d
    }

    #[test]
    fn depfile_names_the_edge_output_and_rejects_bad_input() {
        let root = scratch("names");
        fs::write(root.join("gen.dhall"), "").unwrap();
        let dep = root.join("build/gen.d");
        write_depfile(&dep, &["gen.dhall".to_string()], &root).unwrap();
        let body = fs::read_to_string(&dep).unwrap();
        assert!(body.starts_with("gen: "), "{}", body);
        assert!(body.contains("../gen.dhall"), "{}", body);

        let err = write_depfile(&root.join("build/gen.dep"), &[], &root)
            .unwrap_err()
            .to_string();
        assert!(err.contains("must end in `.d`"), "{}", err);

        let err = write_depfile(&dep, &["gone.dhall".to_string()], &root)
            .unwrap_err()
            .to_string();
        assert!(
            err.contains("gone.dhall") && err.contains("does not exist"),
            "{}",
            err
        );
        fs::remove_dir_all(&root).unwrap();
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
                // <repo>/utils/duild -> <repo>/.. -> the llvm-project checkout
                // that sits next to the repo (the same layout tests/lit.cfg.py
                // derives from MOOS_LLVM_BIN)
                manifest
                    .parent()
                    .unwrap()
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
