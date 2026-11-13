//! `dhall` CLI: parse -> resolve imports -> typecheck -> normalize -> output
//! (YAML default, `--json`, `--normalize`, `--text`, `--check`, `--parse`).

use std::fmt::Write as _;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;
use std::rc::Rc;

use clap::Parser;

use dhallrs::ast::{Expr, ImportExpr, ImportKind, ImportMode, Node, Parser as DhallParser};
#[cfg(feature = "std")]
use dhallrs::output::{to_json, to_yaml};
use dhallrs::register_superset_builtins;
use dhallrs::{Context, Error, SLoc};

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

    /// Like the official `dhall text`: print a normalized Text value raw
    /// (no quotes/escapes); errors if the result is not Text
    #[arg(long)]
    text: bool,

    /// Print the result as JSON instead of YAML
    #[arg(long)]
    json: bool,

    /// Input file (reads stdin if omitted)
    file: Option<PathBuf>,
}

fn main() -> ExitCode {
    let cli = Cli::parse();

    // Standard builtins + superset extensions + the I/O callbacks
    let mut ctx = Context::new();
    register_superset_builtins(&mut ctx);
    ctx.set_env_lookup(|_ctx: &Context, name: &str| std::env::var(name).ok());
    ctx.set_fetch_import(|ctx: &Context, import: &ImportExpr, base: &str| {
        // `base` is the directory of the importing file ("." for stdin)
        let resolve_local_path = |base: &str, path: &str| -> String {
            // `~/x` via `$HOME`, `/x` absolute, else `base/x`; `.`/`..`
            // segments normalized textually
            let joined = if let Some(rest) = path.strip_prefix("~/") {
                match std::env::var("HOME") {
                    Ok(home) => format!("{}/{}", home.trim_end_matches('/'), rest),
                    Err(_) => path.to_string(),
                }
            } else if path.starts_with('/') {
                path.to_string()
            } else {
                format!("{}/{}", base, path)
            };
            let mut out: Vec<&str> = Vec::new();
            for seg in joined.split('/') {
                match seg {
                    "" if out.is_empty() => out.push(""), // keep a leading `/`
                    "" | "." => {}
                    ".." => {
                        // pop the last segment; at the absolute root ([""]) stay,
                        // in a relative path with nothing left keep the `..`
                        if out.len() > 1 || (out.len() == 1 && !out[0].is_empty()) {
                            out.pop();
                        } else if out.is_empty() {
                            out.push("..");
                        }
                    }
                    s => out.push(s),
                }
            }
            out.join("/")
        };
        let sloc = SLoc::new(base, 0, 0);
        match &import.kind {
            ImportKind::Missing => Err(Error::Import(
                sloc,
                "`missing` import has no value".to_string(),
            )),
            // unreachable through resolve_imports: `env:` is intercepted there
            ImportKind::Env(_) => Err(Error::Import(
                sloc,
                "env: imports are resolved through the Context env lookup".to_string(),
            )),
            ImportKind::Remote(url) => Err(Error::Import(
                sloc,
                format!("remote imports are not supported by this CLI: {}", url),
            )),
            ImportKind::Local(path) => {
                let full = resolve_local_path(base, path);
                let bytes = std::fs::read(&full)
                    .map_err(|e| Error::Import(sloc.clone(), format!("{}: {}", full, e)))?;
                // NOTE: `sha256:` hashes cover the CBOR encoding (the
                // `binary-decode` feature, not planned); accepted unchecked.
                match import.mode {
                    Some(ImportMode::Text) => {
                        let s = String::from_utf8(bytes).map_err(|e| {
                            Error::Import(sloc.clone(), format!("{}: not UTF-8: {}", full, e))
                        })?;
                        Ok(Rc::new(Node::text(Rc::from(s.as_str()), sloc)))
                    }
                    Some(ImportMode::Bytes) => {
                        let mut hex = String::with_capacity(bytes.len() * 2);
                        for b in &bytes {
                            let _ = write!(hex, "{:02x}", b);
                        }
                        Ok(Rc::new(Node::new(
                            Expr::Bytes(Rc::from(hex.as_str())),
                            sloc,
                        )))
                    }
                    Some(ImportMode::Location) => Err(Error::Import(
                        sloc,
                        "`as Location` imports are not supported yet".to_string(),
                    )),
                    None => {
                        let src = String::from_utf8(bytes).map_err(|e| {
                            Error::Import(sloc.clone(), format!("{}: not UTF-8: {}", full, e))
                        })?;
                        Ok(Rc::new(DhallParser::parse_with_label_ctx(
                            &full, &src, ctx,
                        )?))
                    }
                }
            }
        }
    });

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
    // methods; the callbacks registered in main do the actual I/O.
    let node = ctx.parse(path, source)?;

    if cli.parse {
        return Ok(format!("{}\n", node));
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
        return match &value.expr {
            // no trailing newline: `dhall text` prints the raw text as-is
            Expr::Text(s) => Ok(s.to_string()),
            Expr::InterpolatedText(parts) => {
                // already normalized: no embedded expressions remain
                let mut s = String::new();
                for part in parts {
                    match part {
                        dhallrs::ast::InterpolationPart::Text(t) => s.push_str(t),
                        dhallrs::ast::InterpolationPart::Expr(_) => {
                            return Err(Error::Output(
                                value.sloc.clone(),
                                "cannot print non-Text value with --text".to_string(),
                            ))
                        }
                    }
                }
                Ok(s)
            }
            _ => Err(Error::Output(
                value.sloc.clone(),
                "cannot print non-Text value with --text".to_string(),
            )),
        };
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

    #[test]
    fn lit_filecheck_suite() {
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
                    manifest
                        .parent()
                        .unwrap()
                        .join("build/dhallx/debug/dhall")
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
