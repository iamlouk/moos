//! duild-specific dhallx extensions (std-only): filesystem helpers used to
//! write build configs in Dhall. Registered via `register_duild_extensions`,
//! evaluated through the `Context::set_custom_eval` hook. Naming uses nested
//! slashes (`duild/fs/glob`) — the lexer registers every `/`-prefix.
//!
//! No eval-time shell execution or file WRITES: the build graph stays
//! hermetic apart from these read-only fs probes.

use std::rc::Rc;

use crate::ast::{Expr, Parser};
use crate::{BuiltinDef, Context, Error, SLoc, GENUINE_SENTINEL};

fn genuine(msg: String) -> Error {
    Error::EvaluationError(
        crate::SLoc::unknown(),
        format!("{}: {}", GENUINE_SENTINEL, msg),
    )
}

/// Argument extraction failure is a REFUSAL (the application stays stuck —
/// the arg may become a literal after substitution), not a genuine error
fn arg_text(name: &str, args: &[Rc<Expr>], i: usize) -> Result<Rc<str>, Error> {
    match &*args[i] {
        crate::ast::Expr::Text { value: s, .. } => Ok(s.clone()),
        _ => Err(Error::EvaluationError(
            crate::SLoc::unknown(),
            format!("{}: expected a Text literal at arg {}", name, i),
        )),
    }
}

fn text_lit(s: String) -> Rc<Expr> {
    Rc::new(Expr::text(Rc::from(s.as_str()), crate::SLoc::unknown()))
}

fn list_lit(elems: Vec<Rc<Expr>>) -> Rc<Expr> {
    Rc::new(
        crate::ast::Expr::ListLiteral {
            elems: elems.into_iter().collect(),
            sloc: SLoc::unknown(),
        }
        .with_sloc(crate::SLoc::unknown()),
    )
}

/// Glob a pattern like `kernel/arch/*/*.cc` or `kernel/**/*.cc` (`*` matches
/// within one path segment, `**` any depth). Returns sorted matching paths,
/// spelled like the pattern (relative stays relative).
fn glob(ctx: &Context, pattern: &str) -> Result<Vec<String>, Error> {
    let segs: Vec<&str> = pattern.split('/').collect();
    let mut out = Vec::new();
    walk(ctx, &segs, 0, String::new(), &mut out)?;
    out.sort();
    Ok(out)
}

fn walk(
    ctx: &Context,
    segs: &[&str],
    i: usize,
    prefix: String,
    out: &mut Vec<String>,
) -> Result<(), Error> {
    if i == segs.len() {
        out.push(prefix);
        return Ok(());
    }
    let seg = segs[i];
    if seg == "**" {
        // `**` matches zero or more directories
        walk(ctx, segs, i + 1, prefix.clone(), out)?;
        let dir = if prefix.is_empty() { "." } else { &prefix };
        for entry in read_dir(ctx, dir)? {
            let p = join_seg(&prefix, &entry);
            if is_dir(&p) {
                walk(ctx, segs, i, p, out)?;
            }
        }
        return Ok(());
    }
    let dir = if prefix.is_empty() { "." } else { &prefix };
    if seg.contains('*') {
        for entry in read_dir(ctx, dir)? {
            if wildcard_match(seg, &entry) {
                let p = join_seg(&prefix, &entry);
                walk(ctx, segs, i + 1, p, out)?;
            }
        }
    } else {
        let p = join_seg(&prefix, seg);
        if std::path::Path::new(&p).exists() {
            walk(ctx, segs, i + 1, p, out)?;
        }
    }
    Ok(())
}

fn join_seg(prefix: &str, seg: &str) -> String {
    if prefix.is_empty() {
        if seg.is_empty() {
            "/".to_string() // leading `/` of an absolute pattern
        } else {
            seg.to_string()
        }
    } else if prefix == "/" {
        format!("/{}", seg)
    } else {
        format!("{}/{}", prefix, seg)
    }
}

