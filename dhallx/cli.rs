//! `dhall` CLI: parse -> resolve imports -> typecheck -> normalize -> output
//! (YAML default, `--json`, `--normalize`, `--text`, `--check`, `--parse`).

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

#[cfg(feature = "std")]
use dhallrs::output::{to_json, to_yaml};
use dhallrs::register_superset_builtins;
use dhallrs::Context;

/// A Dhall language implementation: parse, typecheck, normalize, output.
#[derive(Parser)]
#[command(name = "dhall", version, about)]
struct Cli {
    /// Only parse and print the AST (no typechecking) — used by parser tests
    #[arg(long)]
    parse: bool,

    /// Only typecheck and print the inferred type
    #[arg(long)]
    check: bool,

    /// Print the normalized Dhall expression instead of a data format
    #[arg(long)]
    normalize: bool,

    /// Print the alpha-normalized expression: every bound variable renamed to
    /// `_` and re-indexed, so two alpha-equivalent terms print identically.
    /// Skips typechecking, because the dhall-lang alpha-normalization suite
    /// deliberately includes open terms.
    #[arg(long)]
    alpha_normalize: bool,

    /// Like the official `dhall text`: print a normalized Text value raw
    /// (no quotes/escapes); errors if the result is not Text
    #[arg(long)]
    text: bool,

    /// Print the result as JSON instead of YAML
    #[arg(long)]
    json: bool,

    /// Register an extension builtin set: `duild` adds the `duild/*` builtins
    /// (duild/fs/glob, duild/fs/read, duild/fs/exists) so the build configs can
    /// be typechecked outside the duild binary
    #[arg(long, value_name = "SET")]
    builtins: Option<String>,

    /// Pretty-print the parsed expression in canonical form (comments are
    /// re-emitted on their own lines); skips typechecking
    #[arg(long)]
    format: bool,

    /// With `--format`: exit nonzero when the input is not already in
    /// canonical form (for `make fmt-check`)
    #[arg(long, requires = "format")]
    format_check: bool,

    /// With `--format`: write the result back to the input file instead of
    /// stdout (requires a file argument)
    #[arg(long, requires = "format")]
    in_place: bool,

    /// Input file (reads stdin if omitted)
    file: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    // Standard builtins + superset extensions + the I/O callbacks
    let mut ctx = Context::new();
    register_superset_builtins(&mut ctx);
    match cli.builtins.as_deref() {
        None => {}
        Some("duild") => dhallrs::extensions::register_duild_extensions(&mut ctx),
        Some(other) => {
            eprintln!("unknown --builtins set `{}` (known: duild)", other);
            return ExitCode::FAILURE;
        }
    }
    ctx.set_env_lookup(|_ctx: &Context, name: &str| std::env::var(name).ok());
    ctx.set_fetch_import(dhallrs::extensions::fetch_local_import);

    let (source, path) = match &cli.file {
        Some(path) => match std::fs::read_to_string(path) {
            Ok(src) => (src, path.to_string_lossy().into_owned()),
            Err(e) => {
                eprintln!("{}: IO error: {}", path.display(), e);
                return ExitCode::FAILURE;
            }
        },
        None => {
            let mut buf = String::new();
            if let Err(e) = std::io::stdin().read_to_string(&mut buf) {
                eprintln!("<stdin>: IO error: {}", e);
                return ExitCode::FAILURE;
            }
            (buf, "<stdin>".to_string())
        }
    };

    match run(&source, &path, &cli, &ctx) {
        Ok(out) => {
            print!("{}", out);
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("{}", e);
            ExitCode::FAILURE
        }
    }
}

fn run(source: &str, path: &str, cli: &Cli, ctx: &Context) -> Result<String, dhallrs::Error> {
    // The pipeline stages (parse/resolve/typecheck/normalize) are Context
    // methods; the callbacks registered in main do the actual I/O. `--format`
    // parses on its own (it needs the comment trivia), so it goes first.
    if cli.format {
        let formatted = dhallrs::fmt::format_source(path, source, ctx)?;
        if cli.format_check {
            let same = formatted.trim_end_matches('\n') == source.trim_end_matches('\n');
            return if same {
                Ok(String::new())
            } else {
                Err(dhallrs::Error::Output(
                    dhallrs::SLoc::new(path, 0, 0),
                    format!(
                        "{} is not formatted (run `dhall --format --in-place`)",
                        path
                    ),
                ))
            };
        }
        if cli.in_place {
            let file = cli.file.as_ref().ok_or_else(|| {
                dhallrs::Error::Output(
                    dhallrs::SLoc::new(path, 0, 0),
                    "--in-place requires a file argument".to_string(),
                )
            })?;
            std::fs::write(file, &formatted)
                .map_err(|e| dhallrs::Error::IO(dhallrs::SLoc::new(path, 0, 0), e.to_string()))?;
            return Ok(String::new());
        }
        return Ok(formatted);
    }

    let node = ctx.parse(path, source)?;

    if cli.parse {
        return Ok(format!("{}\n", node));
    }

    if cli.alpha_normalize {
        let node = ctx.resolve_imports(&node)?;
        return Ok(format!("{}\n", dhallrs::eval::alpha_normalize(&node)));
    }

    let node = ctx.resolve_imports(&node)?;

    let ty = ctx.typecheck(&node)?;

    if cli.check {
        // print the inferred type in normal form (record fields sorted etc.)
        return Ok(format!("{}\n", ctx.normalize(&ty)));
    }

    let value = ctx.normalize(&node);
    // Surface the first genuine builtin-eval error poisoned during
    // normalization (normalize itself cannot fail)
    if let Some(msg) = ctx.take_eval_error() {
        return Err(dhallrs::Error::EvaluationError(
            dhallrs::SLoc::new(path, 0, 0),
            msg,
        ));
    }
    if cli.normalize {
        return Ok(format!("{}\n", value));
    }
    if cli.text {
        // no trailing newline: `dhall text` prints the raw text as-is
        return dhallrs::output::to_text(&value);
    }
    if cli.json {
        to_json(&value)
    } else {
        to_yaml(&value)
    }
}

#[cfg(test)]
mod lit {
    //! Drive the lit/FileCheck suite under tests/dhallx from `cargo test`
    //! (all lit tests of the repo live in the root tests/ dir; each Rust
    //! crate has this one #[test] driver pointing at its area).
    use std::path::PathBuf;
    use std::process::Command;

    /// `cargo test` does not build the bin, and a stale bin silently tests old
    /// behaviour, so refresh it before the suite runs.
    fn build_bin() {
        let out = Command::new(env!("CARGO"))
            .args(["build", "--bin", "dhall"])
            .output()
            .expect("failed to run cargo build");
        assert!(
            out.status.success(),
            "cargo build --bin dhall failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn lit_filecheck_suite() {
        build_bin();
        let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let lit_dir = manifest.parent().unwrap().join("tests").join("dhallx");

        let llvm_dir = std::env::var("DHALL_LLVM_DIR")
            .map(PathBuf::from)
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
                "DHALL_BIN",
                std::env::var("CARGO_BIN_EXE_dhall").unwrap_or_else(|_| {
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
                        .map(|p| target_dir.join(p).join("dhall"))
                        .find(|p| p.exists())
                        .unwrap_or_else(|| {
                            panic!(
                                "no dhall binary under {} — run `cargo build --bin dhall` first",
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
