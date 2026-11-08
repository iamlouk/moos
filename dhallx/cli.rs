//! `dhall` command-line interface: parse -> typecheck -> normalize -> output.
//!
//! Reads a Dhall expression from FILE (or stdin), typechecks it, normalizes
//! it, and prints the result as YAML (default), JSON (`--json`), or the
//! normalized Dhall expression itself (`--normalize`). With `--check`, only
//! typechecking is performed and the inferred type is printed. Errors are
//! reported on stderr with a non-zero exit code.

use std::fmt::Write as _;
use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use clap::Parser;

use dhallrs::ast::{Expr, ImportExpr, ImportKind, ImportMode, Node, Parser as DhallParser};
use dhallrs::eval::normalize;
use dhallrs::imports::{resolve_imports, ImportResolver};
#[cfg(feature = "std")]
use dhallrs::output::{to_json, to_yaml};
use dhallrs::typecheck::typecheck;
use dhallrs::{Error, SLoc};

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

    // Superset extensions (Natural/toHex, Natural/fromHex, fix, ...)
    dhallrs::builtins::register_superset_builtins();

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

    match run(&source, &path, &cli) {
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

fn run(source: &str, path: &str, cli: &Cli) -> Result<String, dhallrs::Error> {
    let node = DhallParser::parse_with_label(path, source)?;

    if cli.parse {
        return Ok(format!("{}\n", node));
    }

    // Imports and env: lookups are provided externally (filesystem +
    // process environment here; the lib itself never does I/O)
    let node = resolve_imports(&node, &CliResolver)?;

    let ty = typecheck(&node)?;

    if cli.check {
        return Ok(format!("{}\n", ty));
    }

    let value = normalize(&node);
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

/// The CLI's import resolver: local files from disk (relative to the
/// importing file), `env:` from the process environment, `~` via `$HOME`.
/// Remote imports and `as Location` are not supported by this CLI.
struct CliResolver;

impl ImportResolver for CliResolver {
    fn fetch(&self, import: &ImportExpr, base: &str) -> Result<std::rc::Rc<Node>, Error> {
        use std::rc::Rc;
        let sloc = SLoc::new(base, 0, 0);
        match &import.kind {
            ImportKind::Missing => Err(Error::Import(
                sloc,
                "`missing` import has no value".to_string(),
            )),
            ImportKind::Env(var) => match import.mode {
                None | Some(ImportMode::Text) => match std::env::var(var.as_ref()) {
                    Ok(v) => Ok(Rc::new(Node::text(Rc::from(v.as_str()), sloc))),
                    Err(_) => Err(Error::Import(
                        sloc,
                        format!("environment variable {} is not set", var),
                    )),
                },
                Some(_) => Err(Error::Import(
                    sloc,
                    "env: imports only support `as Text`".to_string(),
                )),
            },
            ImportKind::Remote(url) => Err(Error::Import(
                sloc,
                format!("remote imports are not supported by this CLI: {}", url),
            )),
            ImportKind::Local(path) => {
                let full = resolve_local_path(base, path);
                let bytes = std::fs::read(&full)
                    .map_err(|e| Error::Import(sloc.clone(), format!("{}: {}", full, e)))?;
                // NOTE: `sha256:` semantic hashes cover the CBOR encoding of
                // the resolved expression (the `binary-decode` feature, not
                // planned), so the hash is accepted but not verified here.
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
                        Ok(Rc::new(Node::new(Expr::Bytes(Rc::from(hex.as_str())), sloc)))
                    }
                    Some(ImportMode::Location) => Err(Error::Import(
                        sloc,
                        "`as Location` imports are not supported yet".to_string(),
                    )),
                    None => {
                        let src = String::from_utf8(bytes).map_err(|e| {
                            Error::Import(sloc.clone(), format!("{}: not UTF-8: {}", full, e))
                        })?;
                        Ok(Rc::new(DhallParser::parse_with_label(&full, &src)?))
                    }
                }
            }
        }
    }
}

/// Resolve an import path against the importing file's directory (`base`,
/// as computed by imports::base_dir; `"."` for stdin = cwd):
/// `~/x` via `$HOME`, `/x` absolute, otherwise `base/x`; then normalize
/// `.`/`..` segments textually.
fn resolve_local_path(base: &str, path: &str) -> String {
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
                if out.len() > 1 || (out.len() == 1 && out[0] != "") {
                    out.pop();
                } else if out.is_empty() {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    out.join("/")
}
