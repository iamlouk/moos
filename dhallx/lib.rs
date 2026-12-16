//! dhallrs - a Dhall implementation in Rust (lexer, parser, type checker,
//! evaluator; see https://docs.dhall-lang.org/)

#![allow(clippy::mutable_key_type)]
//! The library is `no_std` + `alloc` when the `std` feature is off; only the
//! text output backends (`output` module) and filesystem `#include` require std.
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;
#[cfg(not(feature = "std"))]
#[macro_use]
extern crate alloc as _alloc_macros;

pub mod ast;
pub mod eval;
#[cfg(feature = "std")]
pub mod extensions;
pub mod fmt;
pub mod lex;
pub mod map;
pub mod typecheck;

use alloc::boxed::Box;
use alloc::rc::{Rc, Weak};
use alloc::string::String;
use alloc::vec::Vec;
use core::any::Any;
use core::cell::RefCell;
use core::fmt::Display;
use hashbrown::{HashMap, HashSet};

#[cfg(not(feature = "std"))]
use alloc::format;
#[cfg(not(feature = "std"))]
use alloc::string::ToString;

use ast::{Expr, ImportExpr, ImportKind, ImportMode, VarDef};

/// Source location information
#[derive(Clone, PartialEq, PartialOrd, Debug)]
pub struct SLoc {
    /// File name/label (a path string under std; any label in nostd)
    pub file: Rc<str>,
    pub line: u32,
    pub col: u32,
}

impl SLoc {
    pub fn unknown() -> Self {
        Self {
            file: Rc::from("<internal>"),
            line: 0,
            col: 0,
        }
    }

    pub fn new(file: &str, line: usize, col: usize) -> Self {
        Self {
            file: Rc::from(file),
            line: line.min(u32::MAX as usize) as u32,
            col: col.min(u32::MAX as usize) as u32,
        }
    }
}

/// Error types for the Dhall implementation
#[derive(Debug)]
pub enum Error {
    IO(SLoc, String),
    EndOfFile(SLoc),
    Lex(SLoc, String),
    Unexpected(SLoc, lex::Tok, &'static str),
    Parse(SLoc, String),
    TypeError(SLoc, String),
    EvaluationError(SLoc, String),
    /// Import resolution failed (missing file, unset env var, cycle, ...)
    Import(SLoc, String),
    /// Serialization to an output format failed (e.g. non-data expression)
    Output(SLoc, String),
}

impl Error {
    /// The source location this error points at.
    pub fn sloc(&self) -> &SLoc {
        match self {
            Error::IO(sloc, _)
            | Error::EndOfFile(sloc)
            | Error::Lex(sloc, _)
            | Error::Unexpected(sloc, _, _)
            | Error::Parse(sloc, _)
            | Error::TypeError(sloc, _)
            | Error::EvaluationError(sloc, _)
            | Error::Import(sloc, _)
            | Error::Output(sloc, _) => sloc,
        }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Error::IO(sloc, e) => write!(f, "{}: IO error: {}", format_sloc(sloc), e),
            Error::EndOfFile(sloc) => write!(f, "{}: Unexpected end of file", format_sloc(sloc)),
            Error::Lex(sloc, msg) => write!(f, "{}: Lex error: {}", format_sloc(sloc), msg),
            Error::Unexpected(sloc, tok, msg) => {
                write!(
                    f,
                    "{}: Unexpected token: {} in {}",
                    format_sloc(sloc),
                    tok,
                    msg
                )
            }
            Error::Parse(sloc, msg) => write!(f, "{}: Parse error: {}", format_sloc(sloc), msg),
            Error::TypeError(sloc, msg) => write!(f, "{}: Type error: {}", format_sloc(sloc), msg),
            Error::EvaluationError(sloc, msg) => {
                write!(f, "{}: Evaluation error: {}", format_sloc(sloc), msg)
            }
            Error::Import(sloc, msg) => {
                write!(f, "{}: Import error: {}", format_sloc(sloc), msg)
            }
            Error::Output(sloc, msg) => {
                write!(f, "{}: Output error: {}", format_sloc(sloc), msg)
            }
        }?;
        // The one-line headline above is what the lit suite greps, so the
        // source excerpt goes after it rather than replacing it.
        #[cfg(feature = "std")]
        if let Some(excerpt) = source_excerpt(self.sloc()) {
            write!(f, "\n\n{}", excerpt)?;
        }
        Ok(())
    }
}

impl core::error::Error for Error {}

/// The source line an error points at, with a caret under the column.
///
/// `None` for synthetic locations (`<internal>`, line 0) and for files that
/// cannot be read back — an error message must never fail to print.
#[cfg(feature = "std")]
fn source_excerpt(sloc: &SLoc) -> Option<String> {
    if sloc.line == 0 {
        return None;
    }
    let src = std::fs::read_to_string(&*sloc.file).ok()?;
    let raw = src.lines().nth(sloc.line as usize - 1)?;
    // Tabs would put the caret in the wrong column, so expand them in both
    // the excerpt and the offset we compute for the caret.
    let line = raw.replace('\t', "    ");
    let line = line.trim_end();
    let col = (sloc.col as usize).saturating_sub(1);
    let indent: usize = raw
        .chars()
        .take(col)
        .map(|c| if c == '\t' { 4 } else { 1 })
        .sum();
    let width = line.chars().count().saturating_sub(indent).max(1);
    let gutter = " ".repeat(sloc.line.to_string().len());
    Some(format!(
        "{}│ {}\n{}│ {}{}",
        sloc.line,
        line,
        gutter,
        " ".repeat(indent),
        "^".repeat(width)
    ))
}

fn format_sloc(sloc: &SLoc) -> String {
    format!("{}:{}:{}", sloc.file, sloc.line, sloc.col)
}

/// Primitive type/constant names; free vars with these names resolve to the
/// given AST form (binders shadow them).
pub mod primitive {
    use crate::ast::Expr;
    use crate::SLoc;

    pub const NATURAL: &str = "Natural";
    pub const INTEGER: &str = "Integer";
    pub const DOUBLE: &str = "Double";
    pub const BOOL: &str = "Bool";
    pub const TEXT: &str = "Text";
    pub const BYTES: &str = "Bytes";
    pub const TIME: &str = "Time";
    pub const DATE: &str = "Date";
    pub const TIMEZONE: &str = "TimeZone";
    pub const NAN: &str = "NaN";
    pub const TYPE: &str = "Type";
    pub const KIND: &str = "Kind";
    pub const SORT: &str = "Sort";

    /// The expression a primitive `name` resolves to, if it is one.
    pub fn resolve(name: &str) -> Option<Expr> {
        Some(match name {
            NATURAL => Expr::NaturalType {
                sloc: SLoc::unknown(),
            },
            INTEGER => Expr::IntegerType {
                sloc: SLoc::unknown(),
            },
            DOUBLE => Expr::DoubleType {
                sloc: SLoc::unknown(),
            },
            BOOL => Expr::BoolType {
                sloc: SLoc::unknown(),
            },
            TEXT => Expr::TextType {
                sloc: SLoc::unknown(),
            },
            BYTES => Expr::BytesType {
                sloc: SLoc::unknown(),
            },
            TIME => Expr::TimeType {
                sloc: SLoc::unknown(),
            },
            DATE => Expr::DateType {
                sloc: SLoc::unknown(),
            },
            TIMEZONE => Expr::TimeZoneType {
                sloc: SLoc::unknown(),
            },
            NAN => Expr::Double {
                value: f64::NAN,
                sloc: SLoc::unknown(),
            },
            TYPE => Expr::TypeType {
                sloc: SLoc::unknown(),
            },
            KIND => Expr::KindType {
                sloc: SLoc::unknown(),
            },
            SORT => Expr::SortType {
                sloc: SLoc::unknown(),
            },
            _ => return None,
        })
    }
}

// Context: the embedder-facing dhall context

/// Callback: fetch one non-`env:` import (`base` = directory of the importing
/// file, `"."` for stdin). Receives the [`Context`] so fetched files parse
/// with the same builtins. Contract: the returned node's `sloc.file` must be
/// a canonical per-source identifier — cycle detection keys on it.
/// Plain fn pointer (no Box/dyn): non-capturing; state goes in
/// [`Context::embedder`].
pub type FetchImportFn = fn(&Context, &ast::ImportExpr, &str) -> Result<Rc<ast::Expr>, Error>;

/// Callback: look up an environment variable for `env:` imports. Takes the
/// [`Context`] first, like [`FetchImportFn`]; plain fn pointer.
pub type EnvLookupFn = fn(&Context, &str) -> Option<String>;

/// Callback: evaluation semantics for embedder-registered builtins that have
/// no built-in `eval_builtin` arm (e.g. the `duild/*` extensions in
/// `extensions.rs`). Called from the `eval_builtin` catch-all with the
/// fully-normalized arguments. Return `Ok(node)` to reduce, `Err` to fail
/// loudly. `Rc<dyn Fn>` like `EvalFn` so embedders may capture state.
pub type CustomEvalFn =
    Rc<dyn Fn(&Context, &str, &[Rc<ast::Expr>]) -> Result<Rc<ast::Expr>, Error>>;

/// The dhall context: builtin registry, type-interning pool, and the
/// embedder-supplied import/env callbacks. Threaded explicitly through the
/// pipeline — the crate keeps no global state.
pub struct Context {
    builtins: BuiltinRegistry,
    /// Type interning pool: printed form -> weak Rc; dead entries purged on
    /// failed upgrade. RefCell: the crate is single-threaded (Rc throughout).
    types: RefCell<HashMap<String, Weak<ast::Expr>>>,
    /// Embedder-specific state, downcast via [`Context::embedder`] by the
    /// code-dispatched custom builtin arms in `eval_builtin`. Defaults to
    /// `Rc::new(())` — the unit type is the "empty" Any. core::any::Any +
    /// alloc work in nostd.
    pub embedder: Box<dyn Any>,
    fetch_import: Option<FetchImportFn>,
    env_lookup: Option<EnvLookupFn>,
    custom_eval: Option<CustomEvalFn>,
    /// First genuine builtin-eval error seen during normalization (normalize
    /// cannot fail, so errors are poisoned here and surfaced by the embedder
    /// via `take_eval_error`). RefCell: single-threaded crate.
    eval_error: RefCell<Option<String>>,
    /// Resolved imports, cached across `resolve_imports` calls of this
    /// context (`base|kind|hash|mode` -> resolved expression). RefCell: the
    /// crate is single-threaded (Rc throughout).
    import_cache: RefCell<HashMap<String, Rc<ast::Expr>>>,
    /// Canonical `sloc.file` of every file-backed import resolved by this
    /// context, in resolution order. Embedders that generate build files need
    /// it to declare their inputs (duild: build.ninja depends on its dhall).
    imported_files: RefCell<Vec<String>>,
    /// Directories read by glob-style extension builtins (`duild/fs/glob`),
    /// deduped, in read order. Adding or removing a file in one of them
    /// changes the glob result without touching any imported file, so
    /// embedders that generate build files must declare them as inputs too
    /// (a directory's mtime changes exactly when its entries do).
    glob_dirs: RefCell<Vec<String>>,
}

impl Default for Context {
    fn default() -> Self {
        Self::new()
    }
}

impl Context {
    /// A context with the standard Dhall builtins and no I/O callbacks
    pub fn new() -> Self {
        Self {
            builtins: BuiltinRegistry::new(),
            types: RefCell::new(HashMap::new()),
            embedder: Box::new(()),
            fetch_import: None,
            env_lookup: None,
            custom_eval: None,
            eval_error: RefCell::new(None),
            import_cache: RefCell::new(HashMap::new()),
            imported_files: RefCell::new(Vec::new()),
            glob_dirs: RefCell::new(Vec::new()),
        }
    }

    /// Canonical paths of the file-backed imports resolved so far, in
    /// resolution order (the root source is not included — it is not an
    /// import).
    pub fn imported_files(&self) -> Vec<String> {
        self.imported_files.borrow().clone()
    }

    /// Directories read by glob-style extension builtins so far, deduped, in
    /// read order.
    pub fn glob_dirs(&self) -> Vec<String> {
        self.glob_dirs.borrow().clone()
    }

    /// Record a directory a glob-style builtin read (deduped).
    pub fn record_glob_dir(&self, dir: &str) {
        let mut seen = self.glob_dirs.borrow_mut();
        if !seen.iter().any(|d| d == dir) {
            seen.push(dir.to_string());
        }
    }

    /// Attach embedder-specific state (read by custom builtin eval arms)
    pub fn set_embedder<T: Any>(&mut self, state: T) {
        self.embedder = Box::new(state);
    }

    /// The embedder state downcast to `T` (`None` when unset — i.e. still the
    /// default `()` — or of another type)
    pub fn embedder<T: Any>(&self) -> Option<&T> {
        self.embedder.downcast_ref::<T>()
    }

    /// Intern a type expression (`Rc<Expr>`), returning the pooled Rc if
    /// available. Keyed by printed form, so equal keys imply equal structure.
    pub fn intern_type(&self, node: Rc<ast::Expr>) -> Rc<ast::Expr> {
        let key = format!("{}", node);

        // Try to read existing entry; purge it if its Rc is gone
        {
            let mut types = self.types.borrow_mut();
            if let Some(weak) = types.get(&key) {
                if let Some(rc) = weak.upgrade() {
                    return rc;
                }
                types.remove(&key);
            }
        }

        {
            let mut types = self.types.borrow_mut();
            types.insert(key, Rc::downgrade(&node));
        }
        node
    }

    /// Register an additional builtin (extension point): a name whose
    /// signature/eval are dispatched in code, or a custom name with a
    /// pre-built static signature. Returns the builtin's id in the registry.
    pub fn register_builtin(&mut self, def: BuiltinDef) -> usize {
        self.builtins.register(def)
    }

    /// The builtin registry held by this context
    pub fn builtins(&self) -> &BuiltinRegistry {
        &self.builtins
    }

