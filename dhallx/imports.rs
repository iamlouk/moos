//! Externally-provided import resolution.
//!
//! The library never performs I/O itself (it stays `no_std`-compatible), so
//! resolving imports — local paths (`./x.dhall`), remote URLs, `missing`,
//! and `l ? r` alternatives — goes through the fetch callback on the
//! crate-root [`Context`], and `env:VAR` imports through its env lookup
//! callback. The `dhall` CLI backs them with the filesystem and process
//! environment; a `no_std` embedder can back them with whatever store it
//! has.
//!
//! Call [`resolve_imports`] on a parsed expression before typechecking or
//! normalizing: it replaces every `Expr::Import` / `Expr::ImportAlt` node
//! with the resolved expression. `sha256:` semantic hashes are carried on
//! the import but verification is the resolver's job (the standard hashes
//! the CBOR encoding of the resolved expression, i.e. the `binary-decode`
//! feature, which is not planned here — the CLI accepts hashes unchecked).

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec::Vec;
use hashbrown::HashMap;

use crate::ast::{Expr, ImportExpr, ImportKind, ImportMode, Node, VarDef};
use crate::{Context, Error, SLoc};

/// Resolve all imports in `node` using `ctx`'s callbacks, returning the
/// resolved expression. Imports are fetched once (cached per
/// base+import), import cycles are reported as errors, and `l ? r` is
/// lazy: `r` is only resolved when `l` fails.
pub fn resolve_imports(ctx: &Context, node: &Node) -> Result<Rc<Node>, Error> {
    let mut c = Ctx {
        ctx,
        cache: HashMap::new(),
        stack: Vec::new(),
    };
    c.go(node)
}

struct Ctx<'a> {
    ctx: &'a Context,
    /// `base|kind|hash|mode` -> resolved expression
    cache: HashMap<String, Rc<Node>>,
    /// file labels currently being resolved (cycle detection)
    stack: Vec<Rc<str>>,
}

/// The directory part of a file label (`"<stdin>"` -> `"."`)
fn base_dir(file: &str) -> String {
    match file.rfind('/') {
        Some(i) => file[..i].to_string(),
        None => String::from("."),
    }
}

