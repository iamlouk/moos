//! Dhall builtins registry.
//!
//! A builtin's type signature is expressed as **Rust code**: a [`TypeFn`]
//! closure that builds the signature AST directly — no Dhall source text is
//! parsed. Evaluation semantics attach as an optional [`EvalFn`].
//!
//! The registry is a thread-local global (see [`with_global_registry`]) so
//! that both library embedders and the `dhall` binary can register additional
//! builtins (the superset extension point) before use via [`register`]. The
//! standard Dhall builtins are registered automatically on first access.

use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::string::String;
use alloc::vec::Vec;

#[cfg(not(feature = "std"))]
use alloc::string::ToString;
use core::cell::RefCell;
use hashbrown::HashMap;



use crate::ast::{Expr, Node, VarDef};
use crate::SLoc;

/// How the type checker treats a builtin
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BuiltinKind {
    /// A function with the type given by `type_fn`
    Function,
    /// A type former applied like `List T` / `Optional T`; the checker has
    /// special rules for these beyond the signature
    TypeFormer,
}

/// Evaluation semantics of a builtin. Arguments are the fully-applied
/// operands in order.
pub type EvalFn = Rc<dyn Fn(&[Rc<Node>]) -> Result<Rc<Node>, crate::Error>>;

/// Builds the builtin's type signature as an AST, in Rust code.
pub type TypeFn = Rc<dyn Fn() -> Rc<Node>>;

/// A builtin definition
pub struct BuiltinDef {
    pub name: Rc<str>,
    pub kind: BuiltinKind,
    /// Type signature, built as Rust code on first use and cached
    pub type_fn: TypeFn,
    /// Evaluation semantics (extension point)
    pub eval: Option<EvalFn>,
}

impl BuiltinDef {
    pub fn function(name: impl Into<Rc<str>>, type_fn: impl Fn() -> Rc<Node> + 'static) -> Self {
        Self {
            name: name.into(),
            kind: BuiltinKind::Function,
            type_fn: Rc::new(type_fn),
            eval: None,
        }
    }

    pub fn type_former(
        name: impl Into<Rc<str>>,
        type_fn: impl Fn() -> Rc<Node> + 'static,
    ) -> Self {
        Self {
            name: name.into(),
            kind: BuiltinKind::TypeFormer,
            type_fn: Rc::new(type_fn),
            eval: None,
        }
    }

    /// Attach evaluation semantics (builder style).
    pub fn with_eval(mut self, eval: EvalFn) -> Self {
        self.eval = Some(eval);
        self
    }
}

/// The builtin registry: lookup table plus lazily built signature types.
#[derive(Default)]
pub struct BuiltinRegistry {
    defs: Vec<BuiltinDef>,
    by_name: HashMap<Rc<str>, usize>,
    /// Lazily built signatures, parallel to `defs`
    types: RefCell<Vec<Option<Rc<Node>>>>,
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

    /// The builtin's type signature, built by its `type_fn` on first use and
    /// cached. Building is Rust code and cannot fail.
    pub fn type_sig(&self, id: usize) -> Rc<Node> {
        if let Some(Some(sig)) = self.types.borrow().get(id) {
            return sig.clone();
        }
        let sig = (self.defs[id].type_fn)();
        self.types.borrow_mut()[id] = Some(sig.clone());
        sig
    }

    /// Is `name` a registered builtin?
    pub fn is_builtin_name(&self, name: &str) -> bool {
        self.by_name.contains_key(name)
    }

    /// Is `prefix` the module part of at least one registered builtin
    /// (e.g. `Natural` for `Natural/fold`)? Used by the lexer to decide
    /// whether `/` continues an identifier.
    pub fn is_builtin_module(&self, prefix: &str) -> bool {
        self.defs.iter().any(|d| {
            d.name
                .strip_prefix(prefix)
                .is_some_and(|rest| rest.starts_with('/'))
        })
    }

    /// Resolve a free variable name to its meaning as an *expression*.
    ///
    /// Used by the normalizer and type checker: the primitive type names
    /// become their AST constants, builtin names become `Expr::Builtin`.
    /// Binders shadow these names (resolution only applies to free vars).
    pub fn resolve_free_name(&self, name: &str) -> Option<Expr> {
        match name {
            "Natural" => Some(Expr::NaturalType),
            "Integer" => Some(Expr::IntegerType),
            "Double" => Some(Expr::DoubleType),
            "Bool" => Some(Expr::BoolType),
            "Text" => Some(Expr::TextType),
            "Bytes" => Some(Expr::BytesType),
            "NaN" => Some(Expr::Double(f64::NAN)),
            "Type" => Some(Expr::TypeType),
            "Kind" => Some(Expr::KindType),
            "Sort" => Some(Expr::SortType),
            _ if self.is_builtin_name(name) => Some(Expr::Builtin(Rc::from(name))),
            _ => None,
        }
    }