fn read_dir(ctx: &Context, dir: &str) -> Result<Vec<String>, Error> {
    // every directory walked is a graph input: adding/removing a file in it
    // changes the glob result without changing any dhall file
    ctx.record_glob_dir(dir);
    let rd = std::fs::read_dir(dir)
        .map_err(|e| genuine(format!("duild/fs/glob: cannot read dir {}: {}", dir, e)))?;
    let mut out = Vec::new();
    for e in rd {
        let e = e.map_err(|e| genuine(format!("duild/fs/glob: {}", e)))?;
        out.push(e.file_name().to_string_lossy().into_owned());
    }
    Ok(out)
}

fn is_dir(p: &str) -> bool {
    std::path::Path::new(p).is_dir()
}

/// `*` matches any run of non-`/` characters (segment-local)
fn wildcard_match(pat: &str, s: &str) -> bool {
    let p: Vec<char> = pat.chars().collect();
    let t: Vec<char> = s.chars().collect();
    fn go(p: &[char], t: &[char]) -> bool {
        if p.is_empty() {
            return t.is_empty();
        }
        if p[0] == '*' {
            for k in 0..=t.len() {
                if go(&p[1..], &t[k..]) {
                    return true;
                }
            }
            return false;
        }
        !t.is_empty() && p[0] == t[0] && go(&p[1..], &t[1..])
    }
    go(&p, &t)
}

fn duild_eval(ctx: &Context, name: &str, args: &[Rc<Expr>]) -> Result<Rc<Expr>, Error> {
    match name {
        "duild/fs/glob" => {
            let pat = arg_text(name, args, 0)?;
            let matches = glob(ctx, &pat)?;
            Ok(list_lit(matches.into_iter().map(text_lit).collect()))
        }
        "duild/fs/read" => {
            let path = arg_text(name, args, 0)?;
            let s = std::fs::read_to_string(path.as_ref())
                .map_err(|e| genuine(format!("duild/fs/read: {}: {}", path, e)))?;
            Ok(text_lit(s))
        }
        "duild/fs/exists" => {
            let path = arg_text(name, args, 0)?;
            Ok(Rc::new(
                crate::ast::Expr::Bool {
                    value: std::path::Path::new(path.as_ref()).exists(),
                    sloc: SLoc::unknown(),
                }
                .with_sloc(crate::SLoc::unknown()),
            ))
        }
        _ => Err(Error::EvaluationError(
            crate::SLoc::unknown(),
            format!("no eval semantics for builtin `{}`", name),
        )),
    }
}

