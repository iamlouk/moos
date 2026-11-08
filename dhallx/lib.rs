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