    /// Set the import-fetching callback (local paths, remote URLs, `missing`)
    pub fn set_fetch_import(&mut self, f: FetchImportFn) {
        self.fetch_import = Some(f);
    }

    /// The import-fetching callback, if configured
    pub fn fetch_import(&self) -> Option<&FetchImportFn> {
        self.fetch_import.as_ref()
    }

    /// Set the environment-variable lookup callback used for `env:` imports
    pub fn set_env_lookup(&mut self, f: EnvLookupFn) {
        self.env_lookup = Some(f);
    }

    /// Set the custom builtin evaluation hook, called from the `eval_builtin`
    /// catch-all for registered builtins with no built-in arm
    pub fn set_custom_eval(&mut self, f: CustomEvalFn) {
        self.custom_eval = Some(f);
    }

    /// Look up an environment variable (`env:` imports); `None` when unset
    /// or no callback is configured
    pub fn env_var(&self, name: &str) -> Option<String> {
        self.env_lookup.and_then(|f| f(self, name))
    }

    // -- builtin registry delegates (used by eval/typecheck) --

    /// Is `name` a registered builtin (standard or custom)?
    pub fn is_builtin_name(&self, name: &str) -> bool {
        self.builtins.is_builtin_name(name)
    }

    /// Resolve a free variable name to its meaning as an *expression*.
    pub fn resolve_free_name(&self, name: &str) -> Option<ast::Expr> {
        self.builtins.resolve_free_name(name)
    }

    /// The type signature of the builtin `name`, built and cached on first use.
    pub fn builtin_type_sig(&self, name: &str) -> Option<Rc<ast::Expr>> {
        self.builtins
            .lookup(name)
            .map(|id| self.builtins.type_sig(id))
    }

    /// Arity of the builtin `name` (leading foralls of its signature).
    pub fn builtin_arity(&self, name: &str) -> Option<usize> {
        self.builtins.lookup(name).map(|id| self.builtins.arity(id))
    }

    /// Apply the builtin `name` to fully-normalized `args`. `Ok(Some(_))` when
    /// it has evaluation semantics and reduced, `Ok(None)` when it has no
    /// `eval` or refuses (e.g. a non-lambda argument), leaving the
    /// application stuck, `Err` on a genuine evaluation error.
    pub fn try_eval_builtin(
        &self,
        name: &str,
        args: &[Rc<ast::Expr>],
    ) -> Result<Option<Rc<ast::Expr>>, Error> {
        // Eval fns normalize their result, which re-enters the context, so
        // dispatch without holding any mutable registry state.
        if self.builtins.lookup(name).is_none() {
            return Ok(None);
        }
        match eval_builtin(self, name, args) {
            Ok(res) => Ok(Some(res)),
            // Refusal / no-semantics: the application stays stuck (normal)
            Err(Error::EvaluationError(_, msg)) if !msg.starts_with(GENUINE_SENTINEL) => Ok(None),
            Err(e) => {
                // Genuine error: poison it so the embedder can surface it
                // after normalization (normalize itself cannot fail)
                let mut slot = self.eval_error.borrow_mut();
                if slot.is_none() {
                    *slot = Some(format!("{}", e));
                }
                Err(e)
            }
        }
    }

    /// Take the first poisoned builtin-eval error (if any), formatted
    pub fn take_eval_error(&self) -> Option<String> {
        self.eval_error.borrow_mut().take()
    }

    // -- pipeline: the stages an embedder drives, in order --

    /// Lex+parse `source`, labeled `label` (file name for error messages),
    /// using this context's builtins for slashed identifiers.
    pub fn parse(&self, label: &str, source: &str) -> Result<ast::Expr, Error> {
        ast::Parser::parse_with_label_ctx(label, source, self)
    }

    /// Resolve all imports in a parsed expression through this context's
    /// callbacks (`env:` via the env lookup, others via the fetch callback).
    pub fn resolve_imports(&self, node: &ast::Expr) -> Result<Rc<ast::Expr>, Error> {
        resolve_imports(self, node)
    }

    /// Typecheck an import-resolved expression; returns the inferred type.
    pub fn typecheck(&self, node: &ast::Expr) -> Result<Rc<ast::Expr>, Error> {
        typecheck::typecheck(self, node)
    }

    /// `typecheck` for a caller that already holds the tree behind an `Rc`.
    pub fn typecheck_rc(&self, node: &Rc<ast::Expr>) -> Result<Rc<ast::Expr>, Error> {
        typecheck::typecheck_rc(self, node)
    }

    /// Normalize (fully evaluate) a typechecked expression. Returns the input
    /// allocation itself when the term is already in normal form.
    pub fn normalize(&self, node: &Rc<ast::Expr>) -> Rc<ast::Expr> {
        eval::normalize(self, node)
    }

    /// The full pipeline up to typechecking: parse `source`, resolve its
    /// imports, typecheck. Returns the resolved expression and its type.
    pub fn load(&self, label: &str, source: &str) -> Result<(Rc<ast::Expr>, Rc<ast::Expr>), Error> {
        let node = self.parse(label, source)?;
        let node = self.resolve_imports(&node)?;
        let ty = self.typecheck_rc(&node)?;
        Ok((node, ty))
    }
}

/// How the type checker treats a builtin
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinKind {
    /// A function with the type given by `type_fn`
    Function,
    /// A type former applied like `List T` / `Optional T`; the checker has
    /// special rules for these beyond the signature
    TypeFormer,
}

/// A builtin definition: a name plus an optional pre-built signature node.
/// `sig: None` = the standard/superset builtins, dispatched by name in
/// [`builtin_sig_code`] / [`eval_builtin`]; `Some` = a custom embedder builtin
/// with a static signature (plain AST data — no closures anywhere). Custom
/// eval semantics are a match arm in [`eval_builtin`], which may read typed
/// embedder state via [`Context::embedder`].
pub struct BuiltinDef {
    pub name: Rc<str>,
    pub kind: BuiltinKind,
    pub sig: Option<Rc<Expr>>,
}

impl BuiltinDef {
    /// A standard/superset builtin: signature and eval dispatched by name
    pub fn function(name: impl Into<Rc<str>>) -> Self {
        Self {
            name: name.into(),
            kind: BuiltinKind::Function,
            sig: None,
        }
    }

    pub fn type_former(name: impl Into<Rc<str>>) -> Self {
        Self {
            name: name.into(),
            kind: BuiltinKind::TypeFormer,
            sig: None,
        }
    }

    /// A custom embedder builtin with a pre-built static signature node
    pub fn with_sig(name: impl Into<Rc<str>>, sig: Rc<Expr>) -> Self {
        Self {
            name: name.into(),
            kind: BuiltinKind::Function,
            sig: Some(sig),
        }
    }
}

/// Cached signature of a builtin: the type expression plus its arity
/// (leading `forall`s), computed once on first use.
struct SigCache {
    sig: Rc<Expr>,
    arity: usize,
}

/// The builtin registry: lookup table plus lazily built signature types.
#[derive(Default)]
pub struct BuiltinRegistry {
    defs: Vec<BuiltinDef>,
    by_name: HashMap<Rc<str>, usize>,
    /// Lazily built signatures + arities, parallel to `defs`
    types: RefCell<Vec<Option<SigCache>>>,
    /// Module prefixes (the part before `/`) of all registered builtins,
    /// maintained on `register` for O(1) lexer lookups
    modules: HashSet<Rc<str>>,
    /// Whether the `fix` builtin is registered (checked per binder node
    /// during normalization)
    has_fix: bool,
}

impl BuiltinRegistry {
    /// Registry with the standard Dhall builtins
    pub fn new() -> Self {
        let mut reg = Self::default();
        for def in standard_builtins() {
            reg.register(def);
        }
        reg
    }

    /// Register a new builtin (superset extension point).
    /// Returns the builtin's id in the registry.
    pub fn register(&mut self, def: BuiltinDef) -> usize {
        let id = self.defs.len();
        // Register EVERY `/`-prefix as a module so nested builtin names like
        // `duild/Map/insert` lex as one identifier
        let mut prefix = String::new();
        for seg in def.name.split('/') {
            if !prefix.is_empty() {
                prefix.push('/');
            }
            prefix.push_str(seg);
            self.modules.insert(Rc::from(prefix.as_str()));
        }
        if &*def.name == "fix" {
            self.has_fix = true;
        }
        self.by_name.insert(def.name.clone(), id);
        self.types.get_mut().push(None);
        self.defs.push(def);
        id
    }