/// Shared local-file import fetcher used by both the `dhall` CLI and duild:
/// `~/x` via $HOME, `/x` absolute, else `base/x`, with `.`/`..` normalized
/// textually. `as Text`/`as Bytes` modes and remote/missing are handled by
/// the caller's match (this fn covers `Local` code imports plus text/bytes).
pub fn fetch_local_import(
    ctx: &Context,
    import: &crate::ast::ImportExpr,
    base: &str,
) -> Result<Rc<Expr>, Error> {
    use crate::ast::{ImportKind, ImportMode, Parser};
    let sloc = crate::SLoc::new(base, 0, 0);
    let resolve_local_path = |base: &str, path: &str| -> String {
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
        // `..` cancels a real segment; above the root of a relative path it
        // stays literal (`./../../x` is `../../x`, not `x`), and above `/` it
        // is dropped
        let absolute = joined.starts_with('/');
        let mut out: Vec<&str> = Vec::new();
        for seg in joined.split('/') {
            match seg {
                "" | "." => {}
                ".." => match out.last() {
                    Some(&last) if last != ".." => {
                        out.pop();
                    }
                    _ if absolute => {}
                    _ => out.push(".."),
                },
                s => out.push(s),
            }
        }
        let mut joined = out.join("/");
        if absolute {
            joined.insert(0, '/');
        }
        joined
    };
    // `text:` URLs (dhallx extension): the part after the scheme is a local
    // path read as raw UTF-8 Text; `as Text` is accepted, other modes are not
    if let Some(path) = match &import.kind {
        ImportKind::Remote(url) => url.strip_prefix("text:"),
        _ => None,
    } {
        if !matches!(import.mode, None | Some(ImportMode::Text)) {
            return Err(Error::Import(
                sloc,
                format!(
                    "`text:` imports only support `as Text`, not `as {:?}`",
                    import.mode
                ),
            ));
        }
        let full = resolve_local_path(base, path);
        let bytes = std::fs::read(&full)
            .map_err(|e| Error::Import(sloc.clone(), format!("{}: {}", full, e)))?;
        let s = String::from_utf8(bytes)
            .map_err(|e| Error::Import(sloc.clone(), format!("{}: not UTF-8: {}", full, e)))?;
        return Ok(Rc::new(Expr::text(Rc::from(s.as_str()), sloc)));
    }
    match &import.kind {
        ImportKind::Missing => Err(Error::Import(
            sloc,
            "`missing` import has no value".to_string(),
        )),
        ImportKind::Env(_) => Err(Error::Import(
            sloc,
            "env: imports are resolved through the Context env lookup".to_string(),
        )),
        ImportKind::Remote(url) => Err(Error::Import(
            sloc,
            format!("remote imports are not supported: {}", url),
        )),
        ImportKind::Local(path) => {
            let full = resolve_local_path(base, path);
            let bytes = std::fs::read(&full)
                .map_err(|e| Error::Import(sloc.clone(), format!("{}: {}", full, e)))?;
            match import.mode {
                Some(ImportMode::Text) => {
                    let s = String::from_utf8(bytes).map_err(|e| {
                        Error::Import(sloc.clone(), format!("{}: not UTF-8: {}", full, e))
                    })?;
                    Ok(Rc::new(Expr::text(Rc::from(s.as_str()), sloc)))
                }
                Some(ImportMode::Bytes) => {
                    let mut hex = String::with_capacity(bytes.len() * 2);
                    for b in &bytes {
                        hex.push_str(&format!("{:02x}", b));
                    }
                    Ok(Rc::new(
                        crate::ast::Expr::Bytes {
                            value: Rc::from(hex.as_str()),
                            sloc: SLoc::unknown(),
                        }
                        .with_sloc(sloc),
                    ))
                }
                Some(ImportMode::Location) => Err(Error::Import(
                    sloc,
                    "`as Location` imports are not supported yet".to_string(),
                )),
                None => {
                    let src = String::from_utf8(bytes).map_err(|e| {
                        Error::Import(sloc.clone(), format!("{}: not UTF-8: {}", full, e))
                    })?;
                    // Parse errors propagate as Error::Parse (NOT wrapped in
                    // Error::Import) so `?` (ImportAlt) does not recover them
                    Ok(Rc::new(Parser::parse_with_label_ctx(&full, &src, ctx)?))
                }
            }
        }
    }
}