impl Ctx<'_> {
    fn go(&mut self, node: &Node) -> Result<Rc<Node>, Error> {
        let sloc = node.sloc.clone();
        match &node.expr {
            Expr::Import(imp) => self.resolve_one(node, imp),
            Expr::ImportAlt { left, right } => match self.go(left) {
                // lazy: if `left` resolves, `right` is never fetched
                Ok(l) => Ok(l),
                // `?` recovers only from resolution failures (`Error::Import`):
                // parse/type errors of a fetched expression and import cycles
                // are hard errors (dhall-lang's DontRecover* tests)
                Err(Error::Import(..)) => self.go(right),
                Err(e) => Err(e),
            },
            Expr::Lambda { binder, body } => {
                let binder = self.remap_binder(binder)?;
                let body = self.go(body)?;
                Ok(Rc::new(Node::new(Expr::Lambda { binder, body }, sloc)))
            }
            Expr::Forall { binder, body } => {
                let binder = self.remap_binder(binder)?;
                let body = Box::new(self.go(body)?.as_ref().clone());
                Ok(Rc::new(Node::new(Expr::Forall { binder, body }, sloc)))
            }
            Expr::Let {
                binder,
                value,
                body,
            } => {
                let value = self.go(value)?;
                let mut binder = self.remap_binder(binder)?;
                Rc::get_mut(&mut binder).unwrap().value = Some(value.clone());
                let body = Box::new(self.go(body)?.as_ref().clone());
                Ok(Rc::new(Node::new(
                    Expr::Let {
                        binder,
                        value,
                        body,
                    },
                    sloc,
                )))
            }
            other => {
                let mut err: Option<Error> = None;
                let new_expr = crate::eval::map_children(other, &mut |c| match self.go(c) {
                    Ok(n) => n.as_ref().clone(),
                    Err(e) => {
                        if err.is_none() {
                            err = Some(e);
                        }
                        c.clone()
                    }
                });
                if let Some(e) = err {
                    return Err(e);
                }
                Ok(Rc::new(Node::new(new_expr, sloc)))
            }
        }
    }

    /// Fetch one import, then recursively resolve imports inside it
    fn resolve_one(&mut self, node: &Node, imp: &ImportExpr) -> Result<Rc<Node>, Error> {
        let base = base_dir(&node.sloc.file);
        let key = format!(
            "{}|{}|{}|{}",
            base,
            imp.kind,
            imp.hash.as_deref().unwrap_or(""),
            imp.mode.map(|m| m.to_string()).unwrap_or_default(),
        );
        if let Some(cached) = self.cache.get(&key) {
            return Ok(cached.clone());
        }
        let fetched = match &imp.kind {
            // `env:` imports read through the context's env lookup callback
            ImportKind::Env(var) => self.fetch_env(&base, imp, var)?,
            _ => {
                let fetch = self.ctx.fetch_import().ok_or_else(|| {
                    Error::Import(
                        node.sloc.clone(),
                        "no import fetch callback configured on the Context".to_string(),
                    )
                })?;
                fetch(self.ctx, imp, &base)?
            }
        };
        // Cycle detection applies to file-backed imports only
        let file_backed = !matches!(imp.kind, ImportKind::Missing | ImportKind::Env(_));
        let file = fetched.sloc.file.clone();
        if file_backed {
            if self.stack.contains(&file) {
                // cycles are hard errors: `?` must not recover from them
                return Err(Error::EvaluationError(
                    node.sloc.clone(),
                    format!("import cycle detected at {}", file),
                ));
            }
            self.stack.push(file);
        }
        let resolved = self.go(&fetched);
        if file_backed {
            self.stack.pop();
        }
        let resolved = resolved?;
        self.cache.insert(key, resolved.clone());
        Ok(resolved)
    }

    /// Resolve an `env:VAR` import via the context's env lookup callback.
    /// Only `as Text` is supported (the imported value is the variable's
    /// text), matching the CLI's behavior.
    fn fetch_env(&self, base: &str, imp: &ImportExpr, var: &Rc<str>) -> Result<Rc<Node>, Error> {
        let sloc = SLoc::new(base, 0, 0);
        match imp.mode {
            None | Some(ImportMode::Text) => match self.ctx.env_var(var) {
                Some(v) => Ok(Rc::new(Node::text(Rc::from(v.as_str()), sloc))),
                None => Err(Error::Import(
                    sloc,
                    format!("environment variable {} is not set", var),
                )),
            },
            Some(_) => Err(Error::Import(
                sloc,
                "env: imports only support `as Text`".to_string(),
            )),
        }
    }

    /// Rebuild a binder with its annotation/value imports resolved
    fn remap_binder(&mut self, binder: &Rc<VarDef>) -> Result<Rc<VarDef>, Error> {
        let mut b = VarDef::new(binder.name.clone(), binder.sloc.clone());
        let m = Rc::get_mut(&mut b).unwrap();
        if let Some(t) = &binder.declared_type {
            m.declared_type = Some(self.go(t)?);
        }
        if let Some(v) = &binder.value {
            m.value = Some(self.go(v)?);
        }
        Ok(b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;
    use alloc::rc::Rc;

    /// A context backed by in-memory maps (what a nostd embedder does):
    /// files for local imports, a map for `env:` lookups
    fn test_ctx() -> Context {
        let mut files: HashMap<String, &'static str> = HashMap::new();
        files.insert("./a.dhall".to_string(), "1 + 1");
        files.insert("./b.dhall".to_string(), "./a.dhall + 10"); // transitive
        files.insert("./c.dhall".to_string(), "./c.dhall"); // cycle
        files.insert("./bad.dhall".to_string(), "1 +"); // parse error
        let mut env: HashMap<String, &'static str> = HashMap::new();
        env.insert("ANSWER".to_string(), "42");
        let mut ctx = Context::new();
        ctx.set_env_lookup(Rc::new(move |name| env.get(name).map(|s| s.to_string())));
        ctx.set_fetch_import(Rc::new(move |_ctx, import, base| {
            let sloc = SLoc::unknown();
            match &import.kind {
                ImportKind::Missing => Err(Error::Import(sloc, "missing".to_string())),
                // `env:` imports never reach the fetch callback
                ImportKind::Env(_) => Err(Error::Import(sloc, "env: via ctx".to_string())),
                ImportKind::Remote(u) => Err(Error::Import(sloc, format!("remote {}", u))),
                ImportKind::Local(p) => {
                    let full = if let Some(rest) = p.strip_prefix("./") {
                        format!("{}/{}", base, rest)
                    } else {
                        p.to_string()
                    };
                    match files.get(&full) {
                        Some(src) => Parser::parse_with_label(&full, src).map(Rc::new),
                        None => Err(Error::Import(sloc, format!("no such file: {}", full))),
                    }
                }
            }
        }));
        ctx
    }

    #[test]
    fn local_and_transitive_imports() {
        let ctx = test_ctx();
        let node = Parser::parse_source("./b.dhall").unwrap();
        let resolved = resolve_imports(&ctx, &node).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&ctx, &resolved)), "12");
    }

    #[test]
    fn env_import_and_alt_fallback() {
        let ctx = test_ctx();
        let node = Parser::parse_source("env:ANSWER").unwrap();
        let resolved = resolve_imports(&ctx, &node).unwrap();
        assert_eq!(format!("{}", resolved), "\"42\"");
        // unset env falls back through `?`
        let node = Parser::parse_source("env:NOPE ? 7").unwrap();
        let resolved = resolve_imports(&ctx, &node).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&ctx, &resolved)), "7");
        // left succeeds: right (even a failing import) is never resolved
        let node = Parser::parse_source("1 ? missing").unwrap();
        let resolved = resolve_imports(&ctx, &node).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&ctx, &resolved)), "1");
        // missing inside a larger expression still triggers the fallback
        let node = Parser::parse_source("missing + 10 ? 42").unwrap();
        let resolved = resolve_imports(&ctx, &node).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&ctx, &resolved)), "42");
    }

    #[test]
    fn import_cycles_are_errors() {
        let ctx = test_ctx();
        let node = Parser::parse_source("./c.dhall").unwrap();
        assert!(resolve_imports(&ctx, &node).is_err());
        // ... and `?` does NOT recover from a cycle
        let node = Parser::parse_source("./c.dhall ? 42").unwrap();
        assert!(resolve_imports(&ctx, &node).is_err());
    }

    #[test]
    fn parse_errors_are_not_recovered_by_alt() {
        let ctx = test_ctx();
        // `./bad.dhall` exists but does not parse: a hard error, not a
        // resolution failure, so `?` must not catch it
        let node = Parser::parse_source("./bad.dhall ? 42").unwrap();
        assert!(resolve_imports(&ctx, &node).is_err());
    }

    #[test]
    fn hash_and_mode_are_part_of_the_cache_key() {
        let ctx = test_ctx();
        let node = Parser::parse_source("./a.dhall sha256:00 as Text").unwrap();
        // `as Text` is the fetch callback's business; the test callback
        // ignores the mode, but the node must still parse and resolve
        assert!(resolve_imports(&ctx, &node).is_ok());
    }
}