    /// Look up a builtin by name
    pub fn lookup(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    pub fn name(&self, id: usize) -> &str {
        &self.defs[id].name
    }

    pub fn kind(&self, id: usize) -> BuiltinKind {
        self.defs[id].kind
    }

    pub fn is_type_former(&self, id: usize) -> bool {
        self.defs[id].kind == BuiltinKind::TypeFormer
    }

    /// The builtin's signature and arity, built on first use and cached
    fn sig_cache(&self, id: usize) -> (Rc<Expr>, usize) {
        if let Some(Some(c)) = self.types.borrow().get(id) {
            return (c.sig.clone(), c.arity);
        }
        let sig = match &self.defs[id].sig {
            Some(n) => n.clone(),
            None => builtin_sig_code(&self.defs[id].name),
        };
        let arity = forall_arity(&sig);
        self.types.borrow_mut()[id] = Some(SigCache {
            sig: sig.clone(),
            arity,
        });
        (sig, arity)
    }

    /// The builtin's type signature, built on first use and cached
    pub fn type_sig(&self, id: usize) -> Rc<Expr> {
        self.sig_cache(id).0
    }

    /// Is `name` a registered builtin?
    pub fn is_builtin_name(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// Is `prefix` the module part of at least one registered builtin
    /// (e.g. `Natural` for `Natural/fold`)? Used by the lexer to decide
    /// whether `/` continues an identifier.
    pub fn is_builtin_module(&self, prefix: &str) -> bool {
        self.modules.contains(prefix)
    }

    /// All builtin module prefixes (e.g. `Natural` for `Natural/fold`),
    /// for the lexer's slashed-identifier check. Precomputed on `register`.
    pub fn builtin_modules(&self) -> HashSet<Rc<str>> {
        self.modules.clone()
    }

    /// Whether the `fix` builtin is registered (cached on `register`)
    pub fn has_fix(&self) -> bool {
        self.has_fix
    }

    /// Resolve a free variable name to its meaning as an expression (primitive
    /// names become their AST constants, builtins `Expr::Builtin`).
    pub fn resolve_free_name(&self, name: &str) -> Option<Expr> {
        crate::primitive::resolve(name).or_else(|| {
            self.is_builtin_name(name).then(|| Expr::Builtin {
                name: Rc::from(name),
                sloc: SLoc::unknown(),
            })
        })
    }

    /// The builtin's definition
    pub fn def(&self, id: usize) -> &BuiltinDef {
        &self.defs[id]
    }

    /// Arity: leading `forall`s of the signature (cached next to it)
    pub fn arity(&self, id: usize) -> usize {
        self.sig_cache(id).1
    }

    /// Number of registered builtins
    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }
}

/// Count leading `forall` binders of a (type) expression
fn forall_arity(node: &Expr) -> usize {
    let mut n = 0;
    let mut cur = node;
    while let Expr::Forall { body, .. } = &cur {
        n += 1;
        cur = body;
    }
    n
}

// Type-building helpers: signatures as Rust code

fn u() -> SLoc {
    SLoc::unknown()
}

/// A variable use `x`
fn var(name: &str) -> Rc<Expr> {
    Rc::new(Expr::var(Rc::from(name), u()))
}

/// `forall (name : dom) -> cod(var(name))`
fn forall(name: &str, dom: Rc<Expr>, cod: impl FnOnce(Rc<Expr>) -> Rc<Expr>) -> Rc<Expr> {
    let mut binder = VarDef::new(Rc::from(name), u());
    Rc::get_mut(&mut binder).unwrap().declared_type = Some(dom);
    let body = cod(var(name));
    Rc::new(Expr::forall(binder, body.as_ref().clone(), u()))
}

/// `dom -> cod` (arrow sugar: an anonymous forall)
fn arr(dom: Rc<Expr>, cod: Rc<Expr>) -> Rc<Expr> {
    forall("_", dom, move |_| cod)
}

/// `λ(name : dom) -> cod(var(name))`
fn lambda(name: &str, dom: Rc<Expr>, cod: impl FnOnce(Rc<Expr>) -> Rc<Expr>) -> Rc<Expr> {
    let mut binder = VarDef::new(Rc::from(name), u());
    Rc::get_mut(&mut binder).unwrap().declared_type = Some(dom);
    let body = cod(var(name));
    Rc::new(Expr::lambda(binder, body, u()))
}

/// Function application `f x`
fn app(f: Rc<Expr>, x: Rc<Expr>) -> Rc<Expr> {
    Rc::new(Expr::app(f.as_ref().clone(), x.as_ref().clone(), u()))
}

/// A builtin reference
fn builtin(name: &str) -> Rc<Expr> {
    Rc::new(Expr::Builtin {
        name: Rc::from(name),
        sloc: u(),
    })
}

/// A type/kind constant
fn k(expr: Expr) -> Rc<Expr> {
    Rc::new(expr.with_sloc(u()))
}

fn ty() -> Rc<Expr> {
    k(Expr::TypeType {
        sloc: SLoc::unknown(),
    })
}
fn nat() -> Rc<Expr> {
    k(Expr::NaturalType {
        sloc: SLoc::unknown(),
    })
}
fn int() -> Rc<Expr> {
    k(Expr::IntegerType {
        sloc: SLoc::unknown(),
    })
}
fn dbl() -> Rc<Expr> {
    k(Expr::DoubleType {
        sloc: SLoc::unknown(),
    })
}
fn bool_t() -> Rc<Expr> {
    k(Expr::BoolType {
        sloc: SLoc::unknown(),
    })
}
fn time_t() -> Rc<Expr> {
    k(Expr::TimeType {
        sloc: SLoc::unknown(),
    })
}
fn date_t() -> Rc<Expr> {
    k(Expr::DateType {
        sloc: SLoc::unknown(),
    })
}
fn timezone_t() -> Rc<Expr> {
    k(Expr::TimeZoneType {
        sloc: SLoc::unknown(),
    })
}
fn text_t() -> Rc<Expr> {
    k(Expr::TextType {
        sloc: SLoc::unknown(),
    })
}

/// `List a`
fn list(a: Rc<Expr>) -> Rc<Expr> {
    app(builtin("List"), a)
}

/// `Optional a`
fn opt(a: Rc<Expr>) -> Rc<Expr> {
    app(builtin("Optional"), a)
}

/// `Map k v`
fn map_ty(k: Rc<Expr>, v: Rc<Expr>) -> Rc<Expr> {
    app(app(builtin("Map"), k), v)
}

/// `{ mapKey : k, mapValue : v }` (record type, the `Map/toList` entry shape)
fn map_entry(k: Rc<Expr>, v: Rc<Expr>) -> Rc<Expr> {
    Rc::new(Expr::RecordType {
        fields: vec![
            (Rc::from("mapKey"), k.clone()),
            (Rc::from("mapValue"), v.clone()),
        ],
        sloc: u(),
    })
}

/// `{ index : Natural, value : a }` (record type)
fn indexed(a: Rc<Expr>) -> Rc<Expr> {
    Rc::new(Expr::RecordType {
        fields: vec![
            (Rc::from("index"), Rc::new(nat().as_ref().clone())),
            (Rc::from("value"), a.clone()),
        ],
        sloc: u(),
    })
}

// Evaluation semantics of the first-order builtins

fn nat_lit(n: u64) -> Rc<Expr> {
    Rc::new(Expr::natural(n, u()))
}
fn int_lit(i: i64) -> Rc<Expr> {
    Rc::new(Expr::integer(i, u()))
}
fn dbl_lit(d: f64) -> Rc<Expr> {
    Rc::new(Expr::double(d, u()))
}
fn bool_lit(b: bool) -> Rc<Expr> {
    Rc::new(Expr::bool(b, u()))
}
fn text_lit(s: String) -> Rc<Expr> {
    Rc::new(Expr::text(Rc::from(s.as_str()), u()))
}
fn list_lit(elems: Vec<Rc<Expr>>) -> Rc<Expr> {
    Rc::new(Expr::ListLiteral { elems, sloc: u() })
}
fn some_lit(v: Rc<Expr>) -> Rc<Expr> {
    Rc::new(Expr::OptionalSome {
        value: v,
        sloc: u(),
    })
}
fn none_lit(ty: Rc<Expr>) -> Rc<Expr> {
    Rc::new(Expr::OptionalNone {
        elem_type: ty,
        sloc: u(),
    })
}

/// Left-nested `++` chain over `pieces`. `normalize` flattens it, merges
/// adjacent literals and turns a mixed chain into an interpolated string, so
/// `Text/concat` and `Text/concatSep` only have to lay the pieces out.
fn concat_chain(pieces: Vec<Rc<Expr>>) -> Rc<Expr> {
    let mut it = pieces.into_iter();
    let mut acc = match it.next() {
        Some(p) => p,
        None => return text_lit(String::new()),
    };
    for p in it {
        acc = Rc::new(Expr::TextConcat {
            left: acc,
            right: p,
            sloc: u(),
        });
    }
    acc
}

fn as_natural(n: &Expr) -> Option<u64> {
    match n {
        Expr::Natural { value: v, .. } => Some(*v),
        _ => None,
    }
}
fn as_integer(n: &Expr) -> Option<i64> {
    match n {
        Expr::Integer { value: v, .. } => Some(*v),
        _ => None,
    }
}
fn as_double(n: &Expr) -> Option<f64> {
    match n {
        Expr::Double { value: v, .. } => Some(*v),
        _ => None,
    }
}
fn as_text(n: &Expr) -> Option<Rc<str>> {
    match n {
        Expr::Text { value: s, .. } => Some(s.clone()),
        _ => None,
    }
}
/// List literal elements; `[] : List T` counts as the empty list
fn as_list(n: &Expr) -> Option<Vec<Rc<Expr>>> {
    match &n {
        Expr::ListLiteral { elems, .. } => Some(elems.clone()),
        Expr::EmptyList { .. } => Some(Vec::new()),
        _ => None,
    }
}

/// Apply a lambda to an argument and normalize (beta), if `f` is a lambda.
fn apply(ctx: &crate::Context, f: &Expr, arg: &Expr) -> Option<Rc<Expr>> {
    if let Expr::Lambda { binder, body, .. } = &f {
        let reduced = crate::eval::subst(body, &binder.name, arg);
        Some(crate::eval::normalize(ctx, &Rc::new(reduced)))
    } else {
        None
    }
}

/// Apply `f` to `arg`: beta-reduce if `f` is a lambda, otherwise build the
/// application syntactically (it may stay stuck) and normalize.
fn apply_or_build(ctx: &crate::Context, f: &Expr, arg: &Expr) -> Rc<Expr> {
    apply(ctx, f, arg).unwrap_or_else(|| {
        crate::eval::normalize(
            ctx,
            &Rc::new(Expr::app(f.clone(), arg.clone(), arg.sloc().clone())),
        )
    })
}

/// Dhall `Double` printing: integral values get a `.0` suffix
fn show_double(d: f64) -> String {
    // Rust prints `inf`/`-inf`/`NaN`; Dhall's `Double/show` prints
    // `Infinity`/`-Infinity`/`NaN` (no `+`, unlike the `Display` literal form)
    if d.is_nan() {
        return "NaN".to_string();
    }
    if d.is_infinite() {
        return if d > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    if d % 1.0 == 0.0 {
        format!("{:.1}", d)
    } else {
        format!("{}", d)
    }
}

/// Dhall `Text/show`: quoted with the standard escape table (`\uXXXX`
/// lowercase hex for `$`/control chars)
fn show_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '$' => out.push_str("\\u0024"),
            c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                out.push_str(&format!("\\u{:04x}", c as u32))
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Generate an `arg_*` accessor: argument `i` as a literal via the matching
/// `as_*` extractor, else a "expected a ... literal" error.
macro_rules! arg_extractor {
    ($name:ident, $as:ident, $ty:ty, $what:literal) => {
        fn $name(args: &[Rc<Expr>], i: usize) -> Result<$ty, crate::Error> {
            $as(&args[i]).ok_or_else(|| {
                crate::Error::EvaluationError(
                    u(),
                    concat!("builtin: expected a ", $what, " literal").to_string(),
                )
            })
        }
    };
}

arg_extractor!(arg_natural, as_natural, u64, "Natural");
arg_extractor!(arg_integer, as_integer, i64, "Integer");
arg_extractor!(arg_double, as_double, f64, "Double");
arg_extractor!(arg_text, as_text, Rc<str>, "Text");
arg_extractor!(arg_list, as_list, Vec<Rc<Expr>>, "list");

/// The standard Dhall builtins, signatures as Rust code. Parameter names are
/// kept distinct where the standard reuses a name (name-based de Bruijn).
fn standard_builtins() -> Vec<BuiltinDef> {
    vec![
        BuiltinDef::type_former("List"),
        BuiltinDef::type_former("Optional"),
        BuiltinDef::function("None"),
        BuiltinDef::function("Optional/build"),
        BuiltinDef::function("Optional/fold"),
        BuiltinDef::function("Natural/fold"),
        BuiltinDef::function("Natural/build"),
        BuiltinDef::function("Natural/isZero"),
        BuiltinDef::function("Natural/even"),
        BuiltinDef::function("Natural/odd"),
        BuiltinDef::function("Natural/toInteger"),
        BuiltinDef::function("Natural/show"),
        BuiltinDef::function("Natural/subtract"),
        BuiltinDef::function("Integer/show"),
        BuiltinDef::function("Integer/toDouble"),
        BuiltinDef::function("Integer/clamp"),
        BuiltinDef::function("Integer/negate"),
        BuiltinDef::function("Double/show"),
        BuiltinDef::function("Text/show"),
        BuiltinDef::function("Text/asciiUpper"),
        BuiltinDef::function("Text/asciiLower"),
        BuiltinDef::function("Time/show"),
        BuiltinDef::function("Date/show"),
        BuiltinDef::function("TimeZone/show"),
        BuiltinDef::function("Text/replace"),
        BuiltinDef::function("Text/concat"),
        BuiltinDef::function("Text/concatSep"),
        BuiltinDef::function("showConstructor"),
        BuiltinDef::function("List/build"),
        BuiltinDef::function("List/length"),
        BuiltinDef::function("List/head"),
        BuiltinDef::function("List/last"),
        BuiltinDef::function("List/indexed"),
        BuiltinDef::function("List/reverse"),
        BuiltinDef::function("List/map"),
        BuiltinDef::function("List/fold"),
        BuiltinDef::function("List/append"),
    ]
}

/// Type signatures of the standard builtins, as Rust code. Parameter names are
/// kept distinct where the standard reuses a name (name-based de Bruijn).
fn builtin_sig_code(name: &str) -> Rc<Expr> {
    match name {
        // Binder names match the dhall-lang reference outputs (`Type → Type`
        // prints with the anonymous binder `_`, `None` with `A`, ...)
        "List" => arr(ty(), ty()),
        "Optional" => arr(ty(), ty()),
        "Map" => arr(ty(), arr(ty(), ty())),
        "Map/empty" => forall("k", ty(), |k| forall("v", ty(), |v| map_ty(k, v))),
        "Map/insert" => forall("k", ty(), |k| {
            forall("v", ty(), |v| {
                arr(
                    map_ty(k.clone(), v.clone()),
                    arr(k.clone(), arr(v.clone(), map_ty(k, v))),
                )
            })
        }),
        "Map/delete" => forall("k", ty(), |k| {
            forall("v", ty(), |v| {
                arr(map_ty(k.clone(), v.clone()), arr(k.clone(), map_ty(k, v)))
            })
        }),
        "Map/lookup" => forall("k", ty(), |k| {
            forall("v", ty(), |v| {
                arr(map_ty(k.clone(), v.clone()), arr(k.clone(), opt(v)))
            })
        }),
        "Map/merge" => forall("k", ty(), |k| {
            forall("v", ty(), |v| {
                arr(
                    map_ty(k.clone(), v.clone()),
                    arr(map_ty(k.clone(), v.clone()), map_ty(k, v)),
                )
            })
        }),
        "Map/toList" => forall("k", ty(), |k| {
            forall("v", ty(), |v| {
                arr(map_ty(k.clone(), v.clone()), list(map_entry(k, v)))
            })
        }),
        "Map/fromList" => forall("k", ty(), |k| {
            forall("v", ty(), |v| {
                arr(list(map_entry(k.clone(), v.clone())), map_ty(k, v))
            })
        }),
        "Map/keys" => forall("k", ty(), |k| {
            forall("v", ty(), |v| arr(map_ty(k.clone(), v), list(k)))
        }),
        "Map/size" => forall("k", ty(), |k| {
            forall("v", ty(), |v| arr(map_ty(k, v), nat()))
        }),
        "None" => forall("A", ty(), opt),
        "Optional/build" => forall("a", ty(), |a| {
            arr(
                forall("optional", ty(), |o| {
                    arr(arr(a.clone(), o.clone()), arr(o.clone(), opt(a.clone())))
                }),
                opt(a),
            )
        }),
        "Optional/fold" => forall("a", ty(), |a| {
            arr(
                opt(a.clone()),
                forall("optional", ty(), |o| {
                    arr(arr(a.clone(), o.clone()), arr(o.clone(), o))
                }),
            )
        }),
        "Natural/fold" => arr(
            nat(),
            forall("natural", ty(), |n| {
                let n_succ = n.clone();
                let n_zero = n.clone();
                forall("succ", arr(n_succ.clone(), n_succ), move |_| {
                    forall("zero", n_zero.clone(), move |_z| n_zero)
                })
            }),
        ),
        "Natural/build" => arr(
            forall("natural", ty(), |n| {
                let n_succ = n.clone();
                let n_zero = n.clone();
                forall("succ", arr(n_succ.clone(), n_succ), move |_| {
                    forall("zero", n_zero.clone(), move |_z| n_zero)
                })
            }),
            nat(),
        ),
        "Natural/isZero" => arr(nat(), bool_t()),
        "Natural/even" => arr(nat(), bool_t()),
        "Natural/odd" => arr(nat(), bool_t()),
        "Natural/toInteger" => arr(nat(), int()),
        "Natural/show" => arr(nat(), text_t()),
        "Natural/subtract" => arr(nat(), arr(nat(), nat())),
        "Integer/show" => arr(int(), text_t()),
        "Integer/toDouble" => arr(int(), dbl()),
        "Integer/clamp" => arr(int(), nat()),
        "Integer/negate" => arr(int(), int()),
        "Double/show" => arr(dbl(), text_t()),
        "Text/show" => arr(text_t(), text_t()),
        "Text/asciiUpper" | "Text/asciiLower" => forall("nil", text_t(), |_| text_t()),
        "Time/show" => arr(time_t(), text_t()),
        "Date/show" => arr(date_t(), text_t()),
        "TimeZone/show" => arr(timezone_t(), text_t()),
        "Text/replace" => forall("needle", text_t(), |_| {
            forall("replacement", text_t(), |_| {
                forall("haystack", text_t(), |_| text_t())
            })
        }),
        "Text/concat" => arr(list(text_t()), text_t()),
        "Text/concatSep" => arr(text_t(), arr(list(text_t()), text_t())),
        "Text/split" => arr(text_t(), arr(text_t(), list(text_t()))),
        "Text/toCharacters" | "Text/words" | "Text/lines" => arr(text_t(), list(text_t())),
        "Text/toNatural" => arr(text_t(), opt(nat())),
        "Text/toInteger" => arr(text_t(), opt(int())),
        "Text/length" => arr(text_t(), nat()),
        "Text/trim" => arr(text_t(), text_t()),
        "Text/replicate" => arr(nat(), arr(text_t(), text_t())),
        "Text/spaces" => arr(nat(), text_t()),
        "Text/pad" => arr(nat(), arr(text_t(), text_t())),
        "showConstructor" => arr(text_t(), text_t()),
        "List/build" => forall("a", ty(), |a| {
            arr(
                forall("list", ty(), |l| {
                    let l_nil = l.clone();
                    let l_res = l.clone();
                    forall(
                        "cons",
                        arr(a.clone(), arr(l.clone(), l_nil.clone())),
                        move |_| forall("nil", l_nil, move |_nil| l_res),
                    )
                }),
                list(a),
            )
        }),
        "List/length" => forall("a", ty(), |a| arr(list(a), nat())),
        "List/head" => forall("a", ty(), |a| arr(list(a.clone()), opt(a))),
        "List/last" => forall("a", ty(), |a| arr(list(a.clone()), opt(a))),
        "List/indexed" => forall("a", ty(), |a| arr(list(a.clone()), list(indexed(a)))),
        "List/reverse" => forall("a", ty(), |a| arr(list(a.clone()), list(a))),
        "List/map" => forall("a", ty(), |a| {
            forall("b", ty(), |b| {
                arr(arr(a.clone(), b.clone()), arr(list(a), list(b)))
            })
        }),
        "List/append" => forall("a", ty(), |a| {
            arr(list(a.clone()), arr(list(a.clone()), list(a)))
        }),
        "List/fold" =>
        // forall a. List a -> forall list. forall cons. forall nil. list
        {
            forall("a", ty(), |a| {
                arr(
                    list(a.clone()),
                    forall("list", ty(), |l| {
                        forall("cons", arr(a.clone(), arr(l.clone(), l.clone())), |_| {
                            forall("nil", l.clone(), |_| l.clone())
                        })
                    }),
                )
            })
        }
        "Natural/toHex" => arr(nat(), text_t()),
        "Natural/fromHex" => arr(text_t(), opt(nat())),
        "fix" => forall("a", ty(), |a| arr(arr(a.clone(), a.clone()), a)),
        // Superset `Any` top type: `Any : Type`, `Any/from A v` packs a value
        // with its type, `Any/to A x` unpacks it when the payload type is a
        // subtype of `A`.
        "Any" => ty(),
        "Any/from" => forall("A", ty(), |a| arr(a.clone(), builtin("Any"))),
        "Any/to" => forall("A", ty(), |a| arr(builtin("Any"), opt(a))),
        _ => unreachable!("not a standard/superset builtin: {}", name),
    }
}

/// Eval semantics of the standard/superset builtins, as plain code in the
/// match arms. `Err` for builtins without eval semantics (type formers, `fix`,
/// custom names) — the caller maps it to a stuck application.
/// Sentinel prefix marking a GENUINE builtin evaluation error (as opposed to
/// "no eval semantics"/"refused argument shape", which leave the application
/// stuck — normal mid-evaluation). Genuine errors are poisoned into
/// `Context::eval_error` so embedders can surface them after normalization.
const GENUINE_SENTINEL: &str = "builtin error";

/// A non-Map argument is a REFUSAL (the application stays stuck — the arg may
/// be an unreduced term that becomes a Map after further reduction), not a
/// genuine error: well-typed programs never reach the error case, and
/// poisoning here would fire while a lambda body is still stuck pre-beta.
fn as_map(node: &Expr) -> Result<&crate::map::PMap, Error> {
    match &node {
        Expr::Map { map: m, .. } => Ok(m),
        _ => Err(Error::EvaluationError(
            node.sloc().clone(),
            format!("expected a Map value, got {}", node),
        )),
    }
}

/// The key type parameter must be `Text` or `Natural`; anything else panics
/// via a hard eval error (per the locked design decision)
fn check_key_type(t: &Expr) -> Result<(), Error> {
    match &t {
        Expr::TextType { .. } | Expr::NaturalType { .. } => Ok(()),
        _ => Err(Error::EvaluationError(
            t.sloc().clone(),
            format!(
                "{}: Map: unsupported key type `{}` (only Text and Natural)",
                GENUINE_SENTINEL, t
            ),
        )),
    }
}

fn node_to_key(node: &Expr) -> Result<crate::map::MapKey, Error> {
    match node {
        Expr::Text { value: s, .. } => Ok(crate::map::MapKey::Text(s.clone())),
        Expr::Natural { value: n, .. } => Ok(crate::map::MapKey::Natural(*n)),
        // refusal, not genuine error (see as_map)
        _ => Err(Error::EvaluationError(
            node.sloc().clone(),
            format!("Map: key must be a Text or Natural literal, got {}", node),
        )),
    }
}

fn key_to_node(k: &crate::map::MapKey) -> Rc<Expr> {
    Rc::new(match k {
        crate::map::MapKey::Text(s) => Expr::text(s.clone(), u()),
        crate::map::MapKey::Natural(n) => Expr::natural(*n, u()),
    })
}

fn map_node(m: crate::map::PMap) -> Rc<Expr> {
    Rc::new(Expr::Map {
        map: Rc::new(m),
        sloc: u(),
    })
}

fn eval_builtin(ctx: &Context, name: &str, args: &[Rc<Expr>]) -> Result<Rc<Expr>, Error> {
    match name {
        "None" => Ok(none_lit(args[0].clone())),
        // `Optional/build A g` expands to `g (Optional A) (λ(x : A) → Some x) (None A)`.
        "Optional/build" => {
            let a = &args[0];
            let g = &args[1];
            let some = lambda("x", a.clone(), some_lit);
            let none = app(builtin("None"), a.clone());
            let term = app(app(app(g.clone(), opt(a.clone())), some), none);
            Ok(crate::eval::normalize(ctx, &term))
        }
        // `Optional/fold A opt O f z`: `f v` for `Some v`, `z` for `None`.
        "Optional/fold" => match &*args[1] {
            Expr::OptionalSome { value: v, .. } => Ok(apply_or_build(ctx, &args[3], v)),
            Expr::OptionalNone { .. } => Ok(args[4].clone()),
            _ => Err(crate::Error::EvaluationError(
                u(),
                "Optional/fold: expected Some or None".to_string(),
            )),
        },
        // `Natural/fold n T succ zero`: iterate `succ` n times starting from `zero`. Stays stuck when `succ` is not a lambda (e.g. a free variable).
        "Natural/fold" => {
            let n = arg_natural(args, 0)?;
            let succ = &args[2];
            let mut acc = Rc::clone(&args[3]);
            for _ in 0..n {
                acc = apply_or_build(ctx, succ, &acc);
            }
            Ok(acc)
        }
        // `Natural/build g` expands to `g Natural (λ(x : Natural) → x + 1) 0`, built syntactically so it also fires when `g` is stuck.
        "Natural/build" => {
            let g = &args[0];
            let succ = lambda("x", nat(), |x| {
                Rc::new(Expr::Add {
                    left: x.clone(),
                    right: Rc::new(nat_lit(1).as_ref().clone()),
                    sloc: u(),
                })
            });
            let term = app(app(app(g.clone(), nat()), succ), nat_lit(0));
            Ok(crate::eval::normalize(ctx, &term))
        }
        "Natural/isZero" => Ok(bool_lit(arg_natural(args, 0)? == 0)),
        "Natural/even" => Ok(bool_lit(arg_natural(args, 0)? % 2 == 0)),
        "Natural/odd" => Ok(bool_lit(arg_natural(args, 0)? % 2 == 1)),
        "Natural/toInteger" => Ok(int_lit(arg_natural(args, 0)? as i64)),
        "Natural/show" => Ok(text_lit(format!("{}", arg_natural(args, 0)?))),
        // `Natural/subtract x y` = `max(0, y - x)` — the first argument is the subtrahend, the second the minuend
        "Natural/subtract" => {
            // symbolic: `subtract x x` -> 0, `subtract x 0` -> 0
            if *args[0] == *args[1] || matches!(&*args[1], Expr::Natural { value: 0, .. }) {
                return Ok(nat_lit(0));
            }
            let x = arg_natural(args, 0)?;
            if x == 0 {
                return Ok(args[1].clone());
            }
            let y = arg_natural(args, 1)?;
            Ok(nat_lit(y.saturating_sub(x)))
        }
        "Integer/show" => {
            let i = arg_integer(args, 0)?;
            // Dhall shows non-negative integers with an explicit '+'
            Ok(text_lit(if i >= 0 {
                format!("+{}", i)
            } else {
                format!("{}", i)
            }))
        }
        "Integer/toDouble" => Ok(dbl_lit(arg_integer(args, 0)? as f64)),
        "Integer/clamp" => Ok(nat_lit(arg_integer(args, 0)?.max(0) as u64)),
        "Integer/negate" => Ok(int_lit(-arg_integer(args, 0)?)),
        "Double/show" => Ok(text_lit(show_double(arg_double(args, 0)?))),
        // the literal's raw text is already the canonical form
        "Time/show" | "Date/show" | "TimeZone/show" => {
            let raw = match (&*args[0], name) {
                (Expr::TimeLit { value, .. }, "Time/show") => Some(value),
                (Expr::DateLit { value, .. }, "Date/show") => Some(value),
                (Expr::TimeZoneLit { value, .. }, "TimeZone/show") => Some(value),
                _ => None,
            };
            match raw {
                Some(v) => Ok(text_lit(v.to_string())),
                None => Err(crate::Error::EvaluationError(
                    u(),
                    format!(
                        "{}: expected a {} literal",
                        name,
                        name.split('/').next().unwrap()
                    ),
                )),
            }
        }
        "Text/show" => match &*args[0] {
            Expr::Text { value: s, .. } => Ok(text_lit(show_text(s))),
            _ => Err(crate::Error::EvaluationError(
                u(),
                "Text/show: expected a Text literal".to_string(),
            )),
        },
        // ASCII-only case mapping: non-ASCII bytes pass through unchanged
        "Text/asciiUpper" | "Text/asciiLower" => {
            let s = arg_text(args, 0)?;
            let out: String = if name == "Text/asciiUpper" {
                s.to_ascii_uppercase()
            } else {
                s.to_ascii_lowercase()
            };
            Ok(text_lit(out))
        }
        // `Text/replace needle replacement haystack`: replace all non-overlapping occurrences; an abstract replacement builds an interpolated text.
        "Text/replace" => {
            let needle = arg_text(args, 0)?;
            let repl = &args[1];
            // push the replacement as interpolation parts, splicing an interpolated
            // replacement's own chunks (`"-${x}-"` inlines, not nests)
            fn push_repl(parts: &mut Vec<crate::ast::InterpolationPart>, repl: &Rc<Expr>) {
                match &**repl {
                    Expr::InterpolatedText { parts: ps, .. } => parts.extend(ps.iter().cloned()),
                    _ => parts.push(crate::ast::InterpolationPart::Expr(repl.clone())),
                }
            }
            if needle.is_empty() {
                // empty needle: an abstract haystack is returned unchanged; with a
                // literal haystack the replacement goes between every char
                return match as_text(&args[2]) {
                    Some(haystack) => {
                        let mut parts: Vec<crate::ast::InterpolationPart> = Vec::new();
                        for c in haystack.chars() {
                            push_repl(&mut parts, repl);
                            let mut buf = [0u8; 4];
                            parts.push(crate::ast::InterpolationPart::Text(Rc::from(
                                c.encode_utf8(&mut buf),
                            )));
                        }
                        push_repl(&mut parts, repl);
                        Ok(Rc::new(Expr::InterpolatedText { parts, sloc: u() }))
                    }
                    None => Ok(args[2].clone()),
                };
            }
            let haystack = arg_text(args, 2)?;
            if let Some(r) = as_text(repl) {
                return Ok(text_lit(haystack.replace(&*needle, &r)));
            }
            // split the haystack on the needle, joining pieces with the replacement
            let mut parts: Vec<crate::ast::InterpolationPart> = Vec::new();
            let mut rest: &str = &haystack;
            loop {
                match rest.find(&*needle) {
                    Some(i) => {
                        parts.push(crate::ast::InterpolationPart::Text(Rc::from(&rest[..i])));
                        push_repl(&mut parts, repl);
                        rest = &rest[i + needle.len()..];
                    }
                    None => {
                        parts.push(crate::ast::InterpolationPart::Text(Rc::from(rest)));
                        break;
                    }
                }
            }
            Ok(Rc::new(Expr::InterpolatedText { parts, sloc: u() }))
        }
        // `showConstructor e` for a union literal / `Some` / `None`: the constructor name as text
        "showConstructor" => {
            let name = match &*args[0] {
                Expr::UnionLiteral { constructor, .. } => constructor.clone(),
                Expr::OptionalSome { .. } => Rc::from("Some"),
                Expr::OptionalNone { .. } => Rc::from("None"),
                _ => {
                    return Err(crate::Error::EvaluationError(
                        u(),
                        "showConstructor: expected a union literal, Some or None".to_string(),
                    ))
                }
            };
            Ok(text_lit(name.to_string()))
        }
        // `List/build A g` expands to `g (List A) (λ(x : A) → λ(xs : List A) → [x] # xs) ([] : List A)`.
        "List/build" => {
            let a = &args[0];
            let g = &args[1];
            // binder names match the standard's normal form (`a` / `as`)
            let cons = lambda("a", a.clone(), |x| {
                lambda("as", list(a.clone()), |xs| {
                    Rc::new(Expr::ListAppend {
                        list: list_lit(vec![x.clone()]),
                        element: xs.clone(),
                        sloc: u(),
                    })
                })
            });
            let nil = Rc::new(Expr::EmptyList {
                annot: Rc::new(list(a.clone()).as_ref().clone()),
                sloc: u(),
            });
            let term = app(app(app(g.clone(), list(a.clone())), cons), nil);
            Ok(crate::eval::normalize(ctx, &term))
        }
        "List/length" => Ok(nat_lit(arg_list(args, 1)?.len() as u64)),
        "List/head" => {
            let l = arg_list(args, 1)?;
            match l.first() {
                Some(e) => Ok(some_lit(e.clone())),
                None => Ok(none_lit(args[0].clone())),
            }
        }
        "List/last" => {
            let l = arg_list(args, 1)?;
            match l.last() {
                Some(e) => Ok(some_lit(e.clone())),
                None => Ok(none_lit(args[0].clone())),
            }
        }
        "List/indexed" => {
            let elems = arg_list(args, 1)?;
            if elems.is_empty() {
                // empty result keeps its type: `[] : List { index : Natural, value : a }`
                return Ok(Rc::new(Expr::EmptyList {
                    annot: Rc::new(list(indexed(args[0].clone())).as_ref().clone()),
                    sloc: u(),
                }));
            }
            let out: Vec<Rc<Expr>> = elems
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    Rc::new(Expr::Record {
                        fields: vec![
                            (Rc::from("index"), Rc::new(Expr::natural(i as u64, u()))),
                            (Rc::from("value"), e.clone()),
                        ],
                        sloc: u(),
                    })
                })
                .collect();
            Ok(list_lit(out))
        }
        "List/reverse" => {
            let elems = arg_list(args, 1)?;
            if elems.is_empty() {
                return Ok(Rc::new(Expr::EmptyList {
                    annot: Rc::new(list(args[0].clone()).as_ref().clone()),
                    sloc: u(),
                }));
            }
            let out: Vec<Rc<Expr>> = elems.iter().rev().cloned().collect();
            Ok(list_lit(out))
        }
        "List/map" => {
            let f = &args[2];
            let elems = arg_list(args, 3)?;
            let mut out = Vec::with_capacity(elems.len());
            for e in elems {
                out.push(apply_or_build(ctx, f, &e));
            }
            Ok(list_lit(out))
        }
        "List/fold" => {
            // Right fold: `f x1 (f x2 (… (f xn z)))`, so the list is walked
            // back to front. Folding forwards would reverse every
            // non-commutative accumulator (`List/build`'s cons, text joins).
            let f = &args[3];
            let mut acc = Rc::clone(&args[4]);
            for e in arg_list(args, 1)?.iter().rev() {
                acc = apply_or_build(ctx, &apply_or_build(ctx, f, e), &acc);
            }
            Ok(acc)
        }
        "List/append" => {
            let mut out = arg_list(args, 1)?;
            out.extend(arg_list(args, 2)?);
            if out.is_empty() {
                return Ok(Rc::new(Expr::EmptyList {
                    annot: list(args[0].clone()),
                    sloc: u(),
                }));
            }
            Ok(list_lit(out))
        }
        "Text/concat" => Ok(concat_chain(arg_list(args, 0)?)),
        "Text/concatSep" => {
            let sep = Rc::clone(&args[0]);
            let elems = arg_list(args, 1)?;
            let mut pieces = Vec::with_capacity(elems.len() * 2);
            for (i, e) in elems.into_iter().enumerate() {
                if i > 0 {
                    pieces.push(Rc::clone(&sep));
                }
                pieces.push(e);
            }
            Ok(concat_chain(pieces))
        }
        // `Text/split sep text`: split on every occurrence of `sep`, keeping
        // empty segments (Haskell `Text.splitOn`). An empty separator splits
        // into single characters, consistent with `Text/replace ""`, which
        // inserts between every character.
        "Text/split" => {
            let sep = arg_text(args, 0)?;
            let text = arg_text(args, 1)?;
            let parts: Vec<Rc<Expr>> = if sep.is_empty() {
                text.chars().map(|c| text_lit(c.to_string())).collect()
            } else {
                text.split(&*sep).map(|p| text_lit(p.to_string())).collect()
            };
            Ok(list_lit(parts))
        }
        // `Text/toCharacters text`: one single-character Text per Unicode char
        "Text/toCharacters" => {
            let text = arg_text(args, 0)?;
            Ok(list_lit(
                text.chars().map(|c| text_lit(c.to_string())).collect(),
            ))
        }
        // `Text/words text`: split on runs of whitespace, dropping empties
        // (Haskell `Text.words`)
        "Text/words" => {
            let text = arg_text(args, 0)?;
            Ok(list_lit(
                text.split_whitespace()
                    .map(|w| text_lit(w.to_string()))
                    .collect(),
            ))
        }
        // `Text/lines text`: split on '\n' only ('\r' stays), and a trailing
        // newline does not produce a trailing empty line (Haskell
        // `Text.lines`: "" -> [], "\n" -> [""], "a\n" -> ["a"])
        "Text/lines" => {
            let text = arg_text(args, 0)?;
            let mut parts: Vec<&str> = text.split('\n').collect();
            if text.is_empty() {
                parts.clear();
            } else if text.ends_with('\n') {
                parts.pop();
            }
            Ok(list_lit(
                parts.into_iter().map(|p| text_lit(p.to_string())).collect(),
            ))
        }
        // `Text/trim text`: strip leading/trailing Unicode whitespace
        // (Haskell `Text.strip`)
        "Text/trim" => Ok(text_lit(arg_text(args, 0)?.trim().to_string())),
        // `Text/length text`: number of Unicode chars, not bytes
        "Text/length" => Ok(nat_lit(arg_text(args, 0)?.chars().count() as u64)),
        // `Text/toNatural text`: `Some n` for a non-empty run of ASCII digits
        // (no sign — Natural literals have none), `None` otherwise or on
        // u64 overflow
        "Text/toNatural" => {
            let text = arg_text(args, 0)?;
            let n = if !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit()) {
                text.parse::<u64>().ok()
            } else {
                None
            };
            match n {
                Some(n) => Ok(some_lit(nat_lit(n))),
                None => Ok(none_lit(nat())),
            }
        }
        // `Text/toInteger text`: optional '+'/'-' then ASCII digits, within
        // i64 range; anything else is `None`
        "Text/toInteger" => {
            let text = arg_text(args, 0)?;
            let (neg, digits) = match text.strip_prefix('-') {
                Some(d) => (true, d),
                None => (false, text.strip_prefix('+').unwrap_or(&*text)),
            };
            let i = if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                match digits.parse::<u64>() {
                    // a leading '-' may reach one past i64::MAX (i64::MIN)
                    Ok(d) if neg && d == (i64::MAX as u64) + 1 => Some(i64::MIN),
                    Ok(d) => i64::try_from(d).ok().map(|d| if neg { -d } else { d }),
                    Err(_) => None, // u64 overflow
                }
            } else {
                None
            };
            match i {
                Some(i) => Ok(some_lit(int_lit(i))),
                None => Ok(none_lit(int())),
            }
        }
        // `Text/replicate n text`: `text` repeated `n` times
        "Text/replicate" => {
            let n = arg_natural(args, 0)?;
            let text = arg_text(args, 1)?;
            Ok(text_lit(text.repeat(n as usize)))
        }
        // `Text/spaces n`: `n` spaces
        "Text/spaces" => Ok(text_lit(" ".repeat(arg_natural(args, 0)? as usize))),
        // `Text/pad n text`: left-pad with spaces to a minimum of `n` chars;
        // a text already at least `n` chars long is returned unchanged
        "Text/pad" => {
            let n = arg_natural(args, 0)?;
            let text = arg_text(args, 1)?;
            let len = text.chars().count() as u64;
            if len >= n {
                Ok(text_lit(text.to_string()))
            } else {
                Ok(text_lit(format!(
                    "{}{}",
                    " ".repeat((n - len) as usize),
                    text
                )))
            }
        }
        "Natural/toHex" => Ok(text_lit(format!("{:x}", arg_natural(args, 0)?))),
        "Natural/fromHex" => {
            let s = arg_text(args, 0)?;
            let digits = s
                .strip_prefix("0x")
                .or_else(|| s.strip_prefix("0X"))
                .unwrap_or(&s);
            let valid = !digits.is_empty() && digits.chars().all(|c| c.is_ascii_hexdigit());
            if !valid {
                return Ok(none_lit(nat()));
            }
            match u64::from_str_radix(digits, 16) {
                Ok(n) => Ok(some_lit(nat_lit(n))),
                Err(_) => Ok(none_lit(nat())), // overflow
            }
        }
        "Map/empty" => {
            check_key_type(&args[0])?;
            Ok(map_node(crate::map::PMap::new()))
        }
        "Map/insert" => {
            check_key_type(&args[0])?;
            let m = as_map(&args[2])?.insert(node_to_key(&args[3])?, args[4].clone());
            Ok(map_node(m))
        }
        "Map/delete" => {
            check_key_type(&args[0])?;
            let m = as_map(&args[2])?.delete(&node_to_key(&args[3])?);
            Ok(map_node(m))
        }
        "Map/lookup" => {
            check_key_type(&args[0])?;
            let key = node_to_key(&args[3])?;
            match as_map(&args[2])?.lookup(&key) {
                Some(v) => Ok(some_lit(v.clone())),
                None => Ok(none_lit(args[1].clone())),
            }
        }
        "Map/merge" => {
            check_key_type(&args[0])?;
            Ok(map_node(as_map(&args[2])?.merge(as_map(&args[3])?)))
        }
        "Map/toList" => {
            check_key_type(&args[0])?;
            let elems: Vec<Rc<Expr>> = as_map(&args[2])?
                .iter()
                .into_iter()
                .map(|(k, v)| {
                    Rc::new(Expr::record(
                        vec![
                            (Rc::from("mapKey"), key_to_node(&k)),
                            (Rc::from("mapValue"), v.clone()),
                        ],
                        u(),
                    ))
                })
                .collect();
            Ok(list_lit(elems))
        }
        "Map/fromList" => {
            check_key_type(&args[0])?;
            fn field<'n>(e: &'n Expr, name: &str) -> Result<&'n Expr, Error> {
                match &e {
                    Expr::Record { fields, .. } => fields
                        .iter()
                        .find(|(k, _)| &**k == name)
                        .map(|(_, v)| &**v)
                        .ok_or_else(|| {
                            Error::EvaluationError(
                                u(),
                                format!(
                                    "{}: Map/fromList: entry missing {}",
                                    GENUINE_SENTINEL, name
                                ),
                            )
                        }),
                    _ => Err(Error::EvaluationError(
                        u(),
                        format!(
                            "{}: Map/fromList: expected a record entry",
                            GENUINE_SENTINEL
                        ),
                    )),
                }
            }
            let mut m = crate::map::PMap::new();
            for e in arg_list(args, 2)? {
                m = m.insert(
                    node_to_key(field(&e, "mapKey")?)?,
                    Rc::new(field(&e, "mapValue")?.clone()),
                );
            }
            Ok(map_node(m))
        }
        "Map/keys" => {
            check_key_type(&args[0])?;
            Ok(list_lit(
                as_map(&args[2])?
                    .iter()
                    .into_iter()
                    .map(|(k, _)| key_to_node(&k))
                    .collect(),
            ))
        }
        "Map/size" => {
            check_key_type(&args[0])?;
            Ok(nat_lit(as_map(&args[2])?.len() as u64))
        }
        // Catch-all: hand embedder-registered builtins (e.g. `duild/*`) to the
        // custom eval hook; without one the application stays stuck
        // `Any/to A x`: `Some v` when `x` is an `Any/from T v` payload whose
        // type `T` is a subtype of `A`, else `None A`. `Any/from` itself has
        // NO eval semantics on purpose — the stuck application spine is the
        // opaque payload, so the payload type survives normalization.
        "Any/to" => {
            let refusal =
                || Error::EvaluationError(u(), "Any/to: expected an Any payload".to_string());
            match &*args[1] {
                Expr::App { func, arg: val, .. } => match &**func {
                    Expr::App {
                        func: head,
                        arg: ty,
                        ..
                    } => match &**head {
                        Expr::Builtin { name, .. } if name.as_ref() == "Any/from" => {
                            if crate::typecheck::is_subtype(ctx, ty, &args[0]) {
                                Ok(some_lit(val.clone()))
                            } else {
                                Ok(none_lit(args[0].clone()))
                            }
                        }
                        _ => Err(refusal()),
                    },
                    _ => Err(refusal()),
                },
                _ => Err(refusal()),
            }
        }
        _ => match &ctx.custom_eval {
            Some(f) => f(ctx, name, args),
            None => Err(Error::EvaluationError(
                u(),
                format!("no eval semantics for builtin `{name}`"),
            )),
        },
    }
}

