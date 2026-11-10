//! dhallrs - A Dhall language implementation in Rust
//!
//! This library provides a complete Dhall implementation including:
//! - Lexer/Tokenizer
//! - Parser
//! - Type checker
//! - Evaluator
//!
//! The implementation follows the Dhall specification at:
//! https://docs.dhall-lang.org/

#![allow(dead_code)]
#![allow(clippy::mutable_key_type)]
//! The library is `no_std` + `alloc` when the `std` feature is off; only the
//! text output backends (`output` module) and filesystem `#include` require std.
#![cfg_attr(not(feature = "std"), no_std)]
extern crate alloc;
#[cfg(not(feature = "std"))]
#[macro_use]
extern crate alloc as _alloc_macros;

pub mod ast;
pub mod builtins;
pub mod eval;
pub mod imports;
pub mod lex;
#[cfg(feature = "std")]
pub mod output;
pub mod typecheck;

use alloc::rc::{Rc, Weak};
use alloc::string::String;
use core::fmt::Display;
use hashbrown::HashMap;

#[cfg(not(feature = "std"))]
use alloc::format;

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
        }
    }
}

impl core::error::Error for Error {}

fn format_sloc(sloc: &SLoc) -> String {
    format!("{}:{}:{}", sloc.file, sloc.line, sloc.col)
}

// ============================================================================
// Type System
// ============================================================================

/// A Dhall type, poolable
///
/// Real Dhall types are expressions (`List Natural`, `{ x : Natural }`,
/// `∀(a : Type) → a`, ...), so a checked type is an `Rc<Node>` holding the
/// type expression. `Unchecked` marks nodes the type checker hasn't visited yet.
#[derive(Clone, Debug, PartialEq)]
pub enum Type {
    /// Type not yet checked/inferred
    Unchecked,
    /// A checked type: a Dhall type expression
    Expr(Rc<ast::Node>),
}

impl Display for Type {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        match self {
            Type::Unchecked => write!(f, "<Unchecked>"),
            Type::Expr(node) => write!(f, "{}", node),
        }
    }
}

/// Type pool for deduplication of types.
///
/// Keyed by the type's printed form: two structurally equal types print the
/// same and dedup to one pooled `Rc`. (`0.0` and `-0.0` print differently and
/// so are pooled separately — a missed dedup, never a wrong hit, since equal
/// keys imply equal structure.)
#[derive(Debug)]
pub struct TypePool {
    // RefCell: the crate is single-threaded by design (Rc throughout)
    pool: core::cell::RefCell<HashMap<String, Weak<Type>>>,
}

impl Default for TypePool {
    fn default() -> Self {
        Self::new()
    }
}

impl TypePool {
    pub fn new() -> Self {
        Self {
            pool: core::cell::RefCell::new(HashMap::new()),
        }
    }

    /// Intern a type, returning a pooled Rc if available
    pub fn intern(&self, ty: Type) -> Rc<Type> {
        let key = format!("{}", ty);

        // Try to read existing entry
        {
            let pool = self.pool.borrow();
            if let Some(weak) = pool.get(&key) {
                if let Some(rc) = weak.upgrade() {
                    return rc;
                }
            }
        }

        // Create new Rc and insert into pool
        let rc = Rc::new(ty);
        {
            let mut pool = self.pool.borrow_mut();
            pool.insert(key, Rc::downgrade(&rc));
        }
        rc
    }

    /// Get or create the Unchecked type
    pub fn unchecked(&self) -> Rc<Type> {
        self.intern(Type::Unchecked)
    }

    /// Intern a checked type expression
    pub fn expr(&self, node: Rc<ast::Node>) -> Rc<Type> {
        self.intern(Type::Expr(node))
    }
}

/// Primitive type and constant names of the Dhall language.
///
/// Free variables with these names resolve to the given AST form (binders
/// shadow them); they live here at the crate root, next to [`Context`],
/// instead of as string literals scattered through the registry.
pub mod primitive {
    use crate::ast::Expr;

    pub const NATURAL: &str = "Natural";
    pub const INTEGER: &str = "Integer";
    pub const DOUBLE: &str = "Double";
    pub const BOOL: &str = "Bool";
    pub const TEXT: &str = "Text";
    pub const BYTES: &str = "Bytes";
    pub const NAN: &str = "NaN";
    pub const TYPE: &str = "Type";
    pub const KIND: &str = "Kind";
    pub const SORT: &str = "Sort";