/// Register the `duild/*` builtins on `ctx` (std-only extension point)
pub fn register_duild_extensions(ctx: &mut Context) {
    for (name, sig) in [
        ("duild/fs/glob", "Text -> List Text"),
        ("duild/fs/read", "Text -> Text"),
        ("duild/fs/exists", "Text -> Bool"),
    ] {
        let sig_node = Parser::parse_source_with_ctx(sig, ctx).expect("static sig must parse");
        ctx.register_builtin(BuiltinDef::with_sig(name, Rc::new(sig_node)));
    }
    ctx.set_custom_eval(Rc::new(duild_eval));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::eval::normalize;
    use crate::typecheck::typecheck;

    fn test_ctx() -> Context {
        let mut ctx = Context::new();
        crate::register_superset_builtins(&mut ctx);
        register_duild_extensions(&mut ctx);
        ctx.set_fetch_import(|ctx, import, base| {
            use crate::ast::ImportKind;
            let sloc = crate::SLoc::new(base, 0, 0);
            match &import.kind {
                ImportKind::Local(p) => {
                    let full = if p.starts_with('/') {
                        p.to_string()
                    } else {
                        format!("{}/{}", base, p)
                    };
                    let src = std::fs::read_to_string(&full)
                        .map_err(|e| Error::Import(sloc.clone(), format!("{}: {}", full, e)))?;
                    Ok(Rc::new(
                        Parser::parse_with_label_ctx(&full, &src, ctx)
                            .map_err(|e| Error::Import(sloc.clone(), format!("{}", e)))?,
                    ))
                }
                _ => Err(Error::Import(sloc, "unsupported in test".to_string())),
            }
        });
        ctx
    }

    fn norm(ctx: &Context, src: &str) -> String {
        let node = Rc::new(Parser::parse_source_with_ctx(src, ctx).unwrap());
        typecheck(ctx, &node).expect("should typecheck");
        format!("{}", normalize(ctx, &node))
    }

    #[test]
    fn fs_glob_read_exists() {
        let dir = std::env::temp_dir().join(format!("duild-ext-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("sub/deep")).unwrap();
        std::fs::write(dir.join("a.cc"), "a").unwrap();
        std::fs::write(dir.join("b.cc"), "b").unwrap();
        std::fs::write(dir.join("c.hh"), "c").unwrap();
        std::fs::write(dir.join("sub/deep/d.cc"), "d").unwrap();
        let root = dir.to_string_lossy().into_owned();
        let ctx = test_ctx();
        assert_eq!(
            norm(&ctx, &format!("duild/fs/glob \"{root}/*.cc\"")),
            format!("[\"{root}/a.cc\", \"{root}/b.cc\"]")
        );
        assert_eq!(
            norm(&ctx, &format!("duild/fs/glob \"{root}/**/*.cc\"")),
            format!("[\"{root}/a.cc\", \"{root}/b.cc\", \"{root}/sub/deep/d.cc\"]")
        );
        // every directory the walks read is recorded, deduped
        assert_eq!(
            ctx.glob_dirs(),
            vec![
                root.clone(),
                format!("{root}/sub"),
                format!("{root}/sub/deep")
            ]
        );
        assert_eq!(
            norm(&ctx, &format!("duild/fs/read \"{root}/a.cc\"")),
            "\"a\""
        );
        assert_eq!(
            norm(&ctx, &format!("duild/fs/exists \"{root}/a.cc\"")),
            "True"
        );
        assert_eq!(
            norm(&ctx, &format!("duild/fs/exists \"{root}/nope\"")),
            "False"
        );
        // read of a missing file is a loud (genuine) error
        let node = Rc::new(
            Parser::parse_source_with_ctx(&format!("duild/fs/read \"{root}/nope\""), &ctx).unwrap(),
        );
        typecheck(&ctx, &node).unwrap();
        let _ = normalize(&ctx, &node);
        assert!(ctx.take_eval_error().is_some());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// The duild dhall library (utils/duild/*.dhall) typechecks standalone with
    /// the duild extensions registered — the gate for the library schema
    #[test]
    fn duild_library_typechecks() {
        let manifest = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let lib = manifest.parent().unwrap().join("utils/duild/duild.dhall");
        let tc = manifest
            .parent()
            .unwrap()
            .join("utils/duild/toolchains.dhall");
        for path in [lib, tc] {
            let src = std::fs::read_to_string(&path).unwrap();
            let ctx = test_ctx();
            let node = Parser::parse_with_label_ctx(&path.to_string_lossy(), &src, &ctx).unwrap();
            let node = ctx.resolve_imports(&node).unwrap();
            typecheck(&ctx, &node).unwrap_or_else(|e| panic!("{}: {}", path.display(), e));
        }
    }
}