/// Register the superset builtins in `ctx` (startup, before use).
/// `fix` has no eval fn: `eval::normalize` delta-unfolds it only when applied
/// (`fix A f x…` → `f (fix A f) x…`), and binder bodies containing a `fix`
/// application normalize lazily — intentionally Turing-complete.
pub fn register_superset_builtins(ctx: &mut crate::Context) {
    ctx.register_builtin(BuiltinDef::function("Natural/toHex"));
    ctx.register_builtin(BuiltinDef::function("Natural/fromHex"));
    ctx.register_builtin(BuiltinDef::function("fix"));
    // Always-on Text builtins (dhall-haskell-style extensions, not in the
    // v23 standard): text inspection/parsing/padding helpers. Semantics in
    // dhallrs.md (memories) — Text/length counts Unicode chars, Text/lines
    // splits on '\n' only, etc.
    for name in [
        "Text/split",
        "Text/toCharacters",
        "Text/toNatural",
        "Text/toInteger",
        "Text/length",
        "Text/trim",
        "Text/words",
        "Text/lines",
        "Text/replicate",
        "Text/spaces",
        "Text/pad",
    ] {
        ctx.register_builtin(BuiltinDef::function(name));
    }
    // Core `Map k v` extension type: persistent ref-counted tree, Text/Natural keys
    ctx.register_builtin(BuiltinDef::type_former("Map"));
    ctx.register_builtin(BuiltinDef::function("Map/empty"));
    ctx.register_builtin(BuiltinDef::function("Map/insert"));
    ctx.register_builtin(BuiltinDef::function("Map/delete"));
    ctx.register_builtin(BuiltinDef::function("Map/lookup"));
    ctx.register_builtin(BuiltinDef::function("Map/merge"));
    ctx.register_builtin(BuiltinDef::function("Map/toList"));
    ctx.register_builtin(BuiltinDef::function("Map/fromList"));
    ctx.register_builtin(BuiltinDef::function("Map/keys"));
    ctx.register_builtin(BuiltinDef::function("Map/size"));
    // Superset `Any` top type: `Any/from A v` packs `v : A` opaquely (the
    // stuck application spine is the normal form), `Any/to A x` unpacks it
    // as `Optional A`. Every type is a subtype of `Any`.
    ctx.register_builtin(BuiltinDef::type_former("Any"));
    ctx.register_builtin(BuiltinDef::function("Any/from"));
    ctx.register_builtin(BuiltinDef::function("Any/to"));
}

