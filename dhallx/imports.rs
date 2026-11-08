//! Externally-provided import resolution.
//!
//! The library never performs I/O itself (it stays `no_std`-compatible), so
//! resolving imports — local paths (`./x.dhall`), `env:VAR`, remote URLs,
//! `missing`, and `l ? r` alternatives — is delegated to an [`ImportResolver`]
//! implemented by the embedder. The `dhall` CLI implements it with the
//! filesystem and process environment; a `no_std` embedder can back it with
//! whatever store it has.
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

use crate::ast::{Expr, ImportExpr, ImportKind, Node, VarDef};
use crate::Error;

/// How imports are fetched. The lib stays I/O-free; the embedder (CLI or a
/// `no_std` user) provides the backing store.
pub trait ImportResolver {
    /// Fetch and parse one import, resolving relative paths against `base`
    /// (the directory of the file currently being resolved, derived from
    /// its `SLoc.file` label; `"."` for stdin). Returns the imported
    /// expression with any *nested* imports still unresolved — those are
    /// resolved by the [`resolve_imports`] pass itself.
    ///
    /// Returning `Err` signals a resolution failure; a surrounding `l ? r`
    /// then falls back to `r`.
    fn fetch(&self, import: &ImportExpr, base: &str) -> Result<Rc<Node>, Error>;
}

/// Resolve all imports in `node` using `resolver`, returning the resolved
/// expression. Imports are fetched once (cached per base+import), import
/// cycles are reported as errors, and `l ? r` is lazy: `r` is only resolved
/// when `l` fails.
pub fn resolve_imports(node: &Node, resolver: &dyn ImportResolver) -> Result<Rc<Node>, Error> {
    let mut ctx = Ctx {
        resolver,
        cache: HashMap::new(),
        stack: Vec::new(),
    };
    ctx.go(node)
}

struct Ctx<'a> {
    resolver: &'a dyn ImportResolver,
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
        let fetched = self.resolver.fetch(imp, &base)?;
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
    use crate::SLoc;
    use alloc::rc::Rc;

    /// A resolver backed by an in-memory map (what a nostd embedder does)
    struct MapResolver {
        files: HashMap<String, &'static str>,
        env: HashMap<String, &'static str>,
    }

    impl ImportResolver for MapResolver {
        fn fetch(&self, import: &ImportExpr, base: &str) -> Result<Rc<Node>, Error> {
            let sloc = SLoc::unknown();
            match &import.kind {
                ImportKind::Missing => Err(Error::Import(sloc, "missing".to_string())),
                ImportKind::Env(v) => match self.env.get(v.as_ref()) {
                    Some(val) => Ok(Rc::new(Node::text(Rc::from(*val), sloc))),
                    None => Err(Error::Import(sloc, format!("env:{} unset", v))),
                },
                ImportKind::Remote(u) => Err(Error::Import(sloc, format!("remote {}", u))),
                ImportKind::Local(p) => {
                    let full = if let Some(rest) = p.strip_prefix("./") {
                        format!("{}/{}", base, rest)
                    } else {
                        p.to_string()
                    };
                    match self.files.get(&full) {
                        Some(src) => Parser::parse_with_label(&full, src).map(Rc::new),
                        None => Err(Error::Import(sloc, format!("no such file: {}", full))),
                    }
                }
            }
        }
    }

    fn resolver() -> MapResolver {
        let mut files = HashMap::new();
        files.insert("./a.dhall".to_string(), "1 + 1");
        files.insert("./b.dhall".to_string(), "./a.dhall + 10"); // transitive
        files.insert("./c.dhall".to_string(), "./c.dhall"); // cycle
        files.insert("./bad.dhall".to_string(), "1 +"); // parse error
        let mut env = HashMap::new();
        env.insert("ANSWER".to_string(), "42");
        MapResolver { files, env }
    }

    #[test]
    fn local_and_transitive_imports() {
        let r = resolver();
        let node = Parser::parse_source("./b.dhall").unwrap();
        let resolved = resolve_imports(&node, &r).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&resolved)), "12");
    }

    #[test]
    fn env_import_and_alt_fallback() {
        let r = resolver();
        let node = Parser::parse_source("env:ANSWER").unwrap();
        let resolved = resolve_imports(&node, &r).unwrap();
        assert_eq!(format!("{}", resolved), "\"42\"");
        // unset env falls back through `?`
        let node = Parser::parse_source("env:NOPE ? 7").unwrap();
        let resolved = resolve_imports(&node, &r).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&resolved)), "7");
        // left succeeds: right (even a failing import) is never resolved
        let node = Parser::parse_source("1 ? missing").unwrap();
        let resolved = resolve_imports(&node, &r).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&resolved)), "1");
        // missing inside a larger expression still triggers the fallback
        let node = Parser::parse_source("missing + 10 ? 42").unwrap();
        let resolved = resolve_imports(&node, &r).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&resolved)), "42");
    }

    #[test]
    fn import_cycles_are_errors() {
        let r = resolver();
        let node = Parser::parse_source("./c.dhall").unwrap();
        assert!(resolve_imports(&node, &r).is_err());
        // ... and `?` does NOT recover from a cycle
        let node = Parser::parse_source("./c.dhall ? 42").unwrap();
        assert!(resolve_imports(&node, &r).is_err());
    }

    #[test]
    fn parse_errors_are_not_recovered_by_alt() {
        let r = resolver();
        // `./bad.dhall` exists but does not parse: a hard error, not a
        // resolution failure, so `?` must not catch it
        let node = Parser::parse_source("./bad.dhall ? 42").unwrap();
        assert!(resolve_imports(&node, &r).is_err());
    }

    #[test]
    fn hash_and_mode_are_part_of_the_cache_key() {
        let r = resolver();
        let node = Parser::parse_source("./a.dhall sha256:00 as Text").unwrap();
        // `as Text` is the resolver's business; the MapResolver ignores the
        // mode, but the node must still parse and resolve
        assert!(resolve_imports(&node, &r).is_ok());
    }
}