    /// The builtin's evaluation semantics, if registered
    pub fn eval_fn(&self, id: usize) -> Option<EvalFn> {
        self.defs[id].eval.clone()
    }

    /// Arity: number of leading `forall`s in the signature
    pub fn arity(&self, id: usize) -> usize {
        forall_arity(&self.type_sig(id))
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
fn forall_arity(node: &Node) -> usize {
    let mut n = 0;
    let mut cur = node;
    while let Expr::Forall { body, .. } = &cur.expr {
        n += 1;
        cur = body;
    }
    n
}

// ============================================================================
// Global registry: the embedder/binary extension point
// ============================================================================
//
// The crate is single-threaded (Rc/RefCell everywhere). Under std the global
// registry is a thread-local (so tests stay isolated); under nostd there is
// no thread_local, so a plain static is used — sound only on the
// single-threaded nostd targets this crate supports.

#[cfg(feature = "std")]
thread_local! {
    static GLOBAL: RefCell<BuiltinRegistry> = RefCell::new(BuiltinRegistry::new());
}

#[cfg(not(feature = "std"))]
mod nostd_global {
    /// Sync wrapper for the global registry.
    /// SAFETY: dhallrs is single-threaded by design (Rc/RefCell throughout,
    /// !Send/!Sync types in every public API), so sharing this static is sound
    /// on single-threaded targets; multithreaded use is already impossible.
    pub struct SyncCell<T>(pub core::cell::RefCell<T>);
    unsafe impl<T> Sync for SyncCell<T> {}
    impl<T> SyncCell<T> {
        pub const fn new(v: T) -> Self {
            Self(core::cell::RefCell::new(v))
        }
    }
}

#[cfg(not(feature = "std"))]
static GLOBAL: nostd_global::SyncCell<Option<BuiltinRegistry>> = nostd_global::SyncCell::new(None);

#[cfg(feature = "std")]
fn with_global_registry_mut<R>(f: impl FnOnce(&mut BuiltinRegistry) -> R) -> R {
    GLOBAL.with(|g| f(&mut g.borrow_mut()))
}

#[cfg(not(feature = "std"))]
fn with_global_registry_mut<R>(f: impl FnOnce(&mut BuiltinRegistry) -> R) -> R {
    let mut g = GLOBAL.0.borrow_mut();
    f(g.get_or_insert_with(BuiltinRegistry::new))
}

/// Run `f` with the global builtin registry.
pub fn with_global_registry<R>(f: impl FnOnce(&BuiltinRegistry) -> R) -> R {
    with_global_registry_mut(|reg| f(reg))
}

/// Register an additional builtin in the global registry.
///
/// Call this at startup (from a library embedder or the binary) before
/// typechecking/normalizing; registered names then resolve like the standard
/// builtins everywhere.
pub fn register(def: BuiltinDef) {
    with_global_registry_mut(|reg| {
        reg.register(def);
    });
}

/// Is `name` a registered builtin (standard or custom)?
pub fn is_builtin_name(name: &str) -> bool {
    with_global_registry(|reg| reg.is_builtin_name(name))
}

/// Is `prefix` a builtin module name (lexer: does `/` continue the ident)?
pub fn is_builtin_module(prefix: &str) -> bool {
    with_global_registry(|reg| reg.is_builtin_module(prefix))
}

/// Resolve a free variable name to its meaning as an *expression*.
pub fn resolve_free_name(name: &str) -> Option<Expr> {
    with_global_registry(|reg| reg.resolve_free_name(name))
}

/// The type signature of the builtin `name`, built and cached on first use.
pub fn builtin_type_sig(name: &str) -> Option<Rc<Node>> {
    with_global_registry(|reg| reg.lookup(name).map(|id| reg.type_sig(id)))
}

/// Arity of the builtin `name` (leading foralls of its signature).
pub fn builtin_arity(name: &str) -> Option<usize> {
    with_global_registry(|reg| reg.lookup(name).map(|id| reg.arity(id)))
}

/// Apply the builtin `name` to fully-normalized `args`, if it has evaluation
/// semantics. Returns `None` when the builtin has no `eval` or it refuses
/// (e.g. a non-lambda argument), leaving the application stuck.
pub fn try_eval_builtin(name: &str, args: &[Rc<Node>]) -> Option<Rc<Node>> {
    // Extract the eval fn first and drop the registry borrow before calling:
    // eval fns normalize their result, which re-enters the registry.
    let f = with_global_registry(|reg| reg.lookup(name).and_then(|id| reg.eval_fn(id)))?;
    f(args).ok()
}

// ============================================================================
// Type-building helpers: signatures as Rust code
// ============================================================================

fn u() -> SLoc {
    SLoc::unknown()
}

/// A variable use `x`
fn var(name: &str) -> Rc<Node> {
    Rc::new(Node::var(Rc::from(name), u()))
}

/// `forall (name : dom) -> cod(var(name))`
fn forall(name: &str, dom: Rc<Node>, cod: impl FnOnce(Rc<Node>) -> Rc<Node>) -> Rc<Node> {
    let mut binder = VarDef::new(Rc::from(name), u());
    Rc::get_mut(&mut binder).unwrap().declared_type = Some(dom);
    let body = cod(var(name));
    Rc::new(Node::forall(binder, body.as_ref().clone(), u()))
}

/// `dom -> cod` (arrow sugar: an anonymous forall)
fn arr(dom: Rc<Node>, cod: Rc<Node>) -> Rc<Node> {
    forall("_", dom, move |_| cod)
}

/// `λ(name : dom) -> cod(var(name))`
fn lambda(name: &str, dom: Rc<Node>, cod: impl FnOnce(Rc<Node>) -> Rc<Node>) -> Rc<Node> {
    let mut binder = VarDef::new(Rc::from(name), u());
    Rc::get_mut(&mut binder).unwrap().declared_type = Some(dom);
    let body = cod(var(name));
    Rc::new(Node::lambda(binder, body, u()))
}

/// Function application `f x`
fn app(f: Rc<Node>, x: Rc<Node>) -> Rc<Node> {
    Rc::new(Node::app(f.as_ref().clone(), x.as_ref().clone(), u()))
}

/// A builtin reference
fn builtin(name: &str) -> Rc<Node> {
    Rc::new(Node::new(Expr::Builtin(Rc::from(name)), u()))
}

/// A type/kind constant
fn k(expr: Expr) -> Rc<Node> {
    Rc::new(Node::new(expr, u()))
}

fn ty() -> Rc<Node> {
    k(Expr::TypeType)
}
fn nat() -> Rc<Node> {
    k(Expr::NaturalType)
}
fn int() -> Rc<Node> {
    k(Expr::IntegerType)
}
fn dbl() -> Rc<Node> {
    k(Expr::DoubleType)
}
fn bool_t() -> Rc<Node> {
    k(Expr::BoolType)
}
fn text_t() -> Rc<Node> {
    k(Expr::TextType)
}

/// `List a`
fn list(a: Rc<Node>) -> Rc<Node> {
    app(builtin("List"), a)
}

/// `Optional a`
fn opt(a: Rc<Node>) -> Rc<Node> {
    app(builtin("Optional"), a)
}

/// `{ index : Natural, value : a }` (record type)
fn indexed(a: Rc<Node>) -> Rc<Node> {
    Rc::new(Node::new(
        Expr::RecordType(vec![
            (Rc::from("index"), Box::new(nat().as_ref().clone())),
            (Rc::from("value"), Box::new(a.as_ref().clone())),
        ]),
        u(),
    ))
}

// ============================================================================
// Evaluation semantics of the first-order builtins
// ============================================================================

fn nat_lit(n: u64) -> Rc<Node> {
    Rc::new(Node::natural(n, u()))
}
fn int_lit(i: i64) -> Rc<Node> {
    Rc::new(Node::integer(i, u()))
}
fn dbl_lit(d: f64) -> Rc<Node> {
    Rc::new(Node::double(d, u()))
}
fn bool_lit(b: bool) -> Rc<Node> {
    Rc::new(Node::bool(b, u()))
}
fn text_lit(s: String) -> Rc<Node> {
    Rc::new(Node::text(Rc::from(s.as_str()), u()))
}
fn list_lit(elems: Vec<Node>) -> Rc<Node> {
    Rc::new(Node::new(
        Expr::ListLiteral(elems.into_iter().map(Box::new).collect()),
        u(),
    ))
}
fn some_lit(v: Rc<Node>) -> Rc<Node> {
    Rc::new(Node::new(Expr::OptionalSome(Box::new(v.as_ref().clone())), u()))
}
fn none_lit(ty: Rc<Node>) -> Rc<Node> {
    Rc::new(Node::new(Expr::OptionalNone(Box::new(ty.as_ref().clone())), u()))
}

fn as_natural(n: &Node) -> Option<u64> {
    match &n.expr {
        Expr::Natural(v) => Some(*v),
        _ => None,
    }
}
fn as_integer(n: &Node) -> Option<i64> {
    match &n.expr {
        Expr::Integer(v) => Some(*v),
        _ => None,
    }
}
fn as_double(n: &Node) -> Option<f64> {
    match &n.expr {
        Expr::Double(v) => Some(*v),
        _ => None,
    }
}
fn as_text(n: &Node) -> Option<Rc<str>> {
    match &n.expr {
        Expr::Text(s) => Some(s.clone()),
        _ => None,
    }
}
/// List literal elements; `[] : List T` counts as the empty list
fn as_list(n: &Node) -> Option<Vec<Node>> {
    match &n.expr {
        Expr::ListLiteral(elems) => Some(elems.iter().map(|e| e.as_ref().clone()).collect()),
        Expr::EmptyList(_) => Some(Vec::new()),
        _ => None,
    }
}

/// Apply a lambda to an argument and normalize (beta), if `f` is a lambda.
fn apply(f: &Node, arg: &Node) -> Option<Node> {
    if let Expr::Lambda { binder, body } = &f.expr {
        let reduced = crate::eval::subst(body, &binder.name, arg);
        Some(crate::eval::normalize(&reduced))
    } else {
        None
    }
}

/// Apply `f` to `arg`: beta-reduce if `f` is a lambda, otherwise build the
/// application syntactically (it may stay stuck) and normalize.
fn apply_or_build(f: &Node, arg: &Node) -> Node {
    apply(f, arg).unwrap_or_else(|| {
        crate::eval::normalize(&Node::app(f.clone(), arg.clone(), arg.sloc.clone()))
    })
}

/// Dhall `Double` printing: integral values get a `.0` suffix
fn show_double(d: f64) -> String {
    if d % 1.0 == 0.0 {
        format!("{:.1}", d)
    } else {
        format!("{}", d)
    }
}

/// Dhall `Text/show`: double-quoted with the standard escape table —
/// `\"`, `\\`, named escapes for backspace/formfeed/newline/CR/tab, and
/// `\uXXXX` (lowercase hex) for `$` and other control characters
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

/// Generate an `arg_*` accessor: extract argument `i` as a literal via the
/// matching `as_*` extractor, or fail with a "expected a ... literal" error.
macro_rules! arg_extractor {
    ($name:ident, $as:ident, $ty:ty, $what:literal) => {
        fn $name(args: &[Rc<Node>], i: usize) -> Result<$ty, crate::Error> {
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
arg_extractor!(arg_list, as_list, Vec<Node>, "list");

fn eval_natural_is_zero(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(bool_lit(arg_natural(args, 0)? == 0))
}
fn eval_natural_even(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(bool_lit(arg_natural(args, 0)? % 2 == 0))
}
fn eval_natural_odd(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(bool_lit(arg_natural(args, 0)? % 2 == 1))
}
fn eval_natural_to_integer(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(int_lit(arg_natural(args, 0)? as i64))
}
fn eval_natural_show(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(text_lit(format!("{}", arg_natural(args, 0)?)))
}
/// `Natural/subtract x y` = `max(0, y - x)` — the first argument is the
/// subtrahend, the second the minuend
fn eval_natural_subtract(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    // symbolic: `subtract x x` -> 0, `subtract x 0` -> 0
    if args[0].expr == args[1].expr || matches!(&args[1].expr, Expr::Natural(0)) {
        return Ok(nat_lit(0));
    }
    let x = arg_natural(args, 0)?;
    if x == 0 {
        return Ok(args[1].clone());
    }
    let y = arg_natural(args, 1)?;
    Ok(nat_lit(y.saturating_sub(x)))
}
fn eval_integer_show(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let i = arg_integer(args, 0)?;
    // Dhall shows non-negative integers with an explicit '+'
    Ok(text_lit(if i >= 0 {
        format!("+{}", i)
    } else {
        format!("{}", i)
    }))
}
fn eval_integer_to_double(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(dbl_lit(arg_integer(args, 0)? as f64))
}
fn eval_integer_clamp(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(nat_lit(arg_integer(args, 0)?.max(0) as u64))
}
fn eval_double_show(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(text_lit(show_double(arg_double(args, 0)?)))
}
fn eval_text_show(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    match &args[0].expr {
        Expr::Text(s) => Ok(text_lit(show_text(s))),
        _ => Err(crate::Error::EvaluationError(
            u(),
            "Text/show: expected a Text literal".to_string(),
        )),
    }
}

/// `Text/replace needle replacement haystack`: replace all non-overlapping
/// occurrences of `needle` in `haystack`. With a literal needle and
/// haystack but an abstract replacement, builds an interpolated text.
/// Stuck when needle or haystack is abstract.
fn eval_text_replace(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let needle = arg_text(args, 0)?;
    let repl = &args[1];
    // push the replacement as interpolation parts, splicing an interpolated
    // replacement's own chunks (`"-${x}-"` inlines, not nests)
    fn push_repl(parts: &mut Vec<crate::ast::InterpolationPart>, repl: &Rc<Node>) {
        match &repl.expr {
            Expr::InterpolatedText(ps) => parts.extend(ps.iter().cloned()),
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
                Ok(Rc::new(Node::new(Expr::InterpolatedText(parts), u())))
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
    Ok(Rc::new(Node::new(Expr::InterpolatedText(parts), u())))
}

fn eval_integer_negate(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(int_lit(-arg_integer(args, 0)?))
}

/// `showConstructor e` for a union literal / `Some` / `None`: the
/// constructor name as text
fn eval_show_constructor(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let name = match &args[0].expr {
        Expr::UnionLiteral { constructor, .. } => constructor.clone(),
        Expr::OptionalSome(_) => Rc::from("Some"),
        Expr::OptionalNone(_) => Rc::from("None"),
        _ => {
            return Err(crate::Error::EvaluationError(
                u(),
                "showConstructor: expected a union literal, Some or None".to_string(),
            ))
        }
    };
    Ok(text_lit(name.to_string()))
}
fn eval_none(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(none_lit(args[0].clone()))
}
fn eval_list_length(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(nat_lit(arg_list(args, 1)?.len() as u64))
}
fn eval_list_head(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let l = arg_list(args, 1)?;
    match l.first() {
        Some(e) => Ok(some_lit(Rc::new(e.clone()))),
        None => Ok(none_lit(args[0].clone())),
    }
}
fn eval_list_last(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let l = arg_list(args, 1)?;
    match l.last() {
        Some(e) => Ok(some_lit(Rc::new(e.clone()))),
        None => Ok(none_lit(args[0].clone())),
    }
}
fn eval_list_indexed(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let elems = arg_list(args, 1)?;
    if elems.is_empty() {
        // empty result keeps its type: `[] : List { index : Natural, value : a }`
        return Ok(Rc::new(Node::new(
            Expr::EmptyList(Box::new(list(indexed(args[0].clone())).as_ref().clone())),
            u(),
        )));
    }
    let out: Vec<Node> = elems
        .iter()
        .enumerate()
        .map(|(i, e)| {
            Node::new(
                Expr::Record(vec![
                    (Rc::from("index"), Box::new(Node::natural(i as u64, u()))),
                    (Rc::from("value"), Box::new(e.clone())),
                ]),
                u(),
            )
        })
        .collect();
    Ok(list_lit(out))
}
fn eval_list_reverse(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let elems = arg_list(args, 1)?;
    if elems.is_empty() {
        return Ok(Rc::new(Node::new(
            Expr::EmptyList(Box::new(list(args[0].clone()).as_ref().clone())),
            u(),
        )));
    }
    let out: Vec<Node> = elems.iter().rev().cloned().collect();
    Ok(list_lit(out))
}
fn eval_list_map(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let f = &args[2];
    let elems = arg_list(args, 3)?;
    let mut out = Vec::with_capacity(elems.len());
    for e in elems {
        out.push(apply_or_build(f, &e));
    }
    Ok(list_lit(out))
}
fn eval_list_fold(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let f = &args[3];
    let mut acc = args[4].as_ref().clone();
    for e in arg_list(args, 1)? {
        acc = apply_or_build(&apply_or_build(f, &e), &acc);
    }
    Ok(Rc::new(acc))
}

/// `Natural/fold n T succ zero`: iterate `succ` n times starting from `zero`.
/// Stays stuck when `succ` is not a lambda (e.g. a free variable).
fn eval_natural_fold(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let n = arg_natural(args, 0)?;
    let succ = &args[2];
    let mut acc = args[3].as_ref().clone();
    for _ in 0..n {
        acc = apply_or_build(succ, &acc);
    }
    Ok(Rc::new(acc))
}

/// `Natural/build g` expands to `g Natural (λ(x : Natural) → x + 1) 0`.
/// The application is built syntactically, so it also fires when `g` is a
/// stuck term (e.g. `Natural/build (Natural/fold x)`).
fn eval_natural_build(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let g = &args[0];
    let succ = lambda("x", nat(), |x| {
        Rc::new(Node::new(
            Expr::Add(Box::new(x.as_ref().clone()), Box::new(nat_lit(1).as_ref().clone())),
            u(),
        ))
    });
    let term = app(app(app(g.clone(), nat()), succ), nat_lit(0));
    Ok(Rc::new(crate::eval::normalize(&term)))
}

/// `List/build A g` expands to
/// `g (List A) (λ(x : A) → λ(xs : List A) → [x] # xs) ([] : List A)`.
fn eval_list_build(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let a = &args[0];
    let g = &args[1];
    // binder names match the standard's normal form (`a` / `as`)
    let cons = lambda("a", a.clone(), |x| {
        lambda("as", list(a.clone()), |xs| {
            Rc::new(Node::new(
                Expr::ListAppend {
                    list: Box::new(list_lit(vec![x.as_ref().clone()]).as_ref().clone()),
                    element: Box::new(xs.as_ref().clone()),
                },
                u(),
            ))
        })
    });
    let nil = Rc::new(Node::new(Expr::EmptyList(Box::new(list(a.clone()).as_ref().clone())), u()));
    let term = app(app(app(g.clone(), list(a.clone())), cons), nil);
    Ok(Rc::new(crate::eval::normalize(&term)))
}

/// `Optional/build A g` expands to
/// `g (Optional A) (λ(x : A) → Some x) (None A)`.
fn eval_optional_build(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    let a = &args[0];
    let g = &args[1];
    let some = lambda("x", a.clone(), some_lit);
    let none = app(builtin("None"), a.clone());
    let term = app(app(app(g.clone(), opt(a.clone())), some), none);
    Ok(Rc::new(crate::eval::normalize(&term)))
}

/// `Optional/fold A opt O f z`: `f v` for `Some v`, `z` for `None`.
fn eval_optional_fold(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    match &args[1].expr {
        Expr::OptionalSome(v) => Ok(Rc::new(apply_or_build(&args[3], v))),
        Expr::OptionalNone(_) => Ok(args[4].clone()),
        _ => Err(crate::Error::EvaluationError(
            u(),
            "Optional/fold: expected Some or None".to_string(),
        )),
    }
}

/// The standard Dhall builtins, with signatures as Rust code. Domain/codomain
/// parameter names are kept distinct where the standard reuses a name, since
/// evaluation is name-based de Bruijn.
fn standard_builtins() -> Vec<BuiltinDef> {
    vec![
        // Type formers
        BuiltinDef::type_former("List", || forall("a", ty(), |_| ty())),
        BuiltinDef::type_former("Optional", || forall("a", ty(), |_| ty())),
        // Optional
        BuiltinDef::function("None", || forall("a", ty(), opt))
            .with_eval(Rc::new(eval_none)),
        BuiltinDef::function("Optional/build", || {
            forall("a", ty(), |a| {
                arr(
                    forall("optional", ty(), |o| {
                        arr(arr(a.clone(), o.clone()), arr(o.clone(), opt(a.clone())))
                    }),
                    opt(a),
                )
            })
        })
        .with_eval(Rc::new(eval_optional_build)),
        BuiltinDef::function("Optional/fold", || {
            forall("a", ty(), |a| {
                arr(opt(a.clone()), forall("optional", ty(), |o| {
                    arr(arr(a.clone(), o.clone()), arr(o.clone(), o))
                }))
            })
        })
        .with_eval(Rc::new(eval_optional_fold)),
        // Natural
        // Natural/fold : Natural -> forall (natural : Type) ->
        //   (natural -> natural) -> natural -> natural
        BuiltinDef::function("Natural/fold", || {
            arr(nat(), forall("natural", ty(), |n| {
                let n_succ = n.clone();
                let n_zero = n.clone();
                forall("succ", arr(n_succ.clone(), n_succ), move |_| {
                    forall("zero", n_zero.clone(), move |_z| n_zero)
                })
            }))
        })
        .with_eval(Rc::new(eval_natural_fold)),
        // Natural/build : (forall (natural : Type) -> (natural -> natural) ->
        //   natural -> natural) -> Natural
        BuiltinDef::function("Natural/build", || {
            arr(
                forall("natural", ty(), |n| {
                    let n_succ = n.clone();
                    let n_zero = n.clone();
                    forall("succ", arr(n_succ.clone(), n_succ), move |_| {
                        forall("zero", n_zero.clone(), move |_z| n_zero)
                    })
                }),
                nat(),
            )
        })
        .with_eval(Rc::new(eval_natural_build)),
        BuiltinDef::function("Natural/isZero", || arr(nat(), bool_t()))
            .with_eval(Rc::new(eval_natural_is_zero)),
        BuiltinDef::function("Natural/even", || arr(nat(), bool_t()))
            .with_eval(Rc::new(eval_natural_even)),
        BuiltinDef::function("Natural/odd", || arr(nat(), bool_t()))
            .with_eval(Rc::new(eval_natural_odd)),
        BuiltinDef::function("Natural/toInteger", || arr(nat(), int()))
            .with_eval(Rc::new(eval_natural_to_integer)),
        BuiltinDef::function("Natural/show", || arr(nat(), text_t()))
            .with_eval(Rc::new(eval_natural_show)),
        BuiltinDef::function("Natural/subtract", || arr(nat(), arr(nat(), nat())))
            .with_eval(Rc::new(eval_natural_subtract)),
        // Integer
        BuiltinDef::function("Integer/show", || arr(int(), text_t()))
            .with_eval(Rc::new(eval_integer_show)),
        BuiltinDef::function("Integer/toDouble", || arr(int(), dbl()))
            .with_eval(Rc::new(eval_integer_to_double)),
        BuiltinDef::function("Integer/clamp", || arr(int(), nat()))
            .with_eval(Rc::new(eval_integer_clamp)),
        BuiltinDef::function("Integer/negate", || arr(int(), int()))
            .with_eval(Rc::new(eval_integer_negate)),
        // Double
        BuiltinDef::function("Double/show", || arr(dbl(), text_t()))
            .with_eval(Rc::new(eval_double_show)),
        // Text
        BuiltinDef::function("Text/show", || arr(text_t(), text_t()))
            .with_eval(Rc::new(eval_text_show)),
        BuiltinDef::function("Text/replace", || {
            arr(text_t(), arr(text_t(), arr(text_t(), text_t())))
        })
        .with_eval(Rc::new(eval_text_replace)),
        // `showConstructor e : Text` for union/Optional values; the typing
        // rule is special-cased in the typechecker (domain is any union)
        BuiltinDef::function("showConstructor", || arr(text_t(), text_t()))
            .with_eval(Rc::new(eval_show_constructor)),
        // List
        // List/build : forall (a : Type) ->
        //   (forall (list : Type) -> (a -> list -> list) -> list -> list) -> List a
        BuiltinDef::function("List/build", || {
            forall("a", ty(), |a| {
                arr(
                    forall("list", ty(), |l| {
                        let l_nil = l.clone();
                        let l_res = l.clone();
                        forall("cons", arr(a.clone(), arr(l.clone(), l_nil.clone())), move |_| {
                            forall("nil", l_nil, move |_nil| l_res)
                        })
                    }),
                    list(a),
                )
            })
        })
        .with_eval(Rc::new(eval_list_build)),
        BuiltinDef::function("List/length", || forall("a", ty(), |a| arr(list(a), nat())))
            .with_eval(Rc::new(eval_list_length)),
        BuiltinDef::function("List/head", || forall("a", ty(), |a| arr(list(a.clone()), opt(a))))
            .with_eval(Rc::new(eval_list_head)),
        BuiltinDef::function("List/last", || forall("a", ty(), |a| arr(list(a.clone()), opt(a))))
            .with_eval(Rc::new(eval_list_last)),
        BuiltinDef::function("List/indexed", || {
            forall("a", ty(), |a| arr(list(a.clone()), list(indexed(a))))
        })
        .with_eval(Rc::new(eval_list_indexed)),
        BuiltinDef::function("List/reverse", || {
            forall("a", ty(), |a| arr(list(a.clone()), list(a)))
        })
        .with_eval(Rc::new(eval_list_reverse)),
        BuiltinDef::function("List/map", || {
            forall("a", ty(), |a| {
                forall("b", ty(), |b| arr(arr(a.clone(), b.clone()), arr(list(a), list(b))))
            })
        })
        .with_eval(Rc::new(eval_list_map)),
        BuiltinDef::function("List/fold", || {
            // forall a. List a -> forall c. (a -> c -> c) -> c -> c
            forall("a", ty(), |a| {
                arr(
                    list(a.clone()),
                    forall("list", ty(), |l| {
                        arr(arr(a.clone(), arr(l.clone(), l.clone())), arr(l.clone(), l))
                    }),
                )
            })
        })
        .with_eval(Rc::new(eval_list_fold)),
    ]
}

// ============================================================================
// Superset builtins — NOT part of standard Dhall
// ============================================================================
//
// Registered by the binary/embedder via [`register_superset_builtins`],
// demonstrating the extension point: new builtins are plain Rust closures
// with a Rust-code type signature.

/// `Natural/toHex n` — lowercase hex digits, no `0x` prefix (`255` -> `"ff"`)
fn eval_natural_to_hex(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
    Ok(text_lit(format!("{:x}", arg_natural(args, 0)?)))
}

/// `Natural/fromHex s` — parse hex text (optional `0x`/`0X` prefix,
/// case-insensitive) into `Some n`, or `None` when invalid/overflowing
fn eval_natural_from_hex(args: &[Rc<Node>]) -> Result<Rc<Node>, crate::Error> {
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

/// Register the superset builtins in the global registry. Call at startup
/// from the binary or a lib embedder.
///
/// `fix : forall (a : Type) -> (a -> a) -> a` is a fixpoint combinator with
/// NO eval fn: it is unfolded by a delta rule in `eval::normalize` only when
/// applied (`fix A f x…` → `f (fix A f) x…`), and bodies of binders
/// containing a `fix` application are normalized lazily. This makes the
/// language intentionally Turing-complete; genuinely divergent terms
/// diverge (productive structural recursion terminates).
pub fn register_superset_builtins() {
    register(
        BuiltinDef::function("Natural/toHex", || arr(nat(), text_t()))
            .with_eval(Rc::new(eval_natural_to_hex)),
    );
    register(
        BuiltinDef::function("Natural/fromHex", || arr(text_t(), opt(nat())))
            .with_eval(Rc::new(eval_natural_from_hex)),
    );
    // fix : forall (a : Type) -> (a -> a) -> a
    register(BuiltinDef::function("fix", || {
        forall("a", ty(), |a| arr(arr(a.clone(), a.clone()), a))
    }));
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
        assert!(matches!(sig.expr, Expr::Forall { .. }));
        let out = format!("{}", sig);
        assert!(out.contains("forall _ : Natural -> Bool"), "got: {}", out);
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
                Some(Expr::Builtin(_))
            ));
        }
    }

    #[test]
    fn test_is_builtin_name() {
        assert!(is_builtin_name("List"));
        assert!(is_builtin_name("Natural/fold"));
        assert!(is_builtin_name("None"));
        assert!(!is_builtin_name("Natural"));
        assert!(!is_builtin_name("myThing"));
    }

    #[test]
    fn test_resolve_free_name() {
        assert_eq!(resolve_free_name("Natural"), Some(Expr::NaturalType));
        assert_eq!(resolve_free_name("Type"), Some(Expr::TypeType));
        assert!(matches!(
            resolve_free_name("Natural/fold"),
            Some(Expr::Builtin(_))
        ));
        assert_eq!(resolve_free_name("x"), None);
    }

    #[test]
    fn test_register_custom_builtin_on_instance() {
        let mut reg = BuiltinRegistry::new();
        let before = reg.len();
        reg.register(BuiltinDef::function("MySuperset/builtin", || {
            arr(nat(), nat())
        }));
        assert_eq!(reg.len(), before + 1);
        let id = reg.lookup("MySuperset/builtin").unwrap();
        assert_eq!(reg.name(id), "MySuperset/builtin");
        assert!(matches!(reg.type_sig(id).expr, Expr::Forall { .. }));
    }

    /// An embedder registers a custom builtin globally; the type checker and
    /// normalizer then resolve it like a standard builtin.
    #[test]
    fn test_register_custom_builtin_globally() {
        register(BuiltinDef::function("TestSuperset/double", || {
            arr(nat(), nat())
        }));
        assert!(is_builtin_name("TestSuperset/double"));
        let node = Parser::parse_source("TestSuperset/double 21").unwrap();
        let ty = typecheck(&node).expect("custom builtin should typecheck");
        assert_eq!(format!("{}", ty), "Natural");
    }

    /// The superset builtins: hex conversion and the fixpoint combinator.
    #[test]
    fn test_superset_builtins() {
        register_superset_builtins();
        let norm = |src: &str| {
            let node = Parser::parse_source(src).unwrap();
            typecheck(&node).expect("should typecheck");
            format!("{}", crate::eval::normalize(&node))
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
}