/// Resolve all imports in `node` via `ctx`'s callbacks. Fetched once (cached
/// per base+import), cycles are errors, `l ? r` is lazy.
pub fn resolve_imports(ctx: &Context, node: &Expr) -> Result<Rc<Expr>, Error> {
    let mut c = Ctx {
        ctx,
        cache: HashMap::new(),
        stack: Vec::new(),
    };
    // `Expr::clone` is shallow (children are `Rc`), so this is one allocation
    // for the root; everything below it is shared with the caller's tree.
    c.go(&Rc::new(node.clone()))
}

struct Ctx<'a> {
    ctx: &'a Context,
    /// `base|kind|hash|mode` -> resolved expression
    cache: HashMap<String, Rc<Expr>>,
    /// file labels currently being resolved (cycle detection)
    stack: Vec<Rc<str>>,
}

/// The value an `as Location` import produces: a `< Environment : Text |
/// Local : Text | Missing | Remote : Text >` alternative naming the import.
fn location_value(imp: &ImportExpr, base: &str, sloc: &SLoc) -> Rc<Expr> {
    let text = Rc::new(Expr::TextType { sloc: sloc.clone() });
    let union_type = Rc::new(Expr::UnionType {
        alts: ["Environment", "Local", "Missing", "Remote"]
            .iter()
            .map(|name| {
                let payload = if *name == "Missing" {
                    None
                } else {
                    Some(Rc::clone(&text))
                };
                (Rc::from(*name), payload)
            })
            .collect(),
        sloc: sloc.clone(),
    });
    let (constructor, payload) = match &imp.kind {
        ImportKind::Missing => ("Missing", None),
        ImportKind::Env(var) => ("Environment", Some(var.to_string())),
        ImportKind::Remote(url) => ("Remote", Some(url.to_string())),
        ImportKind::Local(path) => ("Local", Some(canonicalize_location(base, path))),
    };
    Rc::new(Expr::UnionLiteral {
        constructor: Rc::from(constructor),
        value: payload.map(|s| Rc::new(Expr::text(Rc::from(s.as_str()), sloc.clone()))),
        union_type,
        sloc: sloc.clone(),
    })
}