    /// The expression a primitive `name` resolves to, if it is one.
    pub fn resolve(name: &str) -> Option<Expr> {
        Some(match name {
            NATURAL => Expr::NaturalType,
            INTEGER => Expr::IntegerType,
            DOUBLE => Expr::DoubleType,
            BOOL => Expr::BoolType,
            TEXT => Expr::TextType,
            BYTES => Expr::BytesType,
            NAN => Expr::Double(f64::NAN),
            TYPE => Expr::TypeType,
            KIND => Expr::KindType,
            SORT => Expr::SortType,
            _ => return None,
        })
    }
}

// ============================================================================
// Context: the embedder-facing dhall context
// ============================================================================

/// Callback: fetch one non-`env:` import (`base` is the directory of the
/// file currently being resolved, `"."` for stdin). Receives the [`Context`]
/// so the embedder can e.g. parse fetched files with the same builtins.
pub type FetchImportFn =
    Rc<dyn Fn(&Context, &ast::ImportExpr, &str) -> Result<Rc<ast::Node>, Error>>;

/// Callback: look up an environment variable for `env:` imports.
pub type EnvLookupFn = Rc<dyn Fn(&str) -> Option<String>>;

/// The dhall context: the builtin registry plus the embedder-supplied
/// callbacks for import fetching and environment variable access.
///
/// Created and dropped by the embedding binary/lib (e.g. `cli.rs`) and
/// threaded explicitly through [`imports::resolve_imports`],
/// [`typecheck::typecheck`] and [`eval::normalize`] — the crate keeps no
/// global state.
pub struct Context {
    builtins: builtins::BuiltinRegistry,
    fetch_import: Option<FetchImportFn>,
    env_lookup: Option<EnvLookupFn>,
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
            builtins: builtins::BuiltinRegistry::new(),
            fetch_import: None,
            env_lookup: None,
        }
    }

    /// Register an additional builtin (superset extension point).
    /// Returns the builtin's id in the registry.
    pub fn register_builtin(&mut self, def: builtins::BuiltinDef) -> usize {
        self.builtins.register(def)
    }

    /// The builtin registry held by this context
    pub fn builtins(&self) -> &builtins::BuiltinRegistry {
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

    /// Look up an environment variable (`env:` imports); `None` when unset
    /// or no callback is configured
    pub fn env_var(&self, name: &str) -> Option<String> {
        self.env_lookup.as_ref().and_then(|f| f(name))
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
    pub fn builtin_type_sig(&self, name: &str) -> Option<Rc<ast::Node>> {
        self.builtins.lookup(name).map(|id| self.builtins.type_sig(id))
    }

    /// Arity of the builtin `name` (leading foralls of its signature).
    pub fn builtin_arity(&self, name: &str) -> Option<usize> {
        self.builtins.lookup(name).map(|id| self.builtins.arity(id))
    }

    /// Apply the builtin `name` to fully-normalized `args`, if it has
    /// evaluation semantics. Returns `None` when the builtin has no `eval`
    /// or it refuses (e.g. a non-lambda argument), leaving the application
    /// stuck.
    pub fn try_eval_builtin(&self, name: &str, args: &[Rc<ast::Node>]) -> Option<Rc<ast::Node>> {
        // Extract the eval fn first, then call it without holding any
        // registry borrow: eval fns normalize their result, which re-enters
        // the context.
        let f = self.builtins.lookup(name).and_then(|id| self.builtins.eval_fn(id))?;
        f(self, args).ok()
    }

    // -- pipeline: the stages an embedder drives, in order --

    /// Lex+parse `source`, labeled `label` (file name for error messages),
    /// using this context's builtins for slashed identifiers.
    pub fn parse(&self, label: &str, source: &str) -> Result<ast::Node, Error> {
        ast::Parser::parse_with_label_ctx(label, source, self)
    }

    /// Resolve all imports in a parsed expression through this context's
    /// callbacks (`env:` via the env lookup, others via the fetch callback).
    pub fn resolve_imports(&self, node: &ast::Node) -> Result<Rc<ast::Node>, Error> {
        imports::resolve_imports(self, node)
    }

    /// Typecheck an import-resolved expression; returns the inferred type.
    pub fn typecheck(&self, node: &ast::Node) -> Result<Rc<Type>, Error> {
        typecheck::typecheck(self, node)
    }

    /// Normalize (fully evaluate) a typechecked expression.
    pub fn normalize(&self, node: &ast::Node) -> ast::Node {
        eval::normalize(self, node)
    }

    /// The full pipeline up to typechecking: parse `source`, resolve its
    /// imports, typecheck. Returns the resolved expression and its type.
    pub fn load(&self, label: &str, source: &str) -> Result<(Rc<ast::Node>, Rc<Type>), Error> {
        let node = self.parse(label, source)?;
        let node = self.resolve_imports(&node)?;
        let ty = self.typecheck(&node)?;
        Ok((node, ty))
    }
}