/// The directory part of a file label (`"<stdin>"` -> `"."`)
fn base_dir(file: &str) -> String {
    match file.rfind('/') {
        Some(i) => file[..i].to_string(),
        None => String::from("."),
    }
}

/// Canonicalize an import's location for `as Location`: chain it with the
/// parent, normalize `.`/`..` textually, and prefix a relative result with
/// `./`. `~/` stays literal — the standard keeps it as written, unlike a
/// real fetch which expands it.
fn canonicalize_location(base: &str, path: &str) -> String {
    let joined = if path.starts_with("~/") || path.starts_with('/') {
        path.to_string()
    } else {
        format!("{}/{}", base, path)
    };
    let absolute = joined.starts_with('/');
    let home = joined.starts_with("~/");
    let mut out: Vec<&str> = Vec::new();
    for seg in joined.split('/') {
        match seg {
            "" | "." => {}
            ".." => match out.last() {
                Some(&last) if last != ".." && last != "~" => {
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
    } else if !home {
        joined.insert_str(0, "./");
    }
    joined
}

impl Ctx<'_> {
    fn go(&mut self, node: &Rc<Expr>) -> Result<Rc<Expr>, Error> {
        let sloc = node.sloc().clone();
        match &**node {
            Expr::Import { import: imp, .. } => self.resolve_one(node, imp),
            Expr::ImportAlt { left, right, .. } => match self.go(left) {
                // lazy: if `left` resolves, `right` is never fetched
                Ok(l) => Ok(l),
                // `?` recovers only `Error::Import`; parse errors and cycles
                // are hard errors (dhall-lang DontRecover* tests)
                Err(Error::Import(..)) => self.go(right),
                Err(e) => Err(e),
            },
            Expr::Lambda { binder, body, .. } => {
                let b = self.remap_binder(binder)?;
                let nb = self.go(body)?;
                if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nb, body) {
                    return Ok(Rc::clone(node));
                }
                Ok(Rc::new(Expr::Lambda {
                    binder: b,
                    body: nb,
                    sloc,
                }))
            }
            Expr::Forall { binder, body, .. } => {
                let b = self.remap_binder(binder)?;
                let nb = self.go(body)?;
                if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nb, body) {
                    return Ok(Rc::clone(node));
                }
                Ok(Rc::new(Expr::Forall {
                    binder: b,
                    body: nb,
                    sloc,
                }))
            }
            Expr::Let {
                binder,
                value,
                body,
                ..
            } => {
                let nv = self.go(value)?;
                let b = self.remap_binder(binder)?;
                let nb = self.go(body)?;
                if Rc::ptr_eq(&b, binder) && Rc::ptr_eq(&nv, value) && Rc::ptr_eq(&nb, body) {
                    return Ok(Rc::clone(node));
                }
                Ok(Rc::new(Expr::Let {
                    binder: b,
                    value: nv,
                    body: nb,
                    sloc,
                }))
            }
            other => {
                let mut err: Option<Error> = None;
                let new_expr = crate::eval::map_children(other, &mut |c| match self.go(c) {
                    Ok(n) => n,
                    Err(e) => {
                        if err.is_none() {
                            err = Some(e);
                        }
                        Rc::clone(c)
                    }
                });
                if let Some(e) = err {
                    return Err(e);
                }
                match new_expr {
                    Some(e) => Ok(Rc::new(e.with_sloc(sloc))),
                    None => Ok(Rc::clone(node)),
                }
            }
        }
    }

    /// Fetch one import, then recursively resolve imports inside it
    fn resolve_one(&mut self, node: &Rc<Expr>, imp: &ImportExpr) -> Result<Rc<Expr>, Error> {
        let base = base_dir(&node.sloc().file);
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
        // persistent across resolve_imports calls of this context
        if let Some(cached) = self.ctx.import_cache.borrow().get(&key) {
            return Ok(cached.clone());
        }
        // `as Location` reads only the import's location, so it never touches
        // the fetch callback and never fails on a nonexistent path.
        if imp.mode == Some(ImportMode::Location) {
            let value = location_value(imp, &base, &node.sloc());
            self.cache.insert(key.clone(), value.clone());
            self.ctx
                .import_cache
                .borrow_mut()
                .insert(key, value.clone());
            return Ok(value);
        }
        let fetched = match &imp.kind {
            // `env:` imports read through the context's env lookup callback
            ImportKind::Env(var) => self.fetch_env(&base, imp, var)?,
            _ => {
                let fetch = self.ctx.fetch_import().ok_or_else(|| {
                    Error::Import(
                        node.sloc().clone(),
                        "no import fetch callback configured on the Context".to_string(),
                    )
                })?;
                fetch(self.ctx, imp, &base)?
            }
        };
        // File-backed imports only; per the FetchImportFn contract
        // `sloc.file` is the canonical per-source identifier.
        let file_backed = !matches!(imp.kind, ImportKind::Missing | ImportKind::Env(_));
        let file = fetched.sloc().file.clone();
        if file_backed {
            if self.stack.contains(&file) {
                // cycles are hard errors: `?` must not recover from them
                return Err(Error::EvaluationError(
                    node.sloc().clone(),
                    format!("import cycle detected at {}", file),
                ));
            }
            self.stack.push(file.clone());
        }
        let resolved = self.go(&fetched);
        if file_backed {
            self.stack.pop();
        }
        let resolved = resolved?;
        self.cache.insert(key.clone(), resolved.clone());
        self.ctx
            .import_cache
            .borrow_mut()
            .insert(key, resolved.clone());
        if file_backed {
            let mut seen = self.ctx.imported_files.borrow_mut();
            if !seen.iter().any(|f| f == &*file) {
                seen.push(file.to_string());
            }
        }
        Ok(resolved)
    }

    /// Resolve an `env:VAR` import via the context's env lookup. A plain
    /// `env:VAR` imports the variable's value as Dhall code (parsed); `as
    /// Text` imports the raw text.
    fn fetch_env(&self, base: &str, imp: &ImportExpr, var: &Rc<str>) -> Result<Rc<Expr>, Error> {
        let sloc = SLoc::new(base, 0, 0);
        match imp.mode {
            None => match self.ctx.env_var(var) {
                Some(v) => {
                    let label = format!("env:{}", var);
                    ast::Parser::parse_with_label(&label, &v)
                        .map(Rc::new)
                        .map_err(|e| {
                            Error::Import(
                                sloc.clone(),
                                format!("env:{} does not parse: {}", var, e),
                            )
                        })
                }
                None => Err(Error::Import(
                    sloc,
                    format!("environment variable {} is not set", var),
                )),
            },
            Some(ImportMode::Text) => match self.ctx.env_var(var) {
                Some(v) => Ok(Rc::new(Expr::text(Rc::from(v.as_str()), sloc))),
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

    /// Rebuild a binder with its annotation/value imports resolved, sharing
    /// the binder itself when neither changed.
    fn remap_binder(&mut self, binder: &Rc<VarDef>) -> Result<Rc<VarDef>, Error> {
        let declared = match &binder.declared_type {
            Some(t) => Some(self.go(t)?),
            None => None,
        };
        let value = match &binder.value {
            Some(v) => Some(self.go(v)?),
            None => None,
        };
        let same = |new: &Option<Rc<Expr>>, old: &Option<Rc<Expr>>| match (new, old) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        if same(&declared, &binder.declared_type) && same(&value, &binder.value) {
            return Ok(Rc::clone(binder));
        }
        Ok(Rc::new(VarDef {
            name: binder.name.clone(),
            sloc: binder.sloc.clone(),
            declared_type: declared,
            value,
            ty: core::cell::RefCell::new(None),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ast::Parser;
    use crate::typecheck::typecheck;

    #[test]
    fn test_registry_lookup() {
        let reg = BuiltinRegistry::new();
        assert!(reg.lookup("Natural/fold").is_some());
        assert!(reg.lookup("List/map").is_some());
        assert!(reg.lookup("List").is_some());
        assert_eq!(
            reg.kind(reg.lookup("List").unwrap()),
            BuiltinKind::TypeFormer
        );
        assert!(reg.lookup("Nonexistent/builtin").is_none());
    }

    #[test]
    fn test_signature_built_as_rust_code() {
        let reg = BuiltinRegistry::new();
        let id = reg.lookup("Natural/isZero").unwrap();
        let sig = reg.type_sig(id);
        // Natural -> Bool is an anonymous forall
        assert!(matches!(&*sig, Expr::Forall { .. }));
        let out = format!("{}", sig);
        assert!(out.contains("Natural -> Bool"), "got: {}", out);
    }

    #[test]
    fn test_signature_caching() {
        let reg = BuiltinRegistry::new();
        let id = reg.lookup("Natural/show").unwrap();
        let sig1 = reg.type_sig(id);
        let sig2 = reg.type_sig(id);
        assert!(Rc::ptr_eq(&sig1, &sig2));
    }

    #[test]
    fn test_registry_covers_standard_builtins() {
        let reg = BuiltinRegistry::new();
        for def in standard_builtins() {
            assert!(
                reg.lookup(&def.name).is_some(),
                "standard builtin not registered: {}",
                def.name
            );
        }
        // Every registered builtin resolves to Expr::Builtin
        for id in 0..reg.len() {
            let name = reg.name(id);
            assert!(matches!(
                reg.resolve_free_name(name),
                Some(Expr::Builtin { .. })
            ));
        }
    }

    /// Adding a builtin means three edits (the registry entry, the signature
    /// in `builtin_sig_code`, the eval arm in `eval_builtin`) and the name
    /// appears in each. This pins the first two together: a registered builtin
    /// with no signature arm hits `unreachable!` on first use, and a signature
    /// whose arity disagrees with the registry silently mis-applies.
    #[test]
    fn test_every_registered_builtin_has_a_signature_of_the_right_arity() {
        let reg = BuiltinRegistry::new();
        for def in standard_builtins() {
            let sig = builtin_sig_code(&def.name);
            let id = reg.lookup(&def.name).expect("registered");
            assert_eq!(
                forall_arity(&sig),
                reg.arity(id),
                "builtin `{}`: signature arity disagrees with the registry",
                def.name
            );
        }
    }

    #[test]
    fn test_ascii_case_builtins() {
        let ctx = crate::Context::new();
        let norm = |src: &str| {
            let n = crate::eval::normalize(&ctx, &Rc::new(Parser::parse_source(src).unwrap()));
            format!("{}", n)
        };
        assert_eq!(norm("Text/asciiUpper \"aBc-1_é\""), "\"ABC-1_é\"");
        assert_eq!(norm("Text/asciiLower \"aBc-1_É\""), "\"abc-1_É\"");
        // Non-ASCII bytes are left alone, unlike Rust's `to_uppercase`
        assert_eq!(norm("Text/asciiUpper \"ß\""), "\"ß\"");
        // A non-literal argument leaves the application stuck
        assert_eq!(
            norm("\\(t : Text) -> Text/asciiUpper t"),
            "\\t : Text -> Text/asciiUpper t"
        );
    }

    #[test]
    fn test_superset_text_and_list_builtins() {
        // Not standard builtins: the reference only has them in the Prelude.
        // They must reduce exactly like the Prelude definitions.
        let ctx = crate::Context::new();
        let norm = |src: &str| {
            let n = crate::eval::normalize(&ctx, &Rc::new(Parser::parse_source(src).unwrap()));
            format!("{}", n)
        };
        assert_eq!(norm("Text/concat [ \"a\", \"b\" ]"), "\"ab\"");
        assert_eq!(norm("Text/concat ([] : List Text)"), "\"\"");
        assert_eq!(norm("Text/concatSep \", \" [ \"a\", \"b\" ]"), "\"a, b\"");
        assert_eq!(norm("Text/concatSep \", \" ([] : List Text)"), "\"\"");
        assert_eq!(norm("List/append Natural [ 1 ] [ 2 ]"), "[1, 2]");
        assert_eq!(
            norm("List/append Natural ([] : List Natural) ([] : List Natural)"),
            "[] : List Natural"
        );
        // A non-literal list leaves the application stuck rather than guessing
        assert_eq!(
            norm("\\(xs : List Natural) -> List/append Natural xs [ 1 ]"),
            "\\xs : List Natural -> List/append Natural xs [1]"
        );
    }

    #[test]
    fn test_is_builtin_name() {
        let ctx = crate::Context::new();
        assert!(ctx.is_builtin_name("List"));
        assert!(ctx.is_builtin_name("Natural/fold"));
        assert!(ctx.is_builtin_name("None"));
        assert!(!ctx.is_builtin_name("Natural"));
        assert!(!ctx.is_builtin_name("myThing"));
    }

    #[test]
    fn test_resolve_free_name() {
        let ctx = crate::Context::new();
        assert_eq!(
            ctx.resolve_free_name("Natural"),
            Some(Expr::NaturalType {
                sloc: SLoc::unknown()
            })
        );
        assert_eq!(
            ctx.resolve_free_name("Type"),
            Some(Expr::TypeType {
                sloc: SLoc::unknown()
            })
        );
        assert!(matches!(
            ctx.resolve_free_name("Natural/fold"),
            Some(Expr::Builtin { .. })
        ));
        assert_eq!(ctx.resolve_free_name("x"), None);
    }

    #[test]
    fn test_register_custom_builtin_on_instance() {
        let mut reg = BuiltinRegistry::new();
        let before = reg.len();
        let sig = Rc::new(Parser::parse_source("Natural -> Natural").unwrap());
        reg.register(BuiltinDef::with_sig("MySuperset/builtin", sig));
        assert_eq!(reg.len(), before + 1);
        let id = reg.lookup("MySuperset/builtin").unwrap();
        assert_eq!(reg.name(id), "MySuperset/builtin");
        assert!(matches!(&*reg.type_sig(id), Expr::Forall { .. }));
    }

    /// An embedder registers a custom builtin on its context; the type
    /// checker and normalizer then resolve it like a standard builtin.
    #[test]
    fn test_register_custom_builtin_on_context() {
        let mut ctx = crate::Context::new();
        let sig = Rc::new(Parser::parse_source("Natural -> Natural").unwrap());
        ctx.register_builtin(BuiltinDef::with_sig("TestSuperset/double", sig));
        assert!(ctx.is_builtin_name("TestSuperset/double"));
        let node = Parser::parse_source_with_ctx("TestSuperset/double 21", &ctx).unwrap();
        let ty = typecheck(&ctx, &node).expect("custom builtin should typecheck");
        assert_eq!(format!("{}", ty), "Natural");
    }

    /// Embedder state lives on the Context as `Box<dyn Any>` and downcasts to
    /// the embedder's type; custom builtin eval arms read it via `embedder::<T>()`.
    #[test]
    fn test_embedder_state() {
        struct MyState {
            factor: u64,
        }
        let mut ctx = crate::Context::new();
        assert!(ctx.embedder::<MyState>().is_none());
        ctx.set_embedder(MyState { factor: 2 });
        assert_eq!(ctx.embedder::<MyState>().unwrap().factor, 2);
        // wrong type downcasts to None
        assert!(ctx.embedder::<u64>().is_none());
    }

    /// The superset builtins: hex conversion and the fixpoint combinator.
    #[test]
    fn test_superset_builtins() {
        let mut ctx = crate::Context::new();
        register_superset_builtins(&mut ctx);
        let norm = |src: &str| {
            let node = Rc::new(Parser::parse_source_with_ctx(src, &ctx).unwrap());
            typecheck(&ctx, &node).expect("should typecheck");
            format!("{}", crate::eval::normalize(&ctx, &node))
        };
        assert_eq!(norm("Natural/toHex 255"), "\"ff\"");
        assert_eq!(norm("Natural/toHex 0"), "\"0\"");
        assert_eq!(norm("Natural/fromHex \"ff\""), "Some 255");
        assert_eq!(norm("Natural/fromHex \"0xFF\""), "Some 255");
        assert_eq!(norm("Natural/fromHex \"nope\""), "None Natural");
        assert_eq!(norm("Natural/fromHex \"\""), "None Natural");
        // fixpoint: factorial via explicit self-application
        assert_eq!(
            norm(
                "fix (Natural -> Natural) (λ(self : Natural -> Natural) → λ(n : Natural) → if Natural/isZero n then 1 else n * self (Natural/subtract 1 n)) 5"
            ),
            "120"
        );
    }

    /// The always-on Text extension builtins (split/toCharacters/toNatural/
    /// toInteger/length/trim/words/lines/replicate/spaces/pad)
    #[test]
    fn test_text_extension_builtins() {
        let mut ctx = crate::Context::new();
        register_superset_builtins(&mut ctx);
        let norm = |src: &str| {
            let node = Rc::new(Parser::parse_source_with_ctx(src, &ctx).unwrap());
            typecheck(&ctx, &node).expect("should typecheck");
            format!("{}", crate::eval::normalize(&ctx, &node))
        };
        // split keeps empty segments; empty separator splits into chars
        assert_eq!(
            norm("Text/split \",\" \"a,,b,\""),
            "[\"a\", \"\", \"b\", \"\"]"
        );
        assert_eq!(norm("Text/split \",\" \"\""), "[\"\"]");
        assert_eq!(norm("Text/split \"\" \"ab\""), "[\"a\", \"b\"]");
        assert_eq!(norm("Text/split \"ab\" \"abxab\""), "[\"\", \"x\", \"\"]");
        assert_eq!(norm("Text/toCharacters \"aé🎉\""), "[\"a\", \"é\", \"🎉\"]");
        assert_eq!(norm("Text/toCharacters \"\""), "[]");
        // words: runs of whitespace, empties dropped; lines: '\n' only, no
        // trailing empty after a final newline, '\r' kept
        assert_eq!(
            norm("Text/words \"  a \\t b\\n c  \""),
            "[\"a\", \"b\", \"c\"]"
        );
        assert_eq!(norm("Text/words \"\""), "[]");
        assert_eq!(norm("Text/lines \"a\\nb\""), "[\"a\", \"b\"]");
        assert_eq!(norm("Text/lines \"a\\n\""), "[\"a\"]");
        assert_eq!(norm("Text/lines \"\\n\""), "[\"\"]");
        assert_eq!(norm("Text/lines \"\""), "[]");
        assert_eq!(norm("Text/lines \"a\\r\\nb\""), "[\"a\r\", \"b\"]");
        assert_eq!(norm("Text/trim \"  a\\t\\n b  \""), "\"a\t\n b\"");
        // length counts Unicode chars, not bytes
        assert_eq!(norm("Text/length \"aé🎉\""), "3");
        assert_eq!(norm("Text/length \"\""), "0");
        // toNatural: digits only (no sign); toInteger: optional sign
        assert_eq!(norm("Text/toNatural \"42\""), "Some 42");
        assert_eq!(norm("Text/toNatural \"\""), "None Natural");
        assert_eq!(norm("Text/toNatural \"+42\""), "None Natural");
        assert_eq!(norm("Text/toNatural \"4x\""), "None Natural");
        assert_eq!(
            norm("Text/toNatural \"18446744073709551616\""),
            "None Natural"
        );
        assert_eq!(norm("Text/toInteger \"+42\""), "Some +42");
        assert_eq!(norm("Text/toInteger \"-42\""), "Some -42");
        assert_eq!(norm("Text/toInteger \"-\""), "None Integer");
        assert_eq!(
            norm("Text/toInteger \"9223372036854775808\""),
            "None Integer"
        );
        assert_eq!(
            norm("Text/toInteger \"-9223372036854775808\""),
            "Some -9223372036854775808"
        );
        // replicate / spaces / pad (pad is left-pad with spaces to min length)
        assert_eq!(norm("Text/replicate 3 \"ha\""), "\"hahaha\"");
        assert_eq!(norm("Text/replicate 0 \"ha\""), "\"\"");
        assert_eq!(norm("Text/spaces 3"), "\"   \"");
        assert_eq!(norm("Text/spaces 0"), "\"\"");
        assert_eq!(norm("Text/pad 5 \"hi\""), "\"   hi\"");
        assert_eq!(norm("Text/pad 2 \"hi\""), "\"hi\"");
        assert_eq!(norm("Text/pad 3 \"hé\""), "\" hé\"");
        // stuck on abstract args (refusal, not an error)
        let node =
            Rc::new(Parser::parse_source_with_ctx("\\(x : Text) -> Text/trim x", &ctx).unwrap());
        typecheck(&ctx, &node).expect("should typecheck");
        assert_eq!(
            format!("{}", crate::eval::normalize(&ctx, &node)),
            "\\x : Text -> Text/trim x"
        );
    }

    /// The core `Map k v` extension: persistent map builtins over Text and
    /// Natural keys, sorted toList, right-biased merge, and a loud error on
    /// unsupported key types
    #[test]
    fn test_map_builtins() {
        let mut ctx = crate::Context::new();
        register_superset_builtins(&mut ctx);
        let norm = |src: &str| {
            let node = Rc::new(Parser::parse_source_with_ctx(src, &ctx).unwrap());
            typecheck(&ctx, &node).expect("should typecheck");
            format!("{}", crate::eval::normalize(&ctx, &node))
        };
        assert_eq!(norm("Map/size Text Text (Map/empty Text Text)"), "0");
        assert_eq!(
            norm("Map/lookup Text Text (Map/insert Text Text (Map/empty Text Text) \"a\" \"1\") \"a\""),
            "Some \"1\""
        );
        assert_eq!(
            norm("Map/lookup Text Text (Map/empty Text Text) \"zzz\""),
            "None Text"
        );
        assert_eq!(
            norm("Map/size Text Text (Map/insert Text Text (Map/insert Text Text (Map/empty Text Text) \"b\" \"2\") \"a\" \"1\")"),
            "2"
        );
        // insert replaces, delete removes
        assert_eq!(
            norm("Map/lookup Text Text (Map/insert Text Text (Map/insert Text Text (Map/empty Text Text) \"a\" \"1\") \"a\" \"9\") \"a\""),
            "Some \"9\""
        );
        assert_eq!(
            norm("Map/size Text Text (Map/delete Text Text (Map/insert Text Text (Map/empty Text Text) \"a\" \"1\") \"a\")"),
            "0"
        );
        // merge is right-biased
        assert_eq!(
            norm("Map/lookup Text Text (Map/merge Text Text (Map/insert Text Text (Map/empty Text Text) \"a\" \"left\") (Map/insert Text Text (Map/empty Text Text) \"a\" \"right\")) \"a\""),
            "Some \"right\""
        );
        // toList is sorted by key; fromList round-trips
        assert_eq!(
            norm("Map/toList Text Text (Map/insert Text Text (Map/insert Text Text (Map/empty Text Text) \"b\" \"2\") \"a\" \"1\")"),
            "[{ mapKey = \"a\", mapValue = \"1\" }, { mapKey = \"b\", mapValue = \"2\" }]"
        );
        assert_eq!(
            norm("Map/size Text Text (Map/fromList Text Text [{ mapKey = \"x\", mapValue = \"1\" }, { mapKey = \"y\", mapValue = \"2\" }])"),
            "2"
        );
        assert_eq!(
            norm("Map/keys Natural Text (Map/insert Natural Text (Map/insert Natural Text (Map/empty Natural Text) 2 \"b\") 1 \"a\")"),
            "[1, 2]"
        );
        // Natural keys work
        assert_eq!(
            norm("Map/lookup Natural Text (Map/insert Natural Text (Map/empty Natural Text) 42 \"x\") 42"),
            "Some \"x\""
        );
        // unsupported key type: loud eval error via the poison slot
        let node = Rc::new(Parser::parse_source_with_ctx("Map/empty Bool Text", &ctx).unwrap());
        typecheck(&ctx, &node).unwrap();
        let _ = crate::eval::normalize(&ctx, &node);
        assert!(ctx.take_eval_error().is_some());
    }

    /// Nested slashed builtin names (`Map/insert`) lex as one identifier
    #[test]
    fn test_nested_slashed_builtin_lexes() {
        let mut ctx = crate::Context::new();
        register_superset_builtins(&mut ctx);
        let node = Rc::new(
            Parser::parse_source_with_ctx("Map/size Text Text (Map/empty Text Text)", &ctx)
                .unwrap(),
        );
        typecheck(&ctx, &node).unwrap();
        assert_eq!(format!("{}", crate::eval::normalize(&ctx, &node)), "0");
    }

    /// In-memory store backing the test context (what a nostd embedder does):
    /// files for local imports plus a map for `env:` lookups. Kept in
    /// `ctx.embedder` so the callbacks below are plain non-capturing fns.
    struct TestStore {
        files: HashMap<String, &'static str>,
        env: HashMap<String, &'static str>,
    }

    fn test_fetch(ctx: &Context, import: &ImportExpr, base: &str) -> Result<Rc<Expr>, Error> {
        let store = ctx.embedder::<TestStore>().expect("test store");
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
                match store.files.get(&full) {
                    Some(src) => Parser::parse_with_label(&full, src).map(Rc::new),
                    None => Err(Error::Import(sloc, format!("no such file: {}", full))),
                }
            }
        }
    }

    fn test_env_lookup(ctx: &Context, name: &str) -> Option<String> {
        ctx.embedder::<TestStore>()
            .unwrap()
            .env
            .get(name)
            .map(|s| s.to_string())
    }

    fn test_ctx() -> Context {
        let mut store = TestStore {
            files: HashMap::new(),
            env: HashMap::new(),
        };
        store.files.insert("./a.dhall".to_string(), "1 + 1");
        store
            .files
            .insert("./b.dhall".to_string(), "./a.dhall + 10"); // transitive
        store.files.insert("./c.dhall".to_string(), "./c.dhall"); // cycle
        store.files.insert("./bad.dhall".to_string(), "1 +"); // parse error
        store.env.insert("ANSWER".to_string(), "42");
        let mut ctx = Context::new();
        ctx.set_embedder(store);
        ctx.set_env_lookup(test_env_lookup);
        ctx.set_fetch_import(test_fetch);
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
        // plain `env:VAR` imports the value as Dhall code; `as Text` as text
        let node = Parser::parse_source("env:ANSWER").unwrap();
        let resolved = resolve_imports(&ctx, &node).unwrap();
        assert_eq!(format!("{}", resolved), "42");
        let node = Parser::parse_source("env:ANSWER as Text").unwrap();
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

#[cfg(feature = "std")]
pub mod output {
    //! Serialize Dhall data values (via [`OutValue`]) to YAML/JSON through serde.

    use serde::ser::{Serialize, SerializeMap, SerializeSeq, Serializer};

    use crate::ast::{Expr, InterpolationPart};
    use crate::Error;

    /// A plain data value; kept separate from the AST, records keep field order.
    #[derive(Clone, Debug, PartialEq)]
    pub enum OutValue {
        /// `None` of an Optional type
        Null,
        Bool(bool),
        Natural(u64),
        Integer(i64),
        Double(f64),
        Text(String),
        List(Vec<OutValue>),
        /// Record fields in source order
        Record(Vec<(String, OutValue)>),
    }

    impl Serialize for OutValue {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            match self {
                OutValue::Null => serializer.serialize_none(),
                OutValue::Bool(b) => serializer.serialize_bool(*b),
                OutValue::Natural(n) => serializer.serialize_u64(*n),
                OutValue::Integer(i) => serializer.serialize_i64(*i),
                OutValue::Double(d) => serializer.serialize_f64(*d),
                OutValue::Text(s) => serializer.serialize_str(s),
                OutValue::List(items) => {
                    let mut seq = serializer.serialize_seq(Some(items.len()))?;
                    for item in items {
                        seq.serialize_element(item)?;
                    }
                    seq.end()
                }
                OutValue::Record(fields) => {
                    let mut map = serializer.serialize_map(Some(fields.len()))?;
                    for (name, value) in fields {
                        map.serialize_entry(name, value)?;
                    }
                    map.end()
                }
            }
        }
    }

    /// Extract a plain data value; anything non-data is an error.
    pub fn node_to_value(node: &Expr) -> Result<OutValue, Error> {
        match node {
            Expr::Natural { value: n, .. } => Ok(OutValue::Natural(*n)),
            Expr::Integer { value: i, .. } => Ok(OutValue::Integer(*i)),
            Expr::Double { value: d, .. } => Ok(OutValue::Double(*d)),
            Expr::Bool { value: b, .. } => Ok(OutValue::Bool(*b)),
            Expr::Text { value: s, .. } => Ok(OutValue::Text(s.to_string())),
            Expr::EmptyRecord { .. } => Ok(OutValue::Record(Vec::new())),
            Expr::Record { fields, .. } => {
                let mut out = Vec::with_capacity(fields.len());
                for (name, value) in fields {
                    out.push((name.to_string(), node_to_value(value)?));
                }
                Ok(OutValue::Record(out))
            }
            Expr::ListLiteral {
                elems: elements, ..
            } => {
                let mut out = Vec::with_capacity(elements.len());
                for element in elements {
                    out.push(node_to_value(element)?);
                }
                Ok(OutValue::List(out))
            }
            // `[] : List T` is the empty list value once checked
            Expr::EmptyList { .. } => Ok(OutValue::List(Vec::new())),
            // union literal: `< A = v >` -> {"A": v}, bare `< A >` -> "A"
            Expr::UnionLiteral {
                constructor, value, ..
            } => match value {
                Some(v) => Ok(OutValue::Record(vec![(
                    constructor.to_string(),
                    node_to_value(v)?,
                )])),
                None => Ok(OutValue::Text(constructor.to_string())),
            },
            // Some x / None T: the optional wrapper is transparent in output
            Expr::OptionalSome { value, .. } => node_to_value(value),
            Expr::OptionalNone { .. } => Ok(OutValue::Null),
            // Bare `None` (e.g. in `None : Optional Natural`) is also a null value
            Expr::Builtin { name, .. } if name.as_ref() == "None" => Ok(OutValue::Null),
            // Interpolated text without embedded expressions is just text;
            // with expressions it needs evaluation first
            Expr::InterpolatedText { parts, .. } => {
                let mut s = String::new();
                for part in parts {
                    match part {
                        InterpolationPart::Text(t) => s.push_str(t),
                        InterpolationPart::Expr(e) => {
                            return Err(Error::Output(
                                e.sloc().clone(),
                                "cannot serialize interpolated text before evaluation".to_string(),
                            ))
                        }
                    }
                }
                Ok(OutValue::Text(s))
            }
            other => Err(Error::Output(
                node.sloc().clone(),
                format!("cannot serialize non-data expression: {}", expr_kind(other)),
            )),
        }
    }

    /// Short human-readable name of an expression kind, for error messages
    fn expr_kind(expr: &Expr) -> String {
        let name = match expr {
            Expr::Natural { .. } => "natural literal",
            Expr::Integer { .. } => "integer literal",
            Expr::Double { .. } => "double literal",
            Expr::Bool { .. } => "bool literal",
            Expr::Text { .. } => "text literal",
            Expr::Bytes { .. } => "bytes literal",
            Expr::Map { .. } => "map",
            Expr::TimeLit { .. } => "time literal",
            Expr::DateLit { .. } => "date literal",
            Expr::TimeZoneLit { .. } => "time zone literal",
            Expr::DateTimeLit { .. } => "date-time literal",
            Expr::Var { .. } => "variable",
            Expr::Builtin { .. } => "builtin",
            Expr::NaturalType { .. }
            | Expr::IntegerType { .. }
            | Expr::DoubleType { .. }
            | Expr::BoolType { .. }
            | Expr::TextType { .. }
            | Expr::BytesType { .. }
            | Expr::TimeType { .. }
            | Expr::DateType { .. }
            | Expr::TimeZoneType { .. } => "primitive type",
            Expr::TypeType { .. } | Expr::KindType { .. } | Expr::SortType { .. } => "universe",
            Expr::Lambda { .. } => "lambda",
            Expr::App { .. } => "function application",
            Expr::Let { .. } => "let expression",
            Expr::If { .. } => "if expression",
            Expr::Annot { .. } => "type annotation",
            Expr::Assert { .. } | Expr::AssertEquiv { .. } => "assert",
            Expr::Forall { .. } => "forall type",
            Expr::Combine { .. } => "combine",
            Expr::Merge { .. } => "merge",
            Expr::ToMap { .. } => "toMap",
            Expr::Record { .. } | Expr::EmptyRecord { .. } => "record literal",
            Expr::RecordType { .. } => "record type",
            Expr::FieldAccess { .. } => "field access",
            Expr::ProjectByLabels { .. } | Expr::ProjectByType { .. } => "record projection",
            Expr::FieldModification { .. } => "with expression",
            Expr::ListLiteral { .. } | Expr::EmptyList { .. } => "list literal",
            Expr::ListType { .. } => "List type",
            Expr::ListAppend { .. } => "list append",
            Expr::OptionalSome { .. } => "Some",
            Expr::OptionalNone { .. } => "None",
            Expr::OptionalType { .. } => "Optional type",
            Expr::UnionLiteral { .. } => "union literal",
            Expr::UnionType { .. } => "union type",
            Expr::CombineTypes { .. } => "combineTypes",
            Expr::TypeEquiv { .. } => "type equivalence",
            Expr::Prefer { .. } => "prefer",
            Expr::TypeApp { .. } => "type application",
            Expr::Import { .. } | Expr::ImportAlt { .. } => "import",
            Expr::And { .. } => "&&",
            Expr::Or { .. } => "||",
            Expr::Not { .. } => "!",
            Expr::Equal { .. } | Expr::NotEqual { .. } => "equality",
            Expr::Less { .. }
            | Expr::LessOrEqual { .. }
            | Expr::Greater { .. }
            | Expr::GreaterOrEqual { .. } => "comparison",
            Expr::Add { .. } => "+",
            Expr::Subtract { .. } => "-",
            Expr::Multiply { .. } => "*",
            Expr::Divide { .. } => "/",
            Expr::Modulo { .. } => "%",
            Expr::TextConcat { .. } => "++",
            Expr::InterpolatedText { .. } => "interpolated text",
        };
        name.to_string()
    }

    /// Serialize a node to a YAML document.
    pub fn to_yaml(node: &Expr) -> Result<String, Error> {
        let value = node_to_value(node)?;
        serde_yaml::to_string(&value).map_err(|e| Error::Output(node.sloc().clone(), e.to_string()))
    }

    /// Serialize a node to JSON.
    pub fn to_json(node: &Expr) -> Result<String, Error> {
        let value = node_to_value(node)?;
        serde_json::to_string(&value).map_err(|e| Error::Output(node.sloc().clone(), e.to_string()))
    }

    /// Render a `Text` value as plain text (no quotes, no escaping).
    pub fn to_text(node: &Expr) -> Result<String, Error> {
        let bad = || {
            Error::Output(
                node.sloc().clone(),
                "cannot print non-Text value with --text".to_string(),
            )
        };
        match &node {
            Expr::Text { value: s, .. } => Ok(s.to_string()),
            // already normalized: no embedded expressions remain
            Expr::InterpolatedText { parts, .. } => {
                let mut s = String::new();
                for part in parts {
                    match part {
                        InterpolationPart::Text(t) => s.push_str(t),
                        InterpolationPart::Expr(_) => return Err(bad()),
                    }
                }
                Ok(s)
            }
            _ => Err(bad()),
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::ast::Parser;

        fn parse(source: &str) -> Expr {
            Parser::parse_source(source).expect("parse failed")
        }

        fn yaml_roundtrip(yaml: &str) -> serde_json::Value {
            serde_yaml::from_str(yaml).expect("invalid yaml emitted")
        }

        #[test]
        fn scalars() {
            assert_eq!(to_yaml(&parse("42")).unwrap(), "42\n");
            assert_eq!(to_yaml(&parse("-3")).unwrap(), "-3\n");
            assert_eq!(to_yaml(&parse("True")).unwrap(), "true\n");
            assert_eq!(to_yaml(&parse("\"hello\"")).unwrap(), "hello\n");

            let y = yaml_roundtrip(&to_yaml(&parse("3.5")).unwrap());
            assert_eq!(y, serde_json::json!(3.5));
        }

        #[test]
        fn records_preserve_order() {
            let y = to_yaml(&parse("{ z = 1, a = 2 }")).unwrap();
            // Field order must be z before a
            let z = y.find("z:").unwrap();
            let a = y.find("a:").unwrap();
            assert!(z < a);
            assert_eq!(y, "z: 1\na: 2\n");

            // Nested records
            let y = to_yaml(&parse("{ outer = { inner = 1 }, x = \"s\" }")).unwrap();
            let v = yaml_roundtrip(&y);
            assert_eq!(v["outer"]["inner"], 1);
            assert_eq!(v["x"], "s");
        }

        #[test]
        fn lists() {
            let y = to_yaml(&parse("[1, 2, 3]")).unwrap();
            let v = yaml_roundtrip(&y);
            assert_eq!(v, serde_json::json!([1, 2, 3]));

            let y = to_yaml(&parse("[{ a = 1 }, { a = 2 }]")).unwrap();
            let v = yaml_roundtrip(&y);
            assert_eq!(v[1]["a"], 2);
        }

        #[test]
        fn optionals() {
            // Some x is transparent
            let y = yaml_roundtrip(&to_yaml(&parse("Some 42")).unwrap());
            assert_eq!(y, serde_json::json!(42));
            // None becomes null
            let y = to_yaml(&parse("None Natural")).unwrap();
            assert_eq!(y.trim(), "null");
        }

        #[test]
        fn json_output() {
            let j = to_json(&parse("{ a = 1, b = [True, False] }")).unwrap();
            let v: serde_json::Value = serde_json::from_str(&j).unwrap();
            assert_eq!(v["b"][0], true);
            assert_eq!(v["a"], 1);
        }

        #[test]
        fn non_data_expressions_error() {
            // Lambda
            let e = to_yaml(&parse("\\(x : Natural) -> x")).unwrap_err();
            assert!(matches!(e, Error::Output(_, _)));

            // Type expressions are not data
            let e = to_yaml(&parse("Natural")).unwrap_err();
            assert!(matches!(e, Error::Output(_, _)));

            // Record types parse as records with type-valued fields: still errors
            let e = to_yaml(&parse("{ x : Natural }")).unwrap_err();
            assert!(matches!(e, Error::Output(_, _)));

            // Variables are not data
            let e = to_json(&parse("x")).unwrap_err();
            assert!(matches!(e, Error::Output(_, _)));
        }

        #[test]
        fn empty_records_and_lists() {
            let y = to_yaml(&parse("{=}")).unwrap();
            assert_eq!(y, "{}\n");

            // `[] : List Natural` (EmptyList node) serializes as an empty list
            let y = to_yaml(&parse("[] : List Natural")).unwrap();
            let v = yaml_roundtrip(&y);
            assert_eq!(v, serde_json::json!([]));
        }

        #[test]
        fn out_value_is_directly_serializable() {
            // Any serde backend can be attached to OutValue directly
            let v = OutValue::Record(vec![
                ("a".to_string(), OutValue::Natural(1)),
                ("b".to_string(), OutValue::Null),
            ]);
            let yaml = serde_yaml::to_string(&v).unwrap();
            assert_eq!(yaml, "a: 1\nb: null\n");
        }
    }
}
